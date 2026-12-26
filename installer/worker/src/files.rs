use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use winosrust_core::run::{Event, Log, StepStatus};

use crate::WorkerError;
use crate::exec::Outcome;

pub const STATE: &str = "state.json";
pub const PLAN: &str = "plan.json";
pub const SELECTION: &str = "selection.json";
pub const USER_EVENTS: &str = "events-user.jsonl";
pub const WORKER_EVENTS: &str = "events-worker.jsonl";
pub const READY: &str = "ready";
pub const BASE_STATE: &str = "base-state.json";
pub const BASE_RECORD: &str = "base-record.json";

pub fn state_path(machine: &Path) -> PathBuf {
    machine.join(STATE)
}

pub fn record_path(machine: &Path) -> PathBuf {
    machine.join("undo").join("record.json")
}

pub fn lock_path(machine: &Path) -> PathBuf {
    machine.join("lock")
}

pub fn machine_run(machine: &Path, run: &str) -> PathBuf {
    machine.join("runs").join(run)
}

pub fn user_run(user: &Path, run: &str) -> PathBuf {
    user.join("runs").join(run)
}

pub fn run_id(selection: &Path) -> Result<String, WorkerError> {
    let bad = || WorkerError::BadRun(selection.display().to_string());
    let name = selection
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .ok_or_else(bad)?;
    let valid = (1..=64).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if valid {
        Ok(name.to_owned())
    } else {
        Err(bad())
    }
}

pub fn new_run_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("r{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn read_events(path: &Path) -> Result<Vec<Event>, WorkerError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Log::parse(&bytes)?),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err.into()),
    }
}

pub fn finished(log: &Log, step: &str) -> bool {
    log.status(step)
        .is_some_and(|s| !matches!(s, StepStatus::Started | StepStatus::Retry))
}

pub fn event(step: &str, boot: &str, outcome: Outcome, ms: u64) -> Event {
    Event {
        t: now(),
        boot: boot.to_owned(),
        step: step.to_owned(),
        status: outcome.status,
        code: outcome.code,
        ms,
        tail: outcome.tail,
        undo: outcome.undo,
    }
}
