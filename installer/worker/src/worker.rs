use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::{Value, json};
use winosrust_core::atomic::write_atomic;
use winosrust_core::catalog::Catalog;
use winosrust_core::plan::{Plan, Process};
use winosrust_core::rules::{Env, Resolution, Selection, resolve};
use winosrust_core::run::{Event, Log, Next, StepStatus, append_line, next_action, owned};
use winosrust_core::state::{Mode, Pending, State, UndoRecord, apply_event};

use crate::WorkerError;
use crate::exec::{Attempt, Executor, Outcome};
use crate::files::{
    APPLIED, ATTEMPTS, DETACHED, FILE_CAP, PLAN, READY, RETRIED, SELECTION, SELECTION_CAP,
    USER_EVENTS, WORKER_EVENTS, ensure_dir, event, finished, lock_path, machine_run, note_error,
    now, plain, read_capped, read_events, read_optional, record_path, state_path, user_run,
    user_selection, valid_run,
};
use crate::lock::Lock;

pub const PLAN_SCHEMA: u32 = 1;

pub struct Config<'a> {
    pub machine: &'a Path,
    pub user_root: &'a Path,
    pub selection: &'a Path,
    pub catalog: &'a Catalog,
    pub env: &'a Env,
    pub boot: &'a str,
    pub poll: Duration,
    pub idle: Duration,
    pub resume: bool,
    pub sid: &'a str,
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
    pub worker_reboot: bool,
}

fn bad_plan(err: impl ToString) -> WorkerError {
    WorkerError::Plan(err.to_string())
}

fn parse_plan(bytes: &[u8]) -> Result<(Plan, u64), WorkerError> {
    let mut file: Value = serde_json::from_slice(bytes).map_err(bad_plan)?;
    let schema = file.get("schema").and_then(Value::as_u64).unwrap_or(0);
    if schema != u64::from(PLAN_SCHEMA) {
        return Err(WorkerError::PlanSchema(
            u32::try_from(schema).unwrap_or(u32::MAX),
        ));
    }
    let seq = file
        .get("seq")
        .and_then(Value::as_u64)
        .ok_or_else(|| bad_plan("no seq"))?;
    let plan = serde_json::from_value(file["plan"].take()).map_err(bad_plan)?;
    Ok((plan, seq))
}

fn read_plan(machine_run: &Path) -> Result<Option<(Plan, u64)>, WorkerError> {
    read_optional(&machine_run.join(PLAN), FILE_CAP)?
        .map(|bytes| parse_plan(&bytes))
        .transpose()
}

pub fn load_plan(machine_run: &Path) -> Result<Plan, WorkerError> {
    Ok(parse_plan(&read_capped(&machine_run.join(PLAN), FILE_CAP)?)?.0)
}

struct Other {
    name: String,
    seq: u64,
    plan: Plan,
}

fn other_runs(cfg: &Config, me: &str) -> Result<Vec<Other>, WorkerError> {
    let mut found = Vec::new();
    for entry in fs::read_dir(cfg.machine.join("runs"))? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name == me || !valid_run(&name) {
            continue;
        }
        let read = plain(&entry.path())
            .map_err(WorkerError::from)
            .and_then(|()| read_plan(&entry.path()));
        match read {
            Ok(Some((plan, seq))) => found.push(Other { name, seq, plan }),
            Ok(None) => {}
            Err(err) => {
                return Err(WorkerError::Plan(format!(
                    "the run {name} cannot be read, so the worker stops ({err})"
                )));
            }
        }
    }
    Ok(found)
}

fn unfinished(cfg: &Config, name: &str, plan: &Plan) -> bool {
    let user = read_events(&user_run(cfg.user_root, name).join(USER_EVENTS)).unwrap_or_default();
    let worker =
        read_events(&machine_run(cfg.machine, name).join(WORKER_EVENTS)).unwrap_or_default();
    let log = Log::from_files(plan, &user, &worker);
    !plan.steps.iter().all(|s| finished(&log, &s.id))
}

