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
use crate::files::{ensure_dir, machine_run};
use crate::process::{CmdResult, Runner};
use crate::resume::remove_task;
use crate::system::SCRIPTS;

pub const EXE: &str = "winosrust.exe";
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
}

impl Install {
    pub fn exe(&self) -> PathBuf {
        self.dir.join(EXE)
    }
}

pub fn copy_verified(source: &Path, dest: &Path) -> io::Result<Copied> {
    let bytes = fs::read(source)?;
    if fs::read(dest).is_ok_and(|old| old == bytes) {
        return Ok(Copied::Same);
    }
    write_atomic(dest, &bytes)?;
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
    let exe = install.exe();
    let copied = (install.secure)(&install.dir).and_then(|()| copy_verified(&install.source, &exe));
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

pub fn uninstall_self(
    runner: &mut dyn Runner,
    root: &SystemRoot,
    install: &Install,
    machine: &Path,
    remove: &mut dyn FnMut(&Path) -> io::Result<()>,
) -> Result<(), String> {
    register(runner, root, install, &machine.join(SCRIPTS), true)?;
    remove_task(runner, root, machine)?;
    for path in [install.exe(), install.dir.clone()] {
        remove(&path).map_err(|err| format!("No se pudo borrar {}: {err}", path.display()))?;
    }
    Ok(())
}
