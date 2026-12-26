use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot, powershell};
use winosrust_core::atomic::write_atomic;
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;
use winosrust_core::task::{SELF_INSTALL_SCRIPT, UNINSTALL_KEY};

use crate::exec::Outcome;
use crate::files::{ensure_dir, machine_run, note_error, now};
use crate::process::{CmdResult, Runner};
use crate::resume::remove_task;
use crate::system::SCRIPTS;

pub const EXE: &str = "winosrust.exe";
pub const VERSION_FILE: &str = "version";
const OLD: &str = "winosrust.exe.old-";
const SCRIPT: &str = "selfinstall.ps1";
const TIMEOUT: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copied {
    New,
    Same,
}

#[derive(Debug, Clone)]
pub struct Install {
    pub source: PathBuf,
    pub dir: PathBuf,
    pub shortcut: PathBuf,
    pub version: String,
    pub secure: fn(&Path) -> io::Result<()>,
    pub held: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removed {
    Now,
    AtReboot,
}

pub trait Removal {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()>;
    fn delete(&mut self, path: &Path) -> io::Result<()>;
    fn later(&mut self, path: &Path) -> io::Result<()>;
}

impl Install {
    pub fn exe(&self) -> PathBuf {
        self.dir.join(EXE)
    }
}

pub fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    let first = fs::read(a)?;
    Ok(fs::read(b).is_ok_and(|other| other == first))
}

pub fn copy_verified(source: &Path, dest: &Path) -> io::Result<Copied> {
    copy_with(source, dest, &mut |path, bytes| write_atomic(path, bytes))
}

pub fn copy_with(
    source: &Path,
    dest: &Path,
    write: &mut dyn FnMut(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<Copied> {
    let bytes = fs::read(source)?;
    if fs::read(dest).is_ok_and(|old| old == bytes) {
        return Ok(Copied::Same);
    }
    write(dest, &bytes)?;
    if fs::read(dest)? != bytes {
        let _ = fs::remove_file(dest);
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} does not match {}", dest.display(), source.display()),
        ));
    }
    Ok(Copied::New)
}

fn text(path: &Path) -> io::Result<String> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not valid Unicode", path.display()),
        )
    })
}

fn register(
    runner: &mut dyn Runner,
    root: &SystemRoot,
    install: &Install,
    scripts: &Path,
    remove: bool,
) -> Result<CmdResult, String> {
    let cmd = (|| -> io::Result<Cmd> {
        ensure_dir(scripts)?;
        let script = scripts.join(SCRIPT);
        write_atomic(&script, SELF_INSTALL_SCRIPT.as_bytes())?;
        let mut args = vec![
            "-Exe".to_owned(),
            text(&install.exe())?,
            "-Shortcut".to_owned(),
            text(&install.shortcut)?,
            "-Version".to_owned(),
            install.version.clone(),
        ];
        if remove {
            args.push("-Remove".to_owned());
        }
        Ok(powershell(root, &text(&script)?, &args))
    })()
    .map_err(|err| format!("No se pudo preparar el registro de WinOSRust: {err}"))?;
    let result = runner
        .run(&cmd, TIMEOUT)
        .map_err(|err| format!("No se pudo ejecutar {}: {err}", cmd.program))?;
    if result.code == Some(0) && !result.timed_out {
        Ok(result)
    } else {
        let mut tail = result.tail;
        tail.push(
            "No se pudo registrar WinOSRust en el menú Inicio y en Aplicaciones instaladas."
                .to_owned(),
        );
        Err(tail.join("\n"))
    }
}