struct Prepared {
    plan: Plan,
    selection: Selection,
    seq: u64,
    resumed: bool,
}

fn prepare(cfg: &Config, dir: &Path, others: &[Other]) -> Result<Prepared, WorkerError> {
    if let Some((plan, seq)) = read_plan(dir)? {
        let selection = Selection::from_bytes(&read_capped(&dir.join(SELECTION), SELECTION_CAP)?)?;
        return Ok(Prepared {
            plan,
            selection,
            seq,
            resumed: true,
        });
    }
    let selection = Selection::from_bytes(&read_capped(cfg.selection, SELECTION_CAP)?)?;
    let plan = match resolve(cfg.catalog, &selection, cfg.env) {
        Ok(Resolution::Plan(plan)) => plan,
        Ok(Resolution::Questions(_)) => return Err(WorkerError::Incomplete),
        Err(errors) => return Err(WorkerError::Rules(errors)),
    };
    write_atomic(&dir.join(SELECTION), &selection.to_bytes()?)?;
    let seq = others.iter().map(|o| o.seq).max().unwrap_or(0) + 1;
    let file = json!({ "schema": PLAN_SCHEMA, "seq": seq, "plan": plan });
    write_atomic(
        &dir.join(PLAN),
        &serde_json::to_vec_pretty(&file).map_err(bad_plan)?,
    )?;
    Ok(Prepared {
        plan,
        selection,
        seq,
        resumed: false,
    })
}

fn read_number_pair(path: &Path) -> Result<(usize, usize), WorkerError> {
    let Some(bytes) = read_optional(path, 64)? else {
        return Ok((0, 0));
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut parts = text.split_whitespace().map(str::parse::<usize>);
    match (parts.next(), parts.next()) {
        (Some(Ok(user)), Some(Ok(worker))) => Ok((user, worker)),
        _ => Err(WorkerError::Plan(format!("{} is damaged", path.display()))),
    }
}

struct Run<'a> {
    cfg: &'a Config<'a>,
    id: String,
    dir: PathBuf,
    plan: Plan,
    selection: Selection,
    newest: bool,
    current: (State, UndoRecord),
    written: Option<(State, UndoRecord)>,
    applied: (usize, usize),
    user_events: PathBuf,
    worker_events: PathBuf,
    detached: PathBuf,
}

type Current = ((State, UndoRecord), Option<(usize, usize)>);

fn load(machine: &Path, dir: &Path, selection: &Selection) -> Result<Current, WorkerError> {
    let state = read_optional(&state_path(machine), FILE_CAP)?;
    let record = read_optional(&record_path(machine), FILE_CAP)?;
    let applied = match (&state, &record) {
        (Some(_), Some(_)) => Some(read_number_pair(&dir.join(APPLIED))?),
        _ => None,
    };
    let state = match state {
        Some(bytes) => State::from_bytes(&bytes)?,
        None => State::new(
            Mode::Installed,
            env!("CARGO_PKG_VERSION"),
            selection.clone(),
        ),
    };
    let record = match record {
        Some(bytes) => UndoRecord::from_bytes(&bytes)?,
        None => UndoRecord::new(),
    };
    Ok(((state, record), applied))
}

