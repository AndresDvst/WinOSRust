use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use winosrust_core::args::{
    Cmd, SystemRoot, WinPath, msiexec_uninstall, plugin_rollback, powershell,
};
use winosrust_core::atomic::write_atomic;
use winosrust_core::catalog::{Hive, RegType};
use winosrust_core::config::expand;
use winosrust_core::fetch::{Sha256, hex};
use winosrust_core::plan::Process;
use winosrust_core::state::{ENV_KEY, Pending, Recorded, State, UndoEntry, UndoRecord};
use winosrust_core::tweaks::{Pass, TWEAKS_SCRIPT, WINUTIL_FUNCTIONS};
use winosrust_core::undo::{
    ASSOC_POLICY_KEY, ASSOC_POLICY_VALUE, UndoPlan, UndoResult, accepted, forget, product_code,
    undo_plan, valid, why,
};

use crate::WorkerError;
use crate::config::{NO_USER, Settings, UserDirs};
use crate::download::sha256_file;
use crate::files::{
    FILE_CAP, ensure_dir, lock_path, plain, read_capped, read_optional, record_path, reparse,
    state_path,
};
use crate::installers::{Dirs, FONTS_KEY, NO_DIRS, removable};
use crate::lock::Lock;
use crate::process::Runner;
use crate::system::{
    INSTALL_TIMEOUT, SCRIPTS, TWEAKS_JOB, TWEAKS_RESULT, WINUTIL_USED, place, read_result,
    text_path,
};
use crate::user::{SCOOP_RUN, UNINSTALL, scoop_root, shim};

pub const LAUNCHER: &str = "plugin-launcher.exe";
pub const ASSOC_RESTORE: &str = "assoc-restore.xml";
pub const LEFT: &str = "no se ha cambiado nada";
pub const UNDO_RESULT: &str = "undo-result.json";
pub const USER_RESULT: &str = "result.json";
const RESULT_CAP: u64 = 4 << 20;
const BACKUP_CAP: u64 = 256 << 10;
const LAUNCHER_CAP: u64 = 256 << 20;
const NO_PIN: &str =
    "No hay una huella guardada del lanzador de WinRust, así que no se ejecuta: WinRust se queda.";
const CHANGED_LAUNCHER: &str = "El lanzador de WinRust guardado no coincide con su huella (sha256), así que no se ejecuta: WinRust se queda.";
const ELEVATED: &str = "Lo de tu cuenta no se deshace desde una ventana de administrador. Abre WinOSRust sin «Ejecutar como administrador».";
const INVALID: &str = "Esta entrada del registro de deshacer no es válida: no se toca.";

pub trait Revert {
    fn revert(&mut self, entries: &[Recorded]) -> Vec<UndoResult>;
}

pub struct Undoer<R: Runner, S: Settings> {
    pub runner: R,
    pub settings: S,
    pub root: SystemRoot,
    pub winget: Option<WinPath>,
    pub machine: PathBuf,
    pub work: PathBuf,
    pub pass: Process,
    pub user: Option<UserDirs>,
    pub dirs: Option<Dirs>,
    pub launcher: Option<String>,
}

type Done = Result<Vec<String>, String>;

fn io_text(what: &str, err: &io::Error) -> String {
    format!("{what}: {err}")
}

fn sha256(bytes: &[u8]) -> String {
    let mut sha = Sha256::default();
    sha.update(bytes);
    hex(&sha.finish())
}

fn same_font(path: &Path, sha: Option<&str>) -> bool {
    sha.is_some_and(|sha| sha256_file(path).is_ok_and(|now| now == sha))
}

fn msiexec_line(root: &SystemRoot, line: &str, quiet: bool) -> Option<Cmd> {
    let mut parts = line.split_whitespace();
    let (Some(program), Some(arg), None) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    let switch = arg.get(..2)?;
    let code = arg.get(2..)?;
    if !program.eq_ignore_ascii_case("msiexec.exe")
        || !(switch.eq_ignore_ascii_case("/x") || switch.eq_ignore_ascii_case("/i"))
        || !product_code(code)
    {
        return None;
    }
    let mut cmd = msiexec_uninstall(root, code);
    if !quiet {
        cmd.args = vec![format!("/x{code}")];
    }
    Some(cmd)
}

