use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use winosrust_core::atomic::write_atomic;
use winosrust_core::catalog::Catalog;
use winosrust_core::plan::{Plan, Process};
use winosrust_core::rules::{Env, Resolution, Selection, resolve};
use winosrust_core::run::{Event, Log, Next, StepStatus, append_line, next_action, owned};
use winosrust_core::state::{Mode, State, UndoRecord, apply_event};

use crate::WorkerError;
use crate::exec::{Executor, Outcome};
use crate::files::{
    BASE_RECORD, BASE_STATE, PLAN, READY, SELECTION, USER_EVENTS, WORKER_EVENTS, event, finished,
    lock_path, machine_run, now, read_events, record_path, run_id, state_path,
};
use crate::lock::Lock;

pub struct Config<'a> {
    pub machine: &'a Path,
    pub selection: &'a Path,
    pub catalog: &'a Catalog,
    pub env: &'a Env,
    pub boot: &'a str,
    pub poll: Duration,
    pub idle: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Done,
    NeedReboot,
    UserGone,
}

impl Exit {
    pub fn code(self) -> u8 {
        match self {
            Exit::Done => 0,
            Exit::NeedReboot => 3,
            Exit::UserGone => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub exit: Exit,
    pub rejected: usize,
}

pub fn load_plan(machine_run: &Path) -> Result<Plan, WorkerError> {
    let bytes = fs::read(machine_run.join(PLAN))?;
    serde_json::from_slice(&bytes).map_err(|err| WorkerError::Plan(err.to_string()))
}

fn read_or<T>(
    path: &Path,
    parse: impl Fn(&[u8]) -> Result<T, winosrust_core::state::StateError>,
    missing: impl FnOnce() -> T,
) -> Result<T, WorkerError> {
    match fs::read(path) {
        Ok(bytes) => Ok(parse(&bytes)?),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(missing()),
        Err(err) => Err(err.into()),
    }
}

fn prepare(cfg: &Config, dir: &Path) -> Result<(Plan, Selection), WorkerError> {
    if dir.join(PLAN).exists() {
        let sel = Selection::from_bytes(&fs::read(dir.join(SELECTION))?)?;
        return Ok((load_plan(dir)?, sel));
    }
    let bytes = fs::read(cfg.selection)?;
    write_atomic(&dir.join(SELECTION), &bytes)?;
    let sel = Selection::from_bytes(&bytes)?;
    let plan = match resolve(cfg.catalog, &sel, cfg.env) {
        Ok(Resolution::Plan(plan)) => plan,
        Ok(Resolution::Questions(_)) => return Err(WorkerError::Incomplete),
        Err(errors) => return Err(WorkerError::Rules(errors)),
    };
    let state = read_or(&state_path(cfg.machine), State::from_bytes, || {
        State::new(Mode::Installed, env!("CARGO_PKG_VERSION"), sel.clone())
    })?;
    let record = read_or(
        &record_path(cfg.machine),
        UndoRecord::from_bytes,
        UndoRecord::new,
    )?;
    write_atomic(&dir.join(BASE_STATE), &state.to_bytes()?)?;
    write_atomic(&dir.join(BASE_RECORD), &record.to_bytes()?)?;
    let json =
        serde_json::to_vec_pretty(&plan).map_err(|err| WorkerError::Plan(err.to_string()))?;
    write_atomic(&dir.join(PLAN), &json)?;
    Ok((plan, sel))
}

struct Run<'a> {
    cfg: &'a Config<'a>,
    id: String,
    plan: Plan,
    selection: Selection,
    base: (State, UndoRecord),
    written: Option<(State, UndoRecord)>,
    user_events: PathBuf,
    worker_events: PathBuf,
}

impl Run<'_> {
    fn persist(&mut self, user: &[Event], worker: &[Event]) -> Result<usize, WorkerError> {
        let log = Log::from_files(&self.plan, user, worker);
        let (mut state, mut record) = self.base.clone();
        state.selection = self.selection.clone();
        let mut rejected = 0;
        for (from, events) in [(Process::Worker, worker), (Process::User, user)] {
            for e in owned(&self.plan, from, events) {
                let applied = apply_event(
                    &mut state,
                    &mut record,
                    self.cfg.catalog,
                    &self.plan,
                    &log,
                    from,
                    &self.id,
                    e,
                );
                rejected += usize::from(applied.is_err());
            }
        }
        if self.written.as_ref() != Some(&(state.clone(), record.clone())) {
            let record_file = record_path(self.cfg.machine);
            if let Some(parent) = record_file.parent() {
                fs::create_dir_all(parent)?;
            }
            write_atomic(&record_file, &record.to_bytes()?)?;
            write_atomic(&state_path(self.cfg.machine), &state.to_bytes()?)?;
            self.written = Some((state, record));
        }
        Ok(rejected)
    }

