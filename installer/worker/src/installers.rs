use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use winosrust_core::args::{Cmd, powershell, tar_extract};
use winosrust_core::atomic::write_atomic;
use winosrust_core::catalog::{App, Format, Hive, RegType, Source};
use winosrust_core::run::StepStatus;
use winosrust_core::state::{UndoEntry, UndoRecord};

use crate::archive::{check_zip, only_listed};
use crate::download::{discard, fetch, sha256_file, text};
use crate::exec::{Attempt, Outcome};
use crate::files::{machine_run, plain, record_path};
use crate::process::Runner;
use crate::system::{INSTALL_TIMEOUT, LIST_TIMEOUT, System, launch_failed, timed_out};
use crate::verify::{msi_log, trusted};

pub const MISMATCH: &str = "El sha256 no coincide con el del catálogo. No se ha instalado nada.";
pub(crate) const NO_DIRS: &str = "No se encontraron las carpetas de instalación de WinOSRust.";
const LATER: &str = "Este tipo de instalación llega en una versión posterior de WinOSRust.";
const OUTSIDE: &str = "La app quedaría fuera de las carpetas de WinOSRust: no se instala.";
const SIGNATURE: &str = include_str!("../scripts/signature.ps1");
const SHORTCUT: &str = include_str!("../scripts/shortcut.ps1");
const LOG_CAP: u64 = 64 << 20;
pub(crate) const FONTS_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";
const FONTS_UNREADABLE: &str = "No se pudo leer el registro de fuentes";
const NO_REGISTRY: &str = "Este proceso no puede escribir en el registro de Windows.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    pub apps: PathBuf,
    pub programs: PathBuf,
    pub startup: PathBuf,
    pub fonts: PathBuf,
}