fn command_line(line: &str) -> Option<Cmd> {
    let line = line.trim();
    let (program, rest) = match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => line.split_at(line.find(' ').unwrap_or(line.len())),
    };
    let bytes = program.as_bytes();
    let absolute =
        bytes.len() > 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    if !absolute
        || !program.to_ascii_lowercase().ends_with(".exe")
        || program.contains(['/', '"'])
        || rest.contains('"')
        || !(rest.is_empty() || rest.starts_with(' '))
    {
        return None;
    }
    Some(Cmd {
        program: program.to_owned(),
        args: rest.split_whitespace().map(str::to_owned).collect(),
    })
}

impl<R: Runner, S: Settings> Undoer<R, S> {
    fn command(&mut self, cmd: &Cmd) -> Done {
        self.command_ok(cmd, &[0])
    }

    fn command_ok(&mut self, cmd: &Cmd, ok: &[i32]) -> Done {
        let result = self
            .runner
            .run(cmd, INSTALL_TIMEOUT)
            .map_err(|err| format!("No se pudo ejecutar {}: {err}", cmd.program))?;
        if result.code.is_some_and(|c| ok.contains(&c)) && !result.timed_out {
            Ok(result.tail)
        } else {
            let mut lines = result.tail;
            lines.push(format!(
                "{} terminó con el código {}.",
                cmd.program,
                result.code.map_or("ninguno".to_owned(), |c| c.to_string())
            ));
            Err(lines.join("\n"))
        }
    }