impl Run<'_> {
    fn persist(&mut self, user: &[Event], worker: &[Event]) -> Result<usize, WorkerError> {
        let log = Log::from_files(&self.plan, user, worker);
        let (state, record) = &mut self.current;
        if self.newest {
            state.selection = self.selection.clone();
        }
        let kept = (!self.newest).then(|| (state.owners.clone(), state.assoc.clone()));
        let fresh = [
            (
                Process::Worker,
                worker.get(self.applied.1..).unwrap_or_default(),
            ),
            (
                Process::User,
                user.get(self.applied.0..).unwrap_or_default(),
            ),
        ];
        let mut refused = Vec::new();
        let start = record.recorded().len();
        for (from, events) in fresh {
            for e in owned(&self.plan, from, events) {
                if let Err(err) = apply_event(
                    state,
                    record,
                    self.cfg.catalog,
                    &self.plan,
                    &log,
                    from,
                    &self.id,
                    e,
                ) {
                    refused.push(format!("Se ignoró un evento de «{}»: {err}", e.step));
                }
            }
        }
        record.sign(start, self.cfg.sid);
        if let Some((owners, assoc)) = kept {
            state.owners.extend(owners);
            state.assoc.extend(assoc);
        }
        for text in &refused {
            note_error(self.cfg.machine, Some(&self.id), text)?;
        }
        if self.written.as_ref() != Some(&self.current) {
            let record_file = record_path(self.cfg.machine);
            write_atomic(&record_file, &self.current.1.to_bytes()?)?;
            write_atomic(&state_path(self.cfg.machine), &self.current.0.to_bytes()?)?;
            self.written = Some(self.current.clone());
        }
        let applied = (user.len(), worker.len());
        if applied != self.applied {
            write_atomic(
                &self.dir.join(APPLIED),
                format!("{} {}", applied.0, applied.1).as_bytes(),
            )?;
            self.applied = applied;
        }
        Ok(refused.len())
    }

    fn append(&self, e: &Event) -> Result<(), WorkerError> {
        match plain(&self.worker_events) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
            _ => {}
        }
        Ok(append_line(&self.worker_events, e)?)
    }

    fn retry(&self) -> Result<(), WorkerError> {
        let bytes = read_capped(self.cfg.selection, SELECTION_CAP)?;
        let wanted = Selection::from_bytes(&bytes)?;
        if wanted.retry.is_empty() {
            return Ok(());
        }
        let modified = fs::metadata(self.cfg.selection)?
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        let mut key = format!("{modified}\n").into_bytes();
        key.extend(wanted.to_bytes()?);
        let marker = self.dir.join(RETRIED);
        if read_optional(&marker, SELECTION_CAP + 64)?.as_deref() == Some(key.as_slice()) {
            return Ok(());
        }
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
        write_atomic(&marker, &key)?;
        Ok(())
    }

    fn settle_pending(&mut self, others: &[Other]) {
        let Some(p) = self.current.0.pending.clone() else {
            return;
        };
        if p.boot == self.cfg.boot {
            return;
        }
        let open = if p.run == self.id {
            unfinished(self.cfg, &self.id, &self.plan)
        } else {
            others
                .iter()
                .find(|o| o.name == p.run)
                .is_some_and(|o| unfinished(self.cfg, &o.name, &o.plan))
        };
        if !open {
            self.current.0.pending = p.temp_exe.map(|exe| Pending {
                reboot: false,
                temp_exe: Some(exe),
                ..p
            });
        }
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
    run_then(cfg, exec, &mut |_| {})
}

pub fn run_then(
    cfg: &Config,
    exec: &mut dyn Executor,
    after: &mut dyn FnMut(Option<&Report>),
) -> Result<Report, WorkerError> {
    let result = execute(cfg, exec, after);
    if let Err(err) = &result {
        let run = crate::files::run_id(cfg.selection).ok();
        let _ = note_error(cfg.machine, run.as_deref(), &err.to_string());
    }
    result
}

fn execute(
    cfg: &Config,
    exec: &mut dyn Executor,
    after: &mut dyn FnMut(Option<&Report>),
) -> Result<Report, WorkerError> {
    if !cfg.machine.exists() {
        fs::create_dir_all(cfg.machine)?;
    }
    plain(cfg.machine)?;
    let id = user_selection(cfg.user_root, cfg.selection)?;
    let _lock = Lock::acquire(&lock_path(cfg.machine))?;
    let result = locked(cfg, exec, id);
    after(result.as_ref().ok());
    result
}

