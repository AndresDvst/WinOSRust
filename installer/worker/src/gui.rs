use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use winosrust_core::atomic::write_atomic;
use winosrust_core::plan::{Plan, Process};
use winosrust_core::rules::{ItemId, Selection};
use winosrust_core::run::{Event, Log, Next, StepStatus, append_line, next_action};

use crate::WorkerError;
use crate::exec::{Attempt, Executor, Outcome};
use crate::files::{
    ATTEMPTS, READY, SELECTION, USER_EVENTS, event, finished, now, read_capped, read_events,
    user_run,
};
use crate::worker::load_plan;

pub const DENIED: &str = "Sin permiso de administrador";
pub const GONE: &str = "El proceso de administrador se cerró antes de acabar.";
pub const STOPPED: &str = "Se dejó de esperar al proceso de administrador.";

#[derive(Clone, Copy)]
pub enum Peer<'a> {
    Denied,
    Running(&'a dyn Fn() -> bool),
}

pub struct UserConfig<'a> {
    pub run_dir: &'a Path,
    pub worker_events: Option<&'a Path>,
    pub plan: &'a Plan,
    pub boot: &'a str,
    pub poll: Duration,
    pub stop: &'a dyn Fn() -> bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserExit {
    Done,
    NeedReboot,
    Stopped,
}

pub fn write_selection(
    user_root: &Path,
    run: &str,
    sel: &Selection,
) -> Result<PathBuf, WorkerError> {
    let dir = user_run(user_root, run);
    fs::create_dir_all(&dir)?;
    let path = dir.join(SELECTION);
    write_atomic(&path, &sel.to_bytes()?)?;
    Ok(path)
}

pub fn wait_plan(machine_run: &Path, alive: &dyn Fn() -> bool, poll: Duration) -> Option<Plan> {
    loop {
        let running = alive();
        if let Ok(plan) = load_plan(machine_run) {
            return Some(plan);
        }
        if !running {
            return None;
        }
        thread::sleep(poll);
    }
}

pub fn ready_token(machine_run: &Path) -> Option<String> {
    let bytes = read_capped(&machine_run.join(READY), 256).ok()?;
    String::from_utf8(bytes).ok()
}

pub fn wait_ready(
    machine_run: &Path,
    before: Option<&str>,
    alive: &dyn Fn() -> bool,
    poll: Duration,
) -> bool {
    loop {
        let running = alive();
        let token = ready_token(machine_run);
        if token.is_some() && token.as_deref() != before {
            return true;
        }
        if !running {
            return false;
        }
        thread::sleep(poll);
    }
}

fn worker_log(cfg: &UserConfig) -> Result<Vec<Event>, WorkerError> {
    cfg.worker_events.map_or(Ok(Vec::new()), read_events)
}

fn run_name(cfg: &UserConfig) -> String {
    cfg.run_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_owned()
}

pub fn retry(cfg: &UserConfig, items: &[ItemId]) -> Result<(), WorkerError> {
    let file = cfg.run_dir.join(USER_EVENTS);
    let user = read_events(&file)?;
    let worker = worker_log(cfg)?;
    let mut log = Log::from_files(cfg.plan, &user, &worker);
    for e in log.retry(cfg.plan, items, Process::User, cfg.boot, now()) {
        append_line(&file, &e)?;
    }
    Ok(())
}

fn absent(cfg: &UserConfig, log: &Log, text: &str) -> Vec<Event> {
    cfg.plan
        .steps
        .iter()
        .filter(|s| s.process == Process::Worker && !finished(log, &s.id))
        .map(|s| event(&s.id, cfg.boot, Outcome::failed(text), 0))
        .collect()
}

pub fn run(
    cfg: &UserConfig,
    exec: &mut dyn Executor,
    peer: Peer,
    on_event: &mut dyn FnMut(&Event),
) -> Result<UserExit, WorkerError> {
    fs::create_dir_all(cfg.run_dir)?;
    let file = cfg.run_dir.join(USER_EVENTS);
    let run = run_name(cfg);
    let mut missing: Vec<Event> = Vec::new();
    let record = |e: Event, on_event: &mut dyn FnMut(&Event)| -> Result<(), WorkerError> {
        append_line(&file, &e)?;
        on_event(&e);
        Ok(())
    };
    loop {
        let user = read_events(&file)?;
        let mut worker = worker_log(cfg)?;
        worker.extend(missing.iter().cloned());
        let log = Log::from_files(cfg.plan, &user, &worker);
        if (cfg.stop)() {
            for e in absent(cfg, &log, STOPPED) {
                on_event(&e);
            }
            return Ok(UserExit::Stopped);
        }
        match next_action(cfg.plan, &log, Process::User, cfg.boot) {
            Next::Run(id) => {
                let Some(step) = cfg.plan.steps.iter().find(|s| s.id == id) else {
                    return Err(WorkerError::Plan(format!("{id} is not in the plan")));
                };
                if (cfg.stop)() {
                    continue;
                }
                record(
                    event(&id, cfg.boot, Outcome::new(StepStatus::Started), 0),
                    on_event,
                )?;
                let start = Instant::now();
                let attempt = Attempt::new(cfg.run_dir.join(ATTEMPTS), &id);
                let outcome = exec.run(&run, step, &attempt);
                let ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                record(event(&id, cfg.boot, outcome, ms), on_event)?;
            }
            Next::Skip { step, because } => {
                let outcome = Outcome {
                    tail: vec![format!("No se hizo porque falló «{because}».")],
                    ..Outcome::new(StepStatus::Skipped)
                };
                if (cfg.stop)() {
                    continue;
                }
                record(event(&step, cfg.boot, outcome, 0), on_event)?;
            }
            Next::Done => return Ok(UserExit::Done),
            Next::NeedReboot => return Ok(UserExit::NeedReboot),
            Next::Wait => {
                let gone = match peer {
                    Peer::Denied => Some(DENIED),
                    Peer::Running(alive) => (!alive()).then_some(GONE),
                };
                match gone {
                    Some(text) if missing.is_empty() => {
                        let worker = worker_log(cfg)?;
                        let log = Log::from_files(cfg.plan, &user, &worker);
                        missing = absent(cfg, &log, text);
                        for e in &missing {
                            on_event(e);
                        }
                    }
                    _ => thread::sleep(cfg.poll),
                }
            }
        }
    }
}