    fn tweaks(&mut self, ids: &[String], winutil: &str) -> Done {
        let pass = match self.pass {
            Process::Worker => Pass::Machine,
            Process::User => Pass::User,
        };
        let used_file = self.machine.join("undo").join(WINUTIL_USED);
        let used: Value = read_optional(&used_file, FILE_CAP)
            .map_err(|err| io_text("No se pudo leer lo que se usó de WinUtil", &err))?
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or("No está guardado qué ajustes de WinUtil se usaron.")?;
        let pass_key = serde_json::to_value(pass)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let kept = used[winutil][pass_key.as_str()].as_object();
        let mut defs = Map::new();
        for id in ids {
            let def = kept
                .and_then(|k| k.get(id))
                .ok_or_else(|| format!("El ajuste {id} no está guardado para esta pasada."))?;
            defs.insert(id.clone(), def.clone());
        }
        let dir = self.work.join(SCRIPTS);
        let prepared = (|| -> io::Result<(String, Vec<String>, PathBuf)> {
            ensure_dir(&self.work)?;
            place(&dir, &[("tweaks.ps1", TWEAKS_SCRIPT)])?;
            place(&dir.join("winutil"), WINUTIL_FUNCTIONS)?;
            let job_file = dir.join(TWEAKS_JOB);
            let result_file = dir.join(TWEAKS_RESULT);
            let job = json!({
                "winutil": winutil,
                "pass": pass,
                "ids": ids,
                "tweaks": defs,
                "winget": self.winget.as_ref().map(WinPath::as_str),
            });
            write_atomic(
                &job_file,
                &serde_json::to_vec(&job).map_err(io::Error::other)?,
            )?;
            match fs::remove_file(&result_file) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
            let args = vec![
                "-Job".to_owned(),
                text_path(&job_file)?,
                "-Result".to_owned(),
                text_path(&result_file)?,
                "-Logs".to_owned(),
                text_path(&self.work)?,
                "-Undo".to_owned(),
            ];
            Ok((text_path(&dir.join("tweaks.ps1"))?, args, result_file))
        })();
        let (script, args, result_file) = prepared
            .map_err(|err| io_text("No se pudo preparar el deshacer de los ajustes", &err))?;
        let ran = self.command(&powershell(&self.root, &script, &args));
        let (_, ok, _) = read_result(&result_file, ids)
            .map_err(|err| io_text("No se pudo leer el resultado de WinUtil", &err))?;
        let missed: Vec<&String> = ids.iter().filter(|id| !ok.contains(id)).collect();
        match (ran, missed.is_empty()) {
            (Ok(lines), true) => Ok(lines),
            (Ok(_), false) | (Err(_), false) => Err(format!(
                "No se deshicieron: {}.",
                missed
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            (Err(text), true) => Err(text),
        }
    }

    fn winrust(&mut self) -> Done {
        let launcher = self.machine.join("undo").join(LAUNCHER);
        let pin = self.launcher.clone().ok_or(NO_PIN)?;
        let bytes = read_capped(&launcher, LAUNCHER_CAP)
            .map_err(|err| io_text("No está guardado el lanzador de WinRust", &err))?;
        if sha256(&bytes) != pin {
            return Err(CHANGED_LAUNCHER.to_owned());
        }
        let program = text_path(&launcher).map_err(|err| io_text("Ruta no válida", &err))?;
        self.command(&plugin_rollback(&program))
    }

    fn registry(&mut self, entry: &UndoEntry, kept_fonts: &[String]) -> Done {
        let UndoEntry::Registry {
            hive,
            key,
            name,
            value_type,
            before,
            after,
            ..
        } = entry
        else {
            return Err("No es un valor del registro.".to_owned());
        };
        if *hive == Hive::Hklm
            && key.eq_ignore_ascii_case(FONTS_KEY)
            && after
                .as_deref()
                .is_some_and(|file| kept_fonts.iter().any(|k| k.eq_ignore_ascii_case(file)))
        {
            return Ok(vec![format!(
                "{key}\\{name} se queda porque su fuente no es la que instaló WinOSRust; {LEFT}."
            )]);
        }
        let current = self
            .settings
            .read(*hive, key, name)
            .map_err(|err| io_text(&format!("No se pudo leer {key}\\{name}"), &err))?;
        if current == *before {
            return Ok(vec![format!("{key}\\{name} ya estaba como antes.")]);
        }
        if current != *after {
            return Ok(vec![format!(
                "{key}\\{name} cambió después de WinOSRust: se deja como está."
            )]);
        }
        match before {
            Some(value) => self.settings.write(*hive, key, name, *value_type, value),
            None => self.settings.delete(*hive, key, name),
        }
        .map_err(|err| io_text(&format!("No se pudo restaurar {key}\\{name}"), &err))?;
        if *hive == Hive::Hkcu && key.eq_ignore_ascii_case(ENV_KEY) {
            self.settings.env_changed();
        }
        Ok(vec![format!("{key}\\{name} vuelve a como estaba.")])
    }

    fn user_dirs(&self) -> Result<&UserDirs, String> {
        let user = self.user.as_ref().ok_or(NO_USER)?;
        if user.elevated {
            return Err(ELEVATED.to_owned());
        }
        Ok(user)
    }

    fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        let roots = &self.user_dirs()?.roots;
        let full = expand(path, roots)
            .ok_or_else(|| format!("La ruta {path} no es válida y no se toca."))?;
        let base = [
            &roots.appdata,
            &roots.local_appdata,
            &roots.profile,
            &roots.documents,
        ]
        .into_iter()
        .filter(|root| full.starts_with(root))
        .max_by_key(|root| root.components().count())
        .ok_or_else(|| format!("La ruta {path} no es válida y no se toca."))?;
        let mut at = base.clone();
        plain(&at).map_err(|err| io_text(&format!("No se pudo comprobar {path}"), &err))?;
        for part in full
            .strip_prefix(base)
            .map_err(|_| format!("La ruta {path} no es válida."))?
            .components()
        {
            at.push(part);
            match fs::symlink_metadata(&at) {
                Ok(meta) if reparse(&meta) => {
                    return Err(format!("{path} pasa por un enlace: no se toca."));
                }
                Ok(_) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => break,
                Err(err) => return Err(io_text(&format!("No se pudo comprobar {path}"), &err)),
            }
        }
        Ok(full)
    }

    fn file(
        &mut self,
        path: &str,
        before: Option<&str>,
        hash: Option<&str>,
        written: Option<&str>,
        earlier: &[Option<String>],
    ) -> Done {
        let full = self.resolve(path)?;
        let home = self.user_dirs()?.roots.local_appdata.join("WinOSRust");
        let copy = before.map(|name| {
            let mut saved = home.clone();
            saved.extend(name.split('\\'));
            saved
        });
        let left = |why: String| {
            Ok(vec![match &copy {
                Some(copy) => format!("{why} La copia de antes está en {}.", copy.display()),
                None => why,
            }])
        };
        let current = read_optional(&full, FILE_CAP)
            .map_err(|err| io_text(&format!("No se pudo leer {path} sin seguir enlaces"), &err))?
            .map(|bytes| sha256(&bytes));
        if hash.map(str::to_owned) == current || earlier.contains(&current) {
            return Ok(vec![match current {
                None => format!("{path} ya no estaba."),
                Some(_) => format!("{path} ya estaba como antes."),
            }]);
        }
        let Some(written) = written else {
            return left(format!(
                "WinOSRust no guardó qué escribió en {path}; por si cambió después de instalar, {LEFT}."
            ));
        };
        if current.as_deref() != Some(written) {
            return left(format!("{path} cambió después de instalar; {LEFT}."));
        }
        let (Some(saved), Some(hash)) = (copy, hash) else {
            return match fs::remove_file(&full) {
                Ok(()) => Ok(vec![format!("{path} se borró.")]),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    Ok(vec![format!("{path} ya no estaba.")])
                }
                Err(err) => Err(io_text(&format!("No se pudo borrar {path}"), &err)),
            };
        };
        let bytes = match read_optional(&saved, BACKUP_CAP) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                return Err(format!(
                    "La copia de {path} ya no está, así que no se restaura: se deja como está."
                ));
            }
            Err(err) => {
                return Err(io_text(
                    &format!(
                        "No se pudo leer la copia de {path} sin seguir enlaces; se deja como está"
                    ),
                    &err,
                ));
            }
        };
        if sha256(&bytes) != hash {
            return Err(format!(
                "La copia de {path} no coincide con su sha256: alguien la cambió, así que no se restaura."
            ));
        }
        if let Some(dir) = full.parent() {
            fs::create_dir_all(dir)
                .map_err(|err| io_text(&format!("No se pudo crear la carpeta de {path}"), &err))?;
        }
        write_atomic(&full, &bytes)
            .map_err(|err| io_text(&format!("No se pudo restaurar {path}"), &err))?;
        Ok(vec![format!("{path} vuelve a como estaba.")])
    }

    fn assoc(&mut self, before: &str) -> Done {
        let xml = self.machine.join("undo").join(before);
        let bytes = read_capped(&xml, FILE_CAP)
            .map_err(|err| io_text("No están guardadas las asociaciones de antes", &err))?;
        let kept = self.machine.join(ASSOC_RESTORE);
        write_atomic(&kept, &bytes)
            .map_err(|err| io_text("No se pudieron guardar las asociaciones de antes", &err))?;
        let value = text_path(&kept).map_err(|err| io_text("Ruta no válida", &err))?;
        self.settings
            .write(
                Hive::Hklm,
                ASSOC_POLICY_KEY,
                ASSOC_POLICY_VALUE,
                RegType::Sz,
                &value,
            )
            .map_err(|err| io_text("No se pudo pedir que vuelvan las asociaciones", &err))?;
        Ok(vec![
            "Las asociaciones de antes vuelven al iniciar sesión otra vez.".to_owned(),
        ])
    }

    fn app(&mut self, paths: &[String], product: Option<&str>, font: Option<&str>) -> Done {
        let mut lines = Vec::new();
        let mut failed = Vec::new();
        if let Some(code) = product {
            let msiexec = msiexec_uninstall(&self.root, code);
            match self.command_ok(&msiexec, &[0, 1605, 1641, 3010]) {
                Ok(tail) => lines.extend(tail),
                Err(text) => failed.push(text),
            }
        }
        let dirs = self.dirs.as_ref().ok_or(NO_DIRS)?;
        for shown in paths {
            let path = PathBuf::from(shown);
            if !removable(dirs, &path) {
                failed.push(format!(
                    "{shown} está fuera de las carpetas de WinOSRust: no se toca."
                ));
                continue;
            }
            let removed = match fs::symlink_metadata(&path) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    lines.push(format!("{shown} ya no estaba."));
                    continue;
                }
                Err(err) => Err(err),
                Ok(meta) if reparse(&meta) => {
                    failed.push(format!("{shown} es un enlace: no se toca."));
                    continue;
                }
                Ok(_) if path.parent() == Some(dirs.fonts.as_path()) && !same_font(&path, font) => {
                    lines.push(format!(
                        "{shown} ya no es la fuente que instaló WinOSRust; {LEFT}."
                    ));
                    continue;
                }
                Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path),
                Ok(_) => fs::remove_file(&path),
            };
            match removed {
                Ok(()) => lines.push(format!("{shown} se borró.")),
                Err(err) => failed.push(io_text(&format!("No se pudo borrar {shown}"), &err)),
            }
        }
        if failed.is_empty() {
            Ok(lines)
        } else {
            lines.extend(failed);
            Err(lines.join("\n"))
        }
    }

    fn scoop(&mut self, app: &str) -> Done {
        let user = self.user_dirs()?.clone();
        let shim = shim(&scoop_root(&user));
        if !shim.is_file() {
            return Ok(vec![format!(
                "scoop ya no está instalado, así que {app} ya no estaba."
            )]);
        }
        let dir = self.work.join(SCRIPTS);
        let script = (|| -> io::Result<String> {
            ensure_dir(&self.work)?;
            place(&dir, &[("scoop.ps1", SCOOP_RUN)])?;
            text_path(&dir.join("scoop.ps1"))
        })()
        .map_err(|err| io_text("No se pudo preparar scoop", &err))?;
        let shim = text_path(&shim).map_err(|err| io_text("Ruta no válida", &err))?;
        let args = ["-Scoop", &shim, "uninstall", app].map(str::to_owned);
        self.command(&powershell(&self.root, &script, &args))
    }

    fn uninstall(&mut self, key: &str, command: &str, quiet: bool) -> Done {
        self.user_dirs()?;
        let at = format!(r"{UNINSTALL}\{key}");
        let value = if quiet {
            "QuietUninstallString"
        } else {
            "UninstallString"
        };
        let now = self
            .settings
            .read(Hive::Hkcu, &at, value)
            .map_err(|err| io_text("No se pudo leer el registro de tu usuario", &err))?;
        let listed = || {
            self.settings
                .subkeys(Hive::Hkcu, UNINSTALL)
                .map(|keys| keys.iter().any(|k| k.eq_ignore_ascii_case(key)))
                .map_err(|err| {
                    io_text(
                        "No se pudo leer la lista de desinstalación de tu usuario",
                        &err,
                    )
                })
        };
        match now {
            None if !listed()? => Ok(vec![
                "Su entrada de desinstalación ya no está en tu usuario: ya no estaba.".to_owned(),
            ]),
            None => Err(
                "Su entrada de desinstalación ya no tiene comando: se deja como está."
                    .to_owned(),
            ),
            Some(now) if now != command => Err(
                "Su comando de desinstalación cambió desde que WinOSRust la instaló, así que no se ejecuta. Si quieres quitarla, hazlo desde Configuración › Aplicaciones."
                    .to_owned(),
            ),
            Some(_) if let Some(cmd) = msiexec_line(&self.root, command, quiet) => {
                self.command_ok(&cmd, &[0, 1605, 1641, 3010])
            }
            Some(_) => {
                let cmd = command_line(command).ok_or(
                    "No se entiende su comando de desinstalación, así que no se ejecuta. Quítala desde Configuración › Aplicaciones.",
                )?;
                self.command(&cmd)
            }
        }
    }
}

