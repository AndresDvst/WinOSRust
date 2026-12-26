use std::time::Duration;

use winosrust_core::args::{
    Cmd, SystemRoot, WinPath, msiexec, winget_install, winget_list, winget_source_update,
};
use winosrust_core::catalog::{Catalog, Source};
use winosrust_core::plan::{Step, StepAction};
use winosrust_core::run::StepStatus;
use winosrust_core::winget_codes::{WingetClass, classify};

use crate::exec::{Attempt, Executor, Outcome};
use crate::process::{CmdResult, Runner};

pub const TAIL: usize = 3;
pub const LIST_TIMEOUT: Duration = Duration::from_secs(2 * 60);
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(30 * 60);

pub const FAMILY: &str = "Microsoft.DesktopAppInstaller_8wekyb3d8bbwe";
const PACKAGE: &str = "Microsoft.DesktopAppInstaller_";
const PUBLISHER: &str = "__8wekyb3d8bbwe";

pub fn winget_in(package_dir: &str, program_files: &str) -> Option<WinPath> {
    let prefix = format!(r"{}\WindowsApps\", program_files.trim_end_matches('\\'));
    let head = package_dir.get(..prefix.len())?;
    let name = package_dir.get(prefix.len()..)?;
    let starts = name
        .get(..PACKAGE.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(PACKAGE));
    let ends = name
        .len()
        .checked_sub(PUBLISHER.len())
        .and_then(|at| name.get(at..))
        .is_some_and(|p| p.eq_ignore_ascii_case(PUBLISHER));
    if !head.eq_ignore_ascii_case(&prefix) || name.contains('\\') || !starts || !ends {
        return None;
    }
    WinPath::new(&format!(r"{package_dir}\winget.exe")).ok()
}

fn version(full_name: &str) -> Option<Vec<u32>> {
    let rest = full_name.strip_prefix(PACKAGE)?;
    if !rest.ends_with(PUBLISHER) {
        return None;
    }
    let version = rest.split('_').next()?;
    version.split('.').map(|n| n.parse().ok()).collect()
}

pub fn pick_winget(packages: &[(String, String)], program_files: &str) -> Option<WinPath> {
    packages
        .iter()
        .filter_map(|(name, dir)| Some((version(name)?, winget_in(dir, program_files)?)))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, path)| path)
}

pub struct System<R: Runner> {
    pub catalog: Catalog,
    pub winget: Option<WinPath>,
    pub root: SystemRoot,
    pub runner: R,
    refreshed: bool,
}

fn launch_failed(cmd: &Cmd, err: &std::io::Error) -> Outcome {
    Outcome::failed(&format!("No se pudo ejecutar {}: {err}", cmd.program))
}

fn timed_out(result: CmdResult, limit: Duration) -> Outcome {
    let mut tail = result.tail;
    tail.push(format!(
        "Se pasó el tiempo máximo ({} min) y se detuvo.",
        limit.as_secs() / 60
    ));
    Outcome {
        tail,
        ..Outcome::new(StepStatus::Failed)
    }
}

impl<R: Runner> System<R> {
    pub fn new(catalog: Catalog, winget: Option<WinPath>, root: SystemRoot, runner: R) -> Self {
        System {
            catalog,
            winget,
            root,
            runner,
            refreshed: false,
        }
    }

    pub fn msi(&mut self, msi: &str, log: &str) -> Outcome {
        let cmd = msiexec(&self.root, msi, log);
        match self.runner.run(&cmd, INSTALL_TIMEOUT) {
            Err(err) => launch_failed(&cmd, &err),
            Ok(result) if result.timed_out => timed_out(result, INSTALL_TIMEOUT),
            Ok(result) => {
                let status = match result.code {
                    Some(0) => StepStatus::Ok,
                    Some(3010 | 1641) => StepStatus::RebootNeeded,
                    _ => StepStatus::Failed,
                };
                Outcome {
                    status,
                    code: result.code.map(i64::from),
                    tail: result.tail,
                    undo: Vec::new(),
                }
            }
        }
    }

    fn winget(&mut self, src: &Source, attempt: &Attempt) -> Outcome {
        let earlier = match attempt.earlier() {
            Ok(earlier) => earlier,
            Err(err) => {
                return Outcome::failed(&format!("No se pudo leer el registro de intentos: {err}"));
            }
        };
        let done = if earlier {
            StepStatus::Ok
        } else {
            StepStatus::AlreadyDone
        };
        let Some(winget) = self.winget.clone() else {
            return Outcome::failed(
                r"No se encontró winget (Instalador de aplicaciones) en Program Files\WindowsApps.",
            );
        };
        let (Some(list), Some(install)) = (winget_list(&winget, src), winget_install(&winget, src))
        else {
            return Outcome::failed("Esta app no se instala con winget.");
        };
        if !self.refreshed {
            self.refreshed = true;
            let _ = self
                .runner
                .run(&winget_source_update(&winget), LIST_TIMEOUT);
        }
        if let Ok(found) = self.runner.run(&list, LIST_TIMEOUT)
            && found.code == Some(0)
        {
            return Outcome {
                code: Some(0),
                tail: found.tail,
                ..Outcome::new(done)
            };
        }
        if let Err(err) = attempt.mark() {
            return Outcome::failed(&format!(
                "No se pudo apuntar el intento de instalación: {err}"
            ));
        }
        let result = match self.runner.run(&install, INSTALL_TIMEOUT) {
            Err(err) => return launch_failed(&install, &err),
            Ok(result) if result.timed_out => return timed_out(result, INSTALL_TIMEOUT),
            Ok(result) => result,
        };
        let Some(code) = result.code else {
            return Outcome {
                tail: result.tail,
                ..Outcome::failed("winget terminó sin código de salida.")
            };
        };
        let found = classify(code);
        let status = match found.class {
            WingetClass::Ok => StepStatus::Ok,
            WingetClass::Reboot => StepStatus::RebootNeeded,
            WingetClass::AlreadyInstalled => done,
            WingetClass::Failed => StepStatus::Failed,
        };
        let mut tail = result.tail;
        if status == StepStatus::Failed {
            tail.push(found.text.map_or_else(
                || format!("winget devolvió el código {code:#010x}."),
                str::to_owned,
            ));
        }
        Outcome {
            status,
            code: Some(i64::from(code)),
            tail,
            undo: Vec::new(),
        }
    }
}

impl<R: Runner> Executor for System<R> {
    fn run(&mut self, _run: &str, step: &Step, attempt: &Attempt) -> Outcome {
        let StepAction::Install(id) = &step.action else {
            return Outcome::failed("Este paso llega en una versión posterior de WinOSRust.");
        };
        let Some(source) = self
            .catalog
            .apps
            .iter()
            .find(|a| &a.id == id)
            .and_then(|a| a.source.clone())
        else {
            return Outcome::failed(&format!("La app «{id}» no está en el catálogo."));
        };
        match source {
            Source::Winget { .. } | Source::Msstore { .. } => self.winget(&source, attempt),
            _ => Outcome::failed(
                "Este tipo de instalación llega en una versión posterior de WinOSRust.",
            ),
        }
    }
}