enum Kind<'a> {
    Msi,
    Exe(&'a [String]),
    Zip(&'a str),
    Bin(String),
    Font(&'a str),
}

impl Kind<'_> {
    fn extension(&self) -> &'static str {
        match self {
            Kind::Msi => "msi",
            Kind::Zip(_) | Kind::Font(_) => "zip",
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

struct Job<'a> {
    run: &'a str,
    step: &'a str,
    app: &'a App,
    dirs: Dirs,
    work: PathBuf,
    earlier: bool,
}

impl Job<'_> {
    fn done(&self) -> StepStatus {
        if self.earlier {
            StepStatus::Ok
        } else {
            StepStatus::AlreadyDone
        }
    }

    fn home(&self) -> PathBuf {
        self.dirs.apps.join(&self.app.id)
    }

    fn link(&self) -> PathBuf {
        self.dirs
            .programs
            .join(format!("{}.lnk", link_name(self.app)))
    }

    fn undo(&self, paths: Vec<String>, product: Option<String>) -> UndoEntry {
        UndoEntry::App {
            run: self.run.to_owned(),
            step: self.step.to_owned(),
            paths,
            product,
            sha256: None,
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

fn font_names(app: &App, exe: &str) -> (String, String) {
    let file = exe.rsplit(['/', '\\']).next().unwrap_or(exe).to_owned();
    let kind = if file.to_ascii_lowercase().ends_with(".otf") {
        "OpenType"
    } else {
        "TrueType"
    };
    (file, format!("{} ({kind})", app.name))
}

pub fn removable(dirs: &Dirs, path: &Path) -> bool {
    let link = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
    let font = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"));
    inside(&dirs.apps, path)
        || (link && (inside(&dirs.programs, path) || inside(&dirs.startup, path)))
        || (font && inside(&dirs.fonts, path))
}

fn inside(dir: &Path, path: &Path) -> bool {
    path.parent() == Some(dir)
        && matches!(path.components().next_back(), Some(Component::Normal(_)))
}

fn ours(machine: &Path, link: &Path) -> bool {
    let shown = text(link);
    read_capped(&record_path(machine))
        .ok()
        .and_then(|bytes| UndoRecord::from_bytes(&bytes).ok())
        .is_some_and(|record| {
            record
                .entries()
                .iter()
                .any(|e| matches!(e, UndoEntry::App { paths, .. } if paths.contains(&shown)))
        })
}

fn read_capped(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(LOG_CAP)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(crate) fn folder(path: &Path) -> io::Result<PathBuf> {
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

pub(crate) fn io_failed(what: &str, err: &io::Error) -> Outcome {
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
                    Format::Font => match exe {
                        Some(exe) => Kind::Font(exe),
                        None => {
                            return Outcome::failed("El catálogo no dice qué fuente trae el zip.");
                        }
                    },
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
        let job = Job {
            run,
            step,
            app,
            work: machine_run(&self.work, run),
            dirs,
            earlier,
        };
        if let Kind::Font(exe) = &kind {
            match self.font_in_place(&job, exe) {
                Err(out) => return out,
                Ok(true) => return Outcome::new(job.done()),
                Ok(false) => {}
            }
        }
        if let Some(exe) = kind.portable() {
            if !inside(&job.dirs.apps, &job.home()) || !inside(&job.dirs.programs, &job.link()) {
                return Outcome::failed(OUTSIDE);
            }
            if job.home().join(exe).is_file() {
                if !earlier {
                    return Outcome::new(StepStatus::AlreadyDone);
                }
                return self.linked(&job, exe, Outcome::new(StepStatus::Ok));
            }
        }
        let downloads = match folder(&job.work.join("downloads")) {
            Ok(dir) => dir,
            Err(err) => return io_failed("No se pudo preparar la carpeta de descargas", &err),
        };
        let file = downloads.join(format!("{}.{}", app.id, kind.extension()));
        if let Err(out) = fetch(&mut self.runner, &self.root, source, url, headers, &file) {
            return out;
        }
        if let Err(out) = self.verified(&job, source, &file) {
            discard(&file);
            return out;
        }
        if let Err(err) = attempt.mark() {
            return io_failed("No se pudo apuntar el intento de instalación", &err);
        }
        let out = match kind {
            Kind::Msi => self.msi_job(&job, &file),
            Kind::Exe(args) => self.installer(&file, args),
            Kind::Zip(exe) => self.portable(&job, &file, exe, true),
            Kind::Bin(exe) => self.portable(&job, &file, &exe, false),
            Kind::Font(exe) => self.font(&job, &file, exe),
        };
        if out.status != StepStatus::Failed {
            discard(&file);
        }
        out
    }

    fn verified(&mut self, job: &Job<'_>, source: &Source, file: &Path) -> Result<(), Outcome> {
        let (pin, signer) = match source {
            Source::Github { sha256, .. } => (Some(sha256), None),
            Source::Vendor {
                sha256,
                publisher,
                min_version,
                ..
            } => (sha256.as_ref(), Some((publisher, min_version))),
            _ => return Err(Outcome::failed(LATER)),
        };
        if let Some(pin) = pin {
            match sha256_file(file) {
                Ok(found) if &found == pin => {}
                Ok(_) => return Err(Outcome::failed(MISMATCH)),
                Err(err) => return Err(io_failed("No se pudo leer la descarga", &err)),
            }
        }
        match signer {
            Some((publisher, min_version)) => {
                self.signed(&job.work, file, publisher, min_version.as_deref())
            }
            None => Ok(()),
        }
    }

    fn msi_job(&mut self, job: &Job<'_>, file: &Path) -> Outcome {
        let logs = match folder(&job.work.join("logs")) {
            Ok(dir) => dir,
            Err(err) => return io_failed("No se pudo preparar la carpeta de registros", &err),
        };
        let log_path = logs.join(format!("{}.msi.log", job.app.id));
        let mut out = self.msi(&text(file), &text(&log_path));
        if out.status == StepStatus::Failed {
            return out;
        }
        let log = read_capped(&log_path)
            .map(|b| msi_log(&b))
            .unwrap_or_default();
        if out.status == StepStatus::AlreadyDone || log.installed {
            if out.status != StepStatus::RebootNeeded {
                out.status = job.done();
            }
            if !job.earlier {
                return out;
            }
        }
        match log.product {
            Some(code) => out.undo.push(job.undo(vec![], Some(code))),
            None => out
                .tail
                .push("No se encontró el código de producto en el registro de msiexec.".to_owned()),
        }
        out
    }

    pub(crate) fn installer(&mut self, file: &Path, args: &[String]) -> Outcome {
        self.command(&Cmd {
            program: text(file),
            args: args.to_vec(),
        })
    }

    pub(crate) fn command(&mut self, cmd: &Cmd) -> Outcome {
        match self.runner.run(cmd, INSTALL_TIMEOUT) {
            Err(err) => launch_failed(cmd, &err),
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

    pub(crate) fn script(
        &mut self,
        work: &Path,
        name: &str,
        body: &str,
        args: &[String],
        timeout: Duration,
    ) -> Result<Vec<String>, Outcome> {
        let dir = folder(&work.join("scripts"))
            .map_err(|err| io_failed("No se pudo preparar la carpeta de scripts", &err))?;
        let path = dir.join(name);
        write_atomic(&path, body.as_bytes())
            .map_err(|err| io_failed("No se pudo escribir el script", &err))?;
        let cmd = powershell(&self.root, &text(&path), args);
        match self.runner.run(&cmd, timeout) {
            Err(err) => Err(launch_failed(&cmd, &err)),
            Ok(result) if result.timed_out => Err(timed_out(result, timeout)),
            Ok(result) if result.code != Some(0) => Err(Outcome {
                code: result.code.map(i64::from),
                tail: result.tail,
                ..Outcome::new(StepStatus::Failed)
            }),
            Ok(result) => Ok(result.tail),
        }
    }

    fn signed(
        &mut self,
        work: &Path,
        file: &Path,
        publisher: &str,
        min_version: Option<&str>,
    ) -> Result<(), Outcome> {
        let report = file.with_extension("signature");
        discard(&report);
        let args = [
            "-Path".to_owned(),
            text(file),
            "-Out".to_owned(),
            text(&report),
        ];
        let checked = self
            .script(work, "signature.ps1", SIGNATURE, &args, LIST_TIMEOUT)
            .map(|_| {
                let text = read_capped(&report).unwrap_or_default();
                trusted(&String::from_utf8_lossy(&text), publisher, min_version)
            });
        discard(&report);
        match checked? {
            true => Ok(()),
            false => Err(Outcome::failed(&format!(
                "La firma del instalador no es válida, no es de «{publisher}» o es una versión antigua. No se ha instalado nada."
            ))),
        }
    }

    fn portable(&mut self, job: &Job<'_>, file: &Path, exe: &str, zipped: bool) -> Outcome {
        let names = if zipped {
            match check_zip(file) {
                Ok(names) => Some(names),
                Err(err) => {
                    return io_failed("El zip no es seguro y no se ha instalado nada", &err);
                }
            }
        } else {
            None
        };
        let home = job.home();
        let staging = job.dirs.apps.join(format!("{}.part", job.app.id));
        let prepared = clear(&staging).and_then(|()| folder(&staging));
        if let Err(err) = prepared {
            return io_failed("No se pudo preparar la carpeta de la app", &err);
        }
        let placed = if let Some(names) = &names {
            self.unzip(file, &staging, names)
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
        self.linked(job, exe, Outcome::new(StepStatus::Ok))
    }

    fn linked(&mut self, job: &Job<'_>, exe: &str, mut out: Outcome) -> Outcome {
        let home = job.home();
        let mut paths = vec![text(&home)];
        let mut links = vec![(job.link(), "el menú Inicio")];
        if job.app.roles.iter().any(|r| r == "interface") {
            let start = job.dirs.startup.join(format!("{}.lnk", link_name(job.app)));
            links.push((start, "el inicio automático"));
        }
        for (link, place) in links {
            if link.exists() && !ours(&self.work, &link) {
                out.tail.push(format!(
                    "Ya había un acceso directo «{}» en {place}: se deja como estaba.",
                    link_name(job.app)
                ));
                continue;
            }
            let args = [
                "-Link".to_owned(),
                text(&link),
                "-Target".to_owned(),
                text(&home.join(exe)),
            ];
            match self.script(&job.work, "shortcut.ps1", SHORTCUT, &args, LIST_TIMEOUT) {
                Ok(_) => paths.push(text(&link)),
                Err(failed) => {
                    out.tail.extend(failed.tail);
                    out.tail
                        .push(format!("No se pudo crear el acceso directo en {place}."));
                }
            }
        }
        out.undo.push(job.undo(paths, None));
        out
    }

    fn font_in_place(&self, job: &Job<'_>, exe: &str) -> Result<bool, Outcome> {
        let settings = self
            .settings
            .as_ref()
            .ok_or_else(|| Outcome::failed(NO_REGISTRY))?;
        let (file, value) = font_names(job.app, exe);
        let registered = settings
            .read(Hive::Hklm, FONTS_KEY, &value)
            .map_err(|err| io_failed(FONTS_UNREADABLE, &err))?
            .is_some_and(|v| v.eq_ignore_ascii_case(&file));
        Ok(registered && job.dirs.fonts.join(&file).is_file())
    }

    fn font(&mut self, job: &Job<'_>, file: &Path, exe: &str) -> Outcome {
        let names = match check_zip(file) {
            Ok(names) => names,
            Err(err) => return io_failed("El zip no es seguro y no se ha instalado nada", &err),
        };
        let staging = job.work.join("fonts").join(&job.app.id);
        if let Err(err) = clear(&staging).and_then(|()| folder(&staging)) {
            return io_failed("No se pudo preparar la carpeta de la fuente", &err);
        }
        let mut undo = Vec::new();
        let placed = self
            .unzip(file, &staging, &names)
            .and_then(|()| self.place_font(job, &staging.join(exe), exe, &mut undo));
        let _ = clear(&staging);
        let mut out = match placed {
            Ok(()) => Outcome::new(StepStatus::Ok),
            Err(out) => out,
        };
        out.undo = undo;
        out
    }

    fn place_font(
        &mut self,
        job: &Job<'_>,
        found: &Path,
        exe: &str,
        undo: &mut Vec<UndoEntry>,
    ) -> Result<(), Outcome> {
        if !found.is_file() {
            return Err(Outcome::failed(&format!("El paquete no trae «{exe}».")));
        }
        let (name, value) = font_names(job.app, exe);
        let target = job.dirs.fonts.join(&name);
        let copy_failed =
            |err: io::Error| io_failed("No se pudo copiar la fuente a Windows\\Fonts", &err);
        folder(&job.dirs.fonts).map_err(copy_failed)?;
        if target.is_file() {
            let same = sha256_file(&target)
                .and_then(|theirs| sha256_file(found).map(|ours| ours == theirs))
                .map_err(copy_failed)?;
            if !same {
                return Err(Outcome::failed(&format!(
                    "Ya hay otra fuente «{name}» en Windows\\Fonts: no se ha tocado."
                )));
            }
        } else {
            let hash = sha256_file(found).map_err(copy_failed)?;
            let part = job.dirs.fonts.join(format!("{name}.part"));
            let copied = fs::copy(found, &part).and_then(|_| fs::rename(&part, &target));
            if let Err(err) = copied {
                let _ = fs::remove_file(&part);
                return Err(copy_failed(err));
            }
            let mut entry = job.undo(vec![text(&target)], None);
            if let UndoEntry::App { sha256, .. } = &mut entry {
                *sha256 = Some(hash);
            }
            undo.push(entry);
        }
        let settings = self
            .settings
            .as_mut()
            .ok_or_else(|| Outcome::failed(NO_REGISTRY))?;
        let before = settings
            .read(Hive::Hklm, FONTS_KEY, &value)
            .map_err(|err| io_failed(FONTS_UNREADABLE, &err))?;
        if before.as_deref() == Some(name.as_str()) {
            return Ok(());
        }
        settings
            .write(Hive::Hklm, FONTS_KEY, &value, RegType::Sz, &name)
            .map_err(|err| io_failed("No se pudo registrar la fuente", &err))?;
        undo.push(UndoEntry::Registry {
            run: job.run.to_owned(),
            step: job.step.to_owned(),
            hive: Hive::Hklm,
            key: FONTS_KEY.to_owned(),
            name: value,
            value_type: RegType::Sz,
            before,
            after: Some(name),
            owner: job.app.id.clone(),
            target: None,
        });
        Ok(())
    }

    fn unzip(&mut self, file: &Path, into: &Path, names: &[String]) -> Result<(), Outcome> {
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
        only_listed(into, names).map_err(|err| {
            io_failed(
                "El zip dejó algo que no estaba en su índice y no se ha instalado",
                &err,
            )
        })
    }
}