fn earlier(path: &str, older: &[Recorded]) -> Vec<Option<String>> {
    older
        .iter()
        .filter_map(|r| match &r.entry {
            UndoEntry::File {
                path: p,
                sha256,
                written,
                ..
            } if p.eq_ignore_ascii_case(path) => {
                Some([Some(sha256.clone()), written.clone().map(Some)])
            }
            _ => None,
        })
        .flatten()
        .flatten()
        .collect()
}

impl<R: Runner, S: Settings> Undoer<R, S> {
    fn kept_fonts(&self, entries: &[Recorded]) -> Vec<String> {
        let Some(dirs) = &self.dirs else {
            return Vec::new();
        };
        entries
            .iter()
            .filter_map(|r| match &r.entry {
                UndoEntry::App { paths, sha256, .. } => Some((paths, sha256)),
                _ => None,
            })
            .flat_map(|(paths, sha)| {
                paths.iter().filter_map(move |shown| {
                    let path = PathBuf::from(shown);
                    let kept = path.parent() == Some(dirs.fonts.as_path())
                        && fs::symlink_metadata(&path).is_ok_and(|m| !reparse(&m))
                        && !same_font(&path, sha.as_deref());
                    if kept {
                        path.file_name()?.to_str().map(str::to_owned)
                    } else {
                        None
                    }
                })
            })
            .collect()
    }
}