fn locked(cfg: &Config, exec: &mut dyn Executor, id: String) -> Result<Report, WorkerError> {
    ensure_dir(&cfg.machine.join("undo"))?;
    ensure_dir(&cfg.machine.join("runs"))?;
    let dir = machine_run(cfg.machine, &id);
    ensure_dir(&dir)?;
    let others = other_runs(cfg, &id)?;
    if cfg.resume && read_plan(&dir)?.is_none() {
        return Err(WorkerError::NotResumable(format!(
            "la instalación {id} no tiene plan guardado"
        )));
    }
    let prepared = prepare(cfg, &dir, &others)?;
    if prepared.resumed
        && let Some(newer) = others
            .iter()
            .filter(|o| o.seq > prepared.seq)
            .find(|o| unfinished(cfg, &o.name, &o.plan))
    {
        return Err(WorkerError::Superseded(newer.name.clone()));
    }
    let (current, applied) = load(cfg.machine, &dir, &prepared.selection)?;
    let earlier = || -> Result<bool, WorkerError> {
        let worker = read_events(&dir.join(WORKER_EVENTS))?;
        let log = Log::from_files(&prepared.plan, &[], &worker);
        Ok(prepared
            .plan
            .steps
            .iter()
            .filter(|s| s.process == Process::Worker)
            .any(|s| log.rebooted(&s.id).is_some_and(|boot| boot != cfg.boot)))
    };
    if cfg.resume
        && !(current
            .0
            .pending
            .as_ref()
            .is_some_and(|p| p.reboot && p.run == id && p.boot != cfg.boot)
            && earlier()?)
    {
        return Err(WorkerError::NotResumable(format!(
            "la instalación {id} no espera un reinicio de un arranque anterior"
        )));
    }
    let mut run = Run {
        cfg,
        newest: others.iter().all(|o| o.seq < prepared.seq),
        plan: prepared.plan,
        selection: prepared.selection,
        written: applied.map(|_| current.clone()),
        current,
        applied: applied.unwrap_or_default(),
        user_events: user_run(cfg.user_root, &id).join(USER_EVENTS),
        detached: user_run(cfg.user_root, &id).join(DETACHED),
        worker_events: dir.join(WORKER_EVENTS),
        dir,
        id,
    };
    if !cfg.resume {
        run.retry()?;
    }
    run.settle_pending(&others);
    write_atomic(
        &run.dir.join(READY),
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
            rejected += run.persist(&user, &worker)?;
        }
        let log = Log::from_files(&run.plan, &user, &worker);
        let idle = quiet.elapsed() >= cfg.idle || run.detached.exists();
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
                let attempt = Attempt::new(run.dir.join(ATTEMPTS), &step.id);
                let outcome = exec.run(&run.id, &step, &attempt);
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
            Next::NeedReboot
                if idle
                    || matches!(
                        next_action(&run.plan, &log, Process::User, cfg.boot),
                        Next::NeedReboot | Next::Done
                    ) =>
            {
                Exit::NeedReboot
            }
            Next::Done if run.summary_done(&log) => Exit::Done,
            Next::Done | Next::Wait
                if matches!(
                    next_action(&run.plan, &log, Process::User, cfg.boot),
                    Next::NeedReboot
                ) =>
            {
                Exit::NeedReboot
            }
            Next::Done | Next::Wait if idle => Exit::UserGone,
            Next::NeedReboot | Next::Done | Next::Wait => {
                thread::sleep(cfg.poll);
                continue;
            }
        };
        let user = read_events(&run.user_events)?;
        let worker = read_events(&run.worker_events)?;
        rejected += run.persist(&user, &worker)?;
        let log = Log::from_files(&run.plan, &user, &worker);
        let worker_reboot = run
            .plan
            .steps
            .iter()
            .filter(|s| s.process == Process::Worker)
            .any(|s| log.rebooted(&s.id) == Some(cfg.boot));
        return Ok(Report {
            exit,
            rejected,
            worker_reboot,
        });
    }
}
