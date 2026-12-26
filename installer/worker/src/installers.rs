use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use winosrust_core::args::{Cmd, powershell, tar_extract};
use winosrust_core::atomic::write_atomic;
use winosrust_core::catalog::{App, Format, Source};
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;

use crate::archive::{check_zip, no_links};
use crate::download::{discard, fetch, sha256_file, text};
use crate::exec::{Attempt, Outcome};
use crate::files::{machine_run, plain};
use crate::process::Runner;
use crate::system::{INSTALL_TIMEOUT, LIST_TIMEOUT, System, launch_failed, timed_out};

pub const MISMATCH: &str = "El sha256 no coincide con el del catálogo. No se ha instalado nada.";
const NO_DIRS: &str = "No se encontraron las carpetas de instalación de WinOSRust.";
const LATER: &str = "Este tipo de instalación llega en una versión posterior de WinOSRust.";
const SIGNATURE: &str = include_str!("../scripts/signature.ps1");
const SHORTCUT: &str = include_str!("../scripts/shortcut.ps1");
const LOG_CAP: u64 = 64 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    pub machine: PathBuf,
    pub apps: PathBuf,
    pub programs: PathBuf,
}

enum Kind<'a> {
    Msi,
    Exe(&'a [String]),
    Zip(&'a str),
    Bin(String),
}

impl Kind<'_> {
    fn extension(&self) -> &'static str {
        match self {
            Kind::Msi => "msi",
            Kind::Zip(_) => "zip",
            Kind::Exe(_) | Kind::Bin(_) => "exe",
        }
    }

    fn portable(&self) -> Option<&str> {
        match self {
            Kind::Zip(exe) => Some(exe),
            Kind::Bin(exe) => Some(exe),
            _ => None,
        }
    }
}

fn bin_name(id: &str, url: &str, exe: Option<&String>) -> String {
    if let Some(exe) = exe {
        return exe.clone();
    }
    let last = url.rsplit('/').next().unwrap_or_default();
    let safe = last.len() > 4
        && !last.starts_with('.')
        && last.to_ascii_lowercase().ends_with(".exe")
        && last
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if safe {
        last.to_owned()
    } else {
        format!("{id}.exe")
    }
}

fn link_name(app: &App) -> String {
    let name: String = app
        .name
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        .collect();
    let name = name.trim_matches(['.', ' ']);
    if name.is_empty() {
        app.id.clone()
    } else {
        name.to_owned()
    }
}

fn product_code(log: &[u8]) -> Option<String> {
    let text = match log {
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(
            &rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect::<Vec<_>>(),
        ),
        _ => String::from_utf8_lossy(log).into_owned(),
    };
    text.lines().find_map(|line| {
        let code = line.split_once("ProductCode = ")?.1.trim();
        let inner = code.strip_prefix('{')?.strip_suffix('}')?;
        let parts: Vec<&str> = inner.split('-').collect();
        let shape = parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]);
        let hex = parts
            .iter()
            .all(|p| p.chars().all(|c| c.is_ascii_hexdigit()));
        (shape && hex).then(|| code.to_ascii_uppercase())
    })
}