impl<R: Runner, S: Settings> Revert for Undoer<R, S> {
    fn revert(&mut self, entries: &[Recorded]) -> Vec<UndoResult> {
        let mut rollback: Option<Done> = None;
        let kept_fonts = self.kept_fonts(entries);
        entries
            .iter()
            .enumerate()
            .map(|(at, recorded)| {
                let entry = &recorded.entry;
                let done = if recorded.from != self.pass || !valid(recorded.from, entry) {
                    Err(INVALID.to_owned())
                } else if !entry.undoable() {
                    Err(why(entry).to_owned())
                } else {
                    match entry {
                        UndoEntry::Tweaks { ids, winutil, .. } => self.tweaks(ids, winutil),
                        UndoEntry::Winrust { .. } => {
                            rollback.get_or_insert_with(|| self.winrust()).clone()
                        }
                        UndoEntry::Registry { .. } => self.registry(entry, &kept_fonts),
                        UndoEntry::File {
                            path,
                            before,
                            sha256,
                            written,
                            ..
                        } => self.file(
                            path,
                            before.as_deref(),
                            sha256.as_deref(),
                            written.as_deref(),
                            &earlier(path, &entries[at + 1..]),
                        ),
                        UndoEntry::Assoc { before, .. } => self.assoc(before),
                        UndoEntry::App {
                            paths,
                            product,
                            sha256,
                            ..
                        } => self.app(paths, product.as_deref(), sha256.as_deref()),
                        UndoEntry::Scoop { app, .. } => self.scoop(app),
                        UndoEntry::Uninstall {
                            key,
                            command,
                            quiet,
                            ..
                        } => self.uninstall(key, command, *quiet),
                        UndoEntry::Appx { .. } | UndoEntry::SelfInstall { .. } => {
                            Err(why(entry).to_owned())
                        }
                    }
                };
                let (ok, tail) = match done {
                    Ok(lines) => (true, lines),
                    Err(text) => (false, text.lines().map(str::to_owned).collect()),
                };
                UndoResult {
                    entry: recorded.clone(),
                    ok,
                    tail,
                }
            })
            .collect()
    }
}