pub fn self_install(
    runner: &mut dyn Runner,
    root: &SystemRoot,
    install: Option<&Install>,
    work: &Path,
    run: &str,
    step: &str,
) -> Outcome {
    let Some(install) = install else {
        return Outcome::failed("No se sabe dónde instalar WinOSRust en este equipo.");
    };
    if !install.held {
        return Outcome::failed(
            "No se pudo bloquear el propio exe mientras se copia, así que no se instala en Program Files.",
        );
    }
    let exe = install.exe();
    let copied = (install.secure)(&install.dir).and_then(|()| {
        if !same_bytes(&install.source, &exe)?
            && let Some(found) = newer(&install.dir.join(VERSION_FILE), &install.version)
        {
            return Err(io::Error::other(format!(
                "ya está instalada la versión {found}, más nueva que esta ({}); abre esa",
                install.version
            )));
        }
        let copied = copy_verified(&install.source, &exe)?;
        write_atomic(&install.dir.join(VERSION_FILE), install.version.as_bytes())?;
        Ok(copied)
    });
    let copied = match copied {
        Ok(copied) => copied,
        Err(err) => {
            return Outcome::failed(&format!(
                "No se pudo copiar WinOSRust a {}: {err}",
                install.dir.display()
            ));
        }
    };
    let undo = vec![UndoEntry::SelfInstall {
        run: run.to_owned(),
        step: step.to_owned(),
        exe: exe.to_string_lossy().into_owned(),
        shortcut: install.shortcut.to_string_lossy().into_owned(),
        key: format!(r"HKLM\{UNINSTALL_KEY}"),
    }];
    let scripts = machine_run(work, run).join(SCRIPTS);
    match register(runner, root, install, &scripts, false) {
        Ok(result) => Outcome {
            code: result.code.map(i64::from),
            tail: if copied == Copied::Same {
                vec!["WinOSRust ya estaba instalado en esta versión.".to_owned()]
            } else {
                result.tail
            },
            undo,
            ..Outcome::new(StepStatus::Ok)
        },
        Err(text) => Outcome {
            tail: text.lines().map(str::to_owned).collect(),
            undo,
            ..Outcome::new(StepStatus::Failed)
        },
    }
}

fn numbers(text: &str) -> Option<Vec<u64>> {
    text.trim().split('.').map(|n| n.parse().ok()).collect()
}

fn newer(file: &Path, ours: &str) -> Option<String> {
    let found = fs::read_to_string(file).ok()?;
    (numbers(&found)? > numbers(ours)?).then(|| found.trim().to_owned())
}

fn ours_only(dir: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        if !name.to_str().is_some_and(|n| n.starts_with(OLD)) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn uninstall_self(
    runner: &mut dyn Runner,
    root: &SystemRoot,
    install: &Install,
    machine: &Path,
    files: &mut dyn Removal,
) -> Result<Removed, String> {
    let failed =
        |path: &Path, err: io::Error| format!("No se pudo borrar {}: {err}", path.display());
    let exe = install.exe();
    let old = install
        .dir
        .join(format!("{OLD}{}-{}", now(), std::process::id()));
    let moved = exe.exists();
    if moved {
        files.rename(&exe, &old).map_err(|err| {
            format!(
                "No se desinstaló: {} está en uso ({err}). Cierra WinOSRust y vuelve a intentarlo.",
                exe.display()
            )
        })?;
    }
    let unregistered = remove_task(runner, root, machine, true)
        .and_then(|()| register(runner, root, install, &machine.join(SCRIPTS), true).map(drop));
    if let Err(err) = unregistered {
        if moved && let Err(back) = files.rename(&old, &exe) {
            return Err(format!(
                "{err}\nNo se pudo devolver {} a su sitio: {back}",
                exe.display()
            ));
        }
        return Err(err);
    }
    let version = install.dir.join(VERSION_FILE);
    if let Err(err) = fs::remove_file(&version)
        && err.kind() != io::ErrorKind::NotFound
    {
        let _ = note_error(machine, None, &failed(&version, err));
    }
    let mut removed = Removed::Now;
    if moved && files.delete(&old).is_err() {
        files.later(&old).map_err(|err| failed(&old, err))?;
        removed = Removed::AtReboot;
    }
    if !install.dir.exists() {
        return Ok(removed);
    }
    let empty = fs::read_dir(&install.dir)
        .map_err(|err| failed(&install.dir, err))?
        .next()
        .is_none();
    if empty {
        fs::remove_dir(&install.dir).map_err(|err| failed(&install.dir, err))?;
    } else if ours_only(&install.dir).map_err(|err| failed(&install.dir, err))? {
        files
            .later(&install.dir)
            .map_err(|err| failed(&install.dir, err))?;
    }
    Ok(removed)
}