fn read_log(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(LOG_CAP)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn folder(path: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(path)?;
    plain(path)?;
    Ok(path.to_path_buf())
}

fn clear(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

fn exit_status(code: Option<i32>) -> StepStatus {
    match code {
        Some(0) => StepStatus::Ok,
        Some(3010 | 1641) => StepStatus::RebootNeeded,
        _ => StepStatus::Failed,
    }
}

fn io_failed(what: &str, err: &io::Error) -> Outcome {
    Outcome::failed(&format!("{what}: {err}"))
}

impl<R: Runner> System<R> {
    pub(crate) fn fetched(
        &mut self,
        run: &str,
        step: &str,
        app: &App,
        source: &Source,
        attempt: &Attempt,
    ) -> Outcome {
        let none = std::collections::BTreeMap::new();
        let (url, headers, kind) = match source {
            Source::Github {
                url,
                format,
                exe,
                args,
                ..
            } => {
                let kind = match format {
                    Format::Msi => Kind::Msi,
                    Format::Exe => Kind::Exe(args),
                    Format::Zip => match exe {
                        Some(exe) => Kind::Zip(exe),
                        None => return Outcome::failed("El catálogo no dice qué exe trae el zip."),
                    },
                    Format::Bin => Kind::Bin(bin_name(&app.id, url, exe.as_ref())),
                    Format::Font => return Outcome::failed(LATER),
                };
                (url, &none, kind)
            }
            Source::Vendor {
                url, args, headers, ..
            } => (url, headers, Kind::Exe(args)),
            _ => return Outcome::failed(LATER),
        };
        let Some(dirs) = self.dirs.clone() else {
            return Outcome::failed(NO_DIRS);
        };
        let earlier = match attempt.earlier() {
            Ok(earlier) => earlier,
            Err(err) => return io_failed("No se pudo leer el registro de intentos", &err),
        };
        let done = if earlier {
            StepStatus::Ok
        } else {
            StepStatus::AlreadyDone
        };
        let home = dirs.apps.join(&app.id);
        if let Some(exe) = kind.portable()
            && home.join(exe).is_file()
        {
            return Outcome::new(done);
        }
        let work = machine_run(&dirs.machine, run);
        let downloads = match folder(&work.join("downloads")) {
            Ok(dir) => dir,
            Err(err) => return io_failed("No se pudo preparar la carpeta de descargas", &err),
        };
        let file = downloads.join(format!("{}.{}", app.id, kind.extension()));
        if let Err(out) = fetch(&mut self.runner, &self.root, source, url, headers, &file) {
            return out;
        }
        let checked = match source {
            Source::Github { sha256, .. } => match sha256_file(&file) {
                Ok(found) if &found == sha256 => Ok(()),
                Ok(_) => Err(Outcome::failed(MISMATCH)),
                Err(err) => Err(io_failed("No se pudo leer la descarga", &err)),
            },
            Source::Vendor { publisher, .. } => self.signed(&work, &file, publisher),
            _ => Err(Outcome::failed(LATER)),
        };
        if let Err(out) = checked {
            discard(&file);
            return out;
        }
        if let Err(err) = attempt.mark() {
            return io_failed("No se pudo apuntar el intento de instalación", &err);
        }
        let undo = |paths: Vec<String>, uninstall: Option<String>| UndoEntry::App {
            run: run.to_owned(),
            step: step.to_owned(),
            paths,
            uninstall,
        };
        match kind {
            Kind::Msi => {
                let logs = match folder(&work.join("logs")) {
                    Ok(dir) => dir,
                    Err(err) => {
                        return io_failed("No se pudo preparar la carpeta de registros", &err);
                    }
                };
                let log = logs.join(format!("{}.msi.log", app.id));
                let mut out = self.msi(&text(&file), &text(&log));
                if out.status == StepStatus::AlreadyDone {
                    out.status = done;
                    return out;
                }
                if matches!(out.status, StepStatus::Ok | StepStatus::RebootNeeded) {
                    match read_log(&log).ok().as_deref().and_then(product_code) {
                        Some(code) => out.undo.push(undo(
                            vec![],
                            Some(format!(
                                r#""{}\System32\msiexec.exe" /x {code} /qn /norestart"#,
                                self.root.as_str().trim_end_matches('\\')
                            )),
                        )),
                        None => out.tail.push(
                            "No se encontró el código de producto en el registro de msiexec."
                                .to_owned(),
                        ),
                    }
                }
                out
            }
            Kind::Exe(args) => self.installer(&file, args),
            Kind::Zip(exe) => self.portable(&dirs, app, &work, &file, exe, true, undo),
            Kind::Bin(exe) => self.portable(&dirs, app, &work, &file, &exe, false, undo),
        }
    }

    fn installer(&mut self, file: &Path, args: &[String]) -> Outcome {
        let cmd = Cmd {
            program: text(file),
            args: args.to_vec(),
        };
        match self.runner.run(&cmd, INSTALL_TIMEOUT) {
            Err(err) => launch_failed(&cmd, &err),
            Ok(result) if result.timed_out => timed_out(result, INSTALL_TIMEOUT),
            Ok(result) => {
                let status = exit_status(result.code);
                let mut tail = result.tail;
                if status == StepStatus::Failed {
                    tail.push(result.code.map_or_else(
                        || "El instalador terminó sin código de salida.".to_owned(),
                        |c| format!("El instalador devolvió el código {c}."),
                    ));
                }
                Outcome {
                    status,
                    code: result.code.map(i64::from),
                    tail,
                    undo: Vec::new(),
                }
            }
        }
    }

    fn script(
        &mut self,
        work: &Path,
        name: &str,
        body: &str,
        args: &[String],
    ) -> Result<Vec<String>, Outcome> {
        let dir = folder(&work.join("scripts"))
            .map_err(|err| io_failed("No se pudo preparar la carpeta de scripts", &err))?;
        let path = dir.join(name);
        write_atomic(&path, body.as_bytes())
            .map_err(|err| io_failed("No se pudo escribir el script", &err))?;
        let cmd = powershell(&self.root, &text(&path), args);
        match self.runner.run(&cmd, LIST_TIMEOUT) {
            Err(err) => Err(launch_failed(&cmd, &err)),
            Ok(result) if result.timed_out => Err(timed_out(result, LIST_TIMEOUT)),
            Ok(result) if result.code != Some(0) => Err(Outcome {
                code: result.code.map(i64::from),
                tail: result.tail,
                ..Outcome::new(StepStatus::Failed)
            }),
            Ok(result) => Ok(result.tail),
        }
    }

    fn signed(&mut self, work: &Path, file: &Path, publisher: &str) -> Result<(), Outcome> {
        let tail = self.script(
            work,
            "signature.ps1",
            SIGNATURE,
            &["-Path".to_owned(), text(file)],
        )?;
        let value = |key: &str| tail.iter().find_map(|l| l.strip_prefix(key)).map(str::trim);
        if value("status=") == Some("Valid") && value("signer=") == Some(publisher) {
            return Ok(());
        }
        let mut out = Outcome::failed(&format!(
            "La firma del instalador no es válida o no es de «{publisher}». No se ha instalado nada."
        ));
        out.tail.extend(tail);
        Err(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn portable(
        &mut self,
        dirs: &Dirs,
        app: &App,
        work: &Path,
        file: &Path,
        exe: &str,
        zipped: bool,
        undo: impl Fn(Vec<String>, Option<String>) -> UndoEntry,
    ) -> Outcome {
        if zipped && let Err(err) = check_zip(file) {
            return io_failed("El zip no es seguro y no se ha instalado nada", &err);
        }
        let home = dirs.apps.join(&app.id);
        let staging = dirs.apps.join(format!("{}.part", app.id));
        let prepared = clear(&staging).and_then(|()| folder(&staging));
        if let Err(err) = prepared {
            return io_failed("No se pudo preparar la carpeta de la app", &err);
        }
        let placed = if zipped {
            self.unzip(file, &staging)
        } else {
            fs::copy(file, staging.join(exe))
                .map(|_| ())
                .map_err(|err| io_failed("No se pudo copiar el programa", &err))
        };
        let placed = placed.and_then(|()| {
            if staging.join(exe).is_file() {
                Ok(())
            } else {
                Err(Outcome::failed(&format!("El paquete no trae «{exe}».")))
            }
        });
        let placed = placed.and_then(|()| {
            clear(&home)
                .and_then(|()| fs::rename(&staging, &home))
                .map_err(|err| io_failed("No se pudo mover la app a su carpeta", &err))
        });
        if let Err(out) = placed {
            let _ = clear(&staging);
            return out;
        }
        let mut paths = vec![text(&home)];
        let mut out = Outcome::new(StepStatus::Ok);
        let link = dirs.programs.join(format!("{}.lnk", link_name(app)));
        let args = [
            "-Link".to_owned(),
            text(&link),
            "-Target".to_owned(),
            text(&home.join(exe)),
        ];
        match self.script(work, "shortcut.ps1", SHORTCUT, &args) {
            Ok(_) => paths.push(text(&link)),
            Err(failed) => {
                out.tail = failed.tail;
                out.tail
                    .push("No se pudo crear el acceso directo en el menú Inicio.".to_owned());
            }
        }
        out.undo.push(undo(paths, None));
        out
    }

    fn unzip(&mut self, file: &Path, into: &Path) -> Result<(), Outcome> {
        let cmd = tar_extract(&self.root, &text(file), &text(into));
        match self.runner.run(&cmd, INSTALL_TIMEOUT) {
            Err(err) => return Err(launch_failed(&cmd, &err)),
            Ok(result) if result.timed_out => return Err(timed_out(result, INSTALL_TIMEOUT)),
            Ok(result) if result.code != Some(0) => {
                let mut out = Outcome::failed("No se pudo descomprimir el zip.");
                out.code = result.code.map(i64::from);
                out.tail.splice(0..0, result.tail);
                return Err(out);
            }
            Ok(_) => {}
        }
        no_links(into).map_err(|err| io_failed("El zip dejó un enlace y no se ha instalado", &err))
    }
}