fn read_record(machine: &Path) -> Result<UndoRecord, WorkerError> {
    match read_optional(&record_path(machine), FILE_CAP)? {
        Some(bytes) => Ok(UndoRecord::from_bytes(&bytes)?),
        None => Ok(UndoRecord::new()),
    }
}

fn read_results(path: &Path) -> Vec<UndoResult> {
    read_optional(path, RESULT_CAP)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_results(path: &Path, results: &[UndoResult]) -> Result<(), WorkerError> {
    let bytes = serde_json::to_vec_pretty(results).map_err(io::Error::other)?;
    write_atomic(path, &bytes)?;
    Ok(())
}

pub fn worker_results(machine: &Path) -> Result<Option<Vec<UndoResult>>, WorkerError> {
    match read_optional(&machine.join(UNDO_RESULT), RESULT_CAP)? {
        Some(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).map_err(io::Error::other)?,
        )),
        None => Ok(None),
    }
}

pub fn planned(machine: &Path, me: Option<&str>) -> Result<UndoPlan, WorkerError> {
    Ok(undo_plan(&read_record(machine)?, me))
}

pub fn undo_user(
    machine: &Path,
    user_root: &Path,
    revert: &mut dyn Revert,
    me: &str,
) -> Result<Vec<UndoResult>, WorkerError> {
    let dir = user_root.join("undo");
    match fs::remove_file(dir.join(USER_RESULT)) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err.into()),
        _ => {}
    }
    let plan = planned(machine, Some(me))?;
    let results = revert.revert(&plan.user);
    ensure_dir(&dir)?;
    write_results(&dir.join(USER_RESULT), &results)?;
    Ok(results)
}

