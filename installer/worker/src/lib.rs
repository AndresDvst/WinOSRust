use std::fmt;
use std::io;
use std::process::ExitCode;

use winosrust_core::cli::WorkerTask;
use winosrust_core::rules::RuleError;
use winosrust_core::run::LogError;
use winosrust_core::state::StateError;

pub mod archive;
pub mod config;
pub mod download;
pub mod exec;
pub mod files;
pub mod gui;
pub mod install;
pub mod installers;
pub mod lock;
pub mod process;
pub mod resume;
pub mod system;
pub mod undo;
pub mod user;
pub mod verify;
mod winrust;
pub mod worker;

#[cfg(windows)]
pub mod icon;
#[cfg(windows)]
pub mod registry;
#[cfg(windows)]
pub mod windows;

#[derive(Debug)]
pub enum WorkerError {
    Locked,
    BadRun(String),
    Io(io::Error),
    State(StateError),
    Rules(Vec<RuleError>),
    Incomplete,
    Log(LogError),
    Plan(String),
    PlanSchema(u32),
    Superseded(String),
    Boot(io::Error),
    NotResumable(String),
}

pub const LOCKED: &str = "La instalación anterior sigue en marcha en segundo plano. Espera a que termine y vuelve a intentarlo.";

impl fmt::Display for WorkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorkerError::Locked => write!(f, "{LOCKED}"),
            WorkerError::BadRun(path) => write!(f, "{path:?} is not inside a run folder"),
            WorkerError::Io(err) => write!(f, "{err}"),
            WorkerError::State(err) => write!(f, "{err}"),
            WorkerError::Rules(errors) => {
                let list: Vec<String> = errors.iter().map(ToString::to_string).collect();
                write!(
                    f,
                    "the selection breaks {} rules: {}",
                    errors.len(),
                    list.join("; ")
                )
            }
            WorkerError::Incomplete => write!(f, "the selection still has open questions"),
            WorkerError::Log(err) => write!(f, "{err}"),
            WorkerError::Plan(err) => write!(f, "plan.json: {err}"),
            WorkerError::PlanSchema(found) => write!(
                f,
                "plan.json has schema {found}, this version reads schema {}",
                worker::PLAN_SCHEMA
            ),
            WorkerError::Superseded(run) => write!(
                f,
                "La instalación más reciente ({run}) no ha terminado. Termina o deshaz la instalación más reciente antes de reanudar esta."
            ),
            WorkerError::Boot(err) => write!(f, "could not read the boot id: {err}"),
            WorkerError::NotResumable(why) => {
                write!(
                    f,
                    "La tarea de reanudación no tiene nada que seguir: {why}."
                )
            }
        }
    }
}

impl std::error::Error for WorkerError {}

impl From<io::Error> for WorkerError {
    fn from(err: io::Error) -> Self {
        WorkerError::Io(err)
    }
}

impl From<StateError> for WorkerError {
    fn from(err: StateError) -> Self {
        WorkerError::State(err)
    }
}

impl From<LogError> for WorkerError {
    fn from(err: LogError) -> Self {
        WorkerError::Log(err)
    }
}

pub fn holds_exe(task: &WorkerTask) -> bool {
    matches!(task, WorkerTask::Apply(_) | WorkerTask::Resume(_))
}

#[cfg(windows)]
pub fn restrict_dll_search() {
    windows::restrict_dll_search();
}

#[cfg(windows)]
pub fn run_cli(task: WorkerTask) -> ExitCode {
    windows::worker_main(task)
}

#[cfg(not(windows))]
pub fn run_cli(task: WorkerTask) -> ExitCode {
    eprintln!("the worker only runs on Windows ({task:?})");
    ExitCode::FAILURE
}

#[cfg(windows)]
pub fn uninstall_cli() -> ExitCode {
    windows::uninstall_main()
}

#[cfg(not(windows))]
pub fn uninstall_cli() -> ExitCode {
    eprintln!("--uninstall-self only runs on Windows");
    ExitCode::FAILURE
}