    fn append(&self, e: &Event) -> Result<(), WorkerError> {
        Ok(append_line(&self.worker_events, e)?)
    }

    fn retry(&self) -> Result<(), WorkerError> {
        let wanted = fs::read(self.cfg.selection)
            .ok()
            .and_then(|bytes| Selection::from_bytes(&bytes).ok());
        let Some(wanted) = wanted.filter(|w| !w.retry.is_empty()) else {
            return Ok(());
        };
        let user = read_events(&self.user_events)?;
        let worker = read_events(&self.worker_events)?;
        let mut log = Log::from_files(&self.plan, &user, &worker);
        for e in log.retry(
            &self.plan,
            &wanted.retry,
            Process::Worker,
            self.cfg.boot,
            now(),
        ) {
            self.append(&e)?;
        }
        Ok(())
    }

    fn summary_done(&self, log: &Log) -> bool {
        self.plan
            .steps
            .iter()
            .filter(|s| s.phase == 9)
            .all(|s| finished(log, &s.id))
    }
}

pub fn run(cfg: &Config, exec: &mut dyn Executor) -> Result<Report, WorkerError> {
    let id = run_id(cfg.selection)?;
    let user_dir = cfg
        .selection
        .parent()
        .ok_or_else(|| WorkerError::BadRun(cfg.selection.display().to_string()))?;
    fs::create_dir_all(cfg.machine)?;
    let _lock = Lock::acquire(&lock_path(cfg.machine))?;
    let dir = machine_run(cfg.machine, &id);
    fs::create_dir_all(&dir)?;
    let (plan, selection) = prepare(cfg, &dir)?;
    let base = (
        State::from_bytes(&fs::read(dir.join(BASE_STATE))?)?,
        UndoRecord::from_bytes(&fs::read(dir.join(BASE_RECORD))?)?,
    );
    let mut run = Run {
        cfg,
        id,
        plan,
        selection,
        base,
        written: None,
        user_events: user_dir.join(USER_EVENTS),
        worker_events: dir.join(WORKER_EVENTS),
    };
    run.retry()?;
    write_atomic(
        &dir.join(READY),
        format!("{} {}", std::process::id(), crate::files::new_run_id()).as_bytes(),
    )?;
    let mut seen = None;
    let mut quiet = Instant::now();
    let mut rejected = 0;
    loop {
        let user = read_events(&run.user_events)?;
        let worker = read_events(&run.worker_events)?;
        if seen != Some((user.len(), worker.len())) {
            seen = Some((user.len(), worker.len()));
            quiet = Instant::now();
            rejected = run.persist(&user, &worker)?;
        }
        let log = Log::from_files(&run.plan, &user, &worker);
        let exit = match next_action(&run.plan, &log, Process::Worker, cfg.boot) {
            Next::Run(step_id) => {
                let Some(step) = run.plan.steps.iter().find(|s| s.id == step_id).cloned() else {
                    return Err(WorkerError::Plan(format!("{step_id} is not in the plan")));
                };
                run.append(&event(
                    &step.id,
                    cfg.boot,
                    Outcome::new(StepStatus::Started),
                    0,
                ))?;
                let start = Instant::now();
                let outcome = exec.run(&run.id, &step);
                let ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                run.append(&event(&step.id, cfg.boot, outcome, ms))?;
                continue;
            }
            Next::Skip { step, because } => {
                let outcome = Outcome {
                    tail: vec![format!("No se hizo porque falló «{because}».")],
                    ..Outcome::new(StepStatus::Skipped)
                };
                run.append(&event(&step, cfg.boot, outcome, 0))?;
                continue;
            }
            Next::NeedReboot => Exit::NeedReboot,
            Next::Done if run.summary_done(&log) => Exit::Done,
            Next::Done | Next::Wait if quiet.elapsed() >= cfg.idle => Exit::UserGone,
            Next::Done | Next::Wait => {
                thread::sleep(cfg.poll);
                continue;
            }
        };
        return Ok(Report { exit, rejected });
    }
}