pub fn undo_machine(
    machine: &Path,
    user_root: &Path,
    revert: &mut dyn Revert,
    me: Option<&str>,
) -> Result<Vec<UndoResult>, WorkerError> {
    undo_machine_with(machine, user_root, revert, me, &mut || {})
}

pub fn undo_machine_with(
    machine: &Path,
    user_root: &Path,
    revert: &mut dyn Revert,
    me: Option<&str>,
    locked: &mut dyn FnMut(),
) -> Result<Vec<UndoResult>, WorkerError> {
    let _lock = Lock::acquire(&lock_path(machine))?;
    locked();
    let mut record = read_record(machine)?;
    let mut state = match read_optional(&state_path(machine), FILE_CAP)? {
        Some(bytes) => Some(State::from_bytes(&bytes)?),
        None => None,
    };
    if let Some(state) = state.as_mut() {
        state.pending = state.pending.take().and_then(|p| {
            p.temp_exe.map(|exe| Pending {
                run: p.run,
                reboot: false,
                boot: p.boot,
                temp_exe: Some(exe),
            })
        });
    }
    let plan = undo_plan(&record, me);
    let results = revert.revert(&plan.worker);
    let claims = read_results(&user_root.join("undo").join(USER_RESULT));
    let mut done: Vec<Recorded> = results
        .iter()
        .filter(|r| r.ok && r.entry.from == Process::Worker)
        .map(|r| r.entry.clone())
        .collect();
    done.extend(accepted(&record, &claims, me));
    if !done.is_empty() || plan.steps.is_empty() {
        let mut scratch = State::new(
            winosrust_core::state::Mode::Installed,
            "",
            winosrust_core::rules::Selection::default(),
        );
        let clear = forget(
            state.as_mut().unwrap_or(&mut scratch),
            &mut record,
            &done,
            me,
        );
        let undo_dir = machine.join("undo");
        if clear && undo_dir.exists() {
            fs::remove_dir_all(&undo_dir)?;
        } else if undo_dir.exists() {
            write_atomic(&record_path(machine), &record.to_bytes()?)?;
        }
    }
    if let Some(state) = &state {
        write_atomic(&state_path(machine), &state.to_bytes()?)?;
    }
    write_results(&machine.join(UNDO_RESULT), &results)?;
    Ok(results)
}
