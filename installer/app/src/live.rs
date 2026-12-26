use std::cell::Cell;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use winosrust_core::atomic::write_atomic;
use winosrust_core::catalog::{App, Catalog};
use winosrust_core::drivers::Search;
use winosrust_core::hw::Detected;
use winosrust_core::plan::{Plan, Process, StepAction};
use winosrust_core::rules::Selection;
use winosrust_core::run::{Event, Log};
use winosrust_core::state::{Pending, State};
use winosrust_worker::WorkerError;
use winosrust_worker::exec::Executor;
use winosrust_worker::files::{
    DETACHED, ERROR, ERROR_CAP, FILE_CAP, LINE, SELECTION, SELECTION_CAP, USER_EVENTS,
    WORKER_EVENTS, finished, machine_run, read_capped, read_events, read_optional, state_path,
    user_run, valid_run,
};
use winosrust_worker::gui::{self, Peer, UserConfig, UserExit};
use winosrust_worker::undo::Revert;
use winosrust_worker::worker::load_plan;

pub const NOTES: usize = 20;
pub const LINGER: Duration = Duration::from_secs(60);
pub const ABSENT: &str = "No hay ninguna instalación a medias.";
pub const UNTRUSTED: &str =
    "la carpeta del proceso de administrador no existe o no es de confianza";
pub const MISMATCH: &str = "El plan del proceso de administrador no coincide con tu selección, así que esta ventana no ejecuta ningún paso.";
pub const LOCK: &str = "gui.lock";
pub const TAKEN: &str = "WinOSRust ya está abierto en otra ventana o sigue instalando en segundo plano. Espera a que termine antes de empezar otra instalación.";
pub const NOT_READY: &str = "El proceso de administrador no llegó a estar listo para reintentar, así que esta ventana no ejecuta ningún paso.";
pub const UNCHECKED: &str = "No se pudo comprobar si WinOSRust ya está abierto";
pub const ELEVATED: &str =
    "Abre WinOSRust sin \"Ejecutar como administrador\"; ya pedirá permiso cuando haga falta.";
pub const NO_TASK: &str =
    "No se pudo usar la tarea de reanudación, así que se vuelve a pedir permiso de administrador";
pub const MANUAL: &str = "Después de reiniciar, abre WinOSRust a mano para terminar la instalación";
pub const CRASHED: &str = "La instalación se detuvo por un fallo interno. Revisa el registro.";

pub enum Launched {
    Running(Box<dyn Fn() -> bool + Send>),
    Denied,
    Failed(String),
}

pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub trait Host: Send + Sync {
    fn machine(&self) -> PathBuf;
    fn trusted(&self, machine: &Path) -> bool;
    fn elevated(&self) -> bool;
    fn user_root(&self) -> PathBuf;
    fn boot(&self) -> Result<String, String>;
    fn poll(&self) -> Duration;
    fn quiet(&self) -> Duration;
    fn launch(&self, selection: &Path) -> Launched;
    fn executor(&self) -> Box<dyn Executor + Send>;
    fn open_folder(&self, dir: &Path) -> Result<(), String>;
    fn export_dir(&self) -> Result<PathBuf, String>;
    fn reboot(&self) -> Result<(), String>;
    fn hardware(&self, catalog: &Catalog) -> Detected;
    fn search_drivers(&self) -> Search;
    fn relaunch(&self, selection: &Path) -> Launched;
    fn resume_at_logon(&self, on: bool) -> Result<(), String>;
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn session_started(&self) {}
    fn session_ended(&self) {}
    fn undoer(&self) -> Box<dyn Revert + Send>;
    fn launch_undo(&self) -> Launched;
    fn user_sid(&self) -> Result<String, String>;
    fn catalog(&self) -> Catalog {
        Catalog::embedded()
    }
    fn installed_icons(&self, apps: &[App]) -> Vec<(String, Pixels)>;
    fn fetch_icon(&self, url: &str, out: &Path) -> bool;
}

pub fn machine_root(host: &dyn Host) -> Option<PathBuf> {
    let machine = host.machine();
    host.trusted(&machine).then_some(machine)
}

pub fn machine_dir(host: &dyn Host, run: &str) -> Option<PathBuf> {
    machine_root(host).map(|machine| machine_run(&machine, run))
}

pub enum Msg {
    Event(Event),
    Plan(Plan),
    Note(String),
    Exit(Result<UserExit, String>),
}

pub struct Job {
    pub host: Arc<dyn Host>,
    pub run: String,
    pub boot: String,
    pub expected: Plan,
    pub ready: Option<Option<String>>,
    pub relaunch: bool,
    pub cancel: Arc<AtomicBool>,
}

struct Busy(Arc<AtomicBool>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub(crate) struct Ended(pub(crate) Arc<dyn Host>);

impl Drop for Ended {
    fn drop(&mut self) {
        self.0.session_ended();
    }
}

static SESSIONS: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

pub fn spawn(job: Job, tx: Sender<Msg>, wake: Box<dyn Fn() + Send>) -> Arc<AtomicBool> {
    let busy = Arc::new(AtomicBool::new(true));
    let guard = Busy(busy.clone());
    job.host.session_started();
    let ended = Ended(job.host.clone());
    let handle = thread::spawn(move || {
        let _ended = ended;
        let tx = tx;
        let guard = guard;
        let mut exit = session(&job, &tx, &*wake);
        if !matches!(exit, Ok(UserExit::Done | UserExit::NeedReboot))
            && let Err(err) = detach(&*job.host, &job.run)
        {
            exit = Err(exit
                .err()
                .map_or(err.clone(), |text| format!("{text} {err}")));
        }
        drop(guard);
        let _ = tx.send(Msg::Exit(exit));
        wake();
    });
    let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    sessions.retain(|h| !h.is_finished());
    sessions.push(handle);
    busy
}

pub fn wait_all() {
    let handles = std::mem::take(&mut *SESSIONS.lock().unwrap_or_else(PoisonError::into_inner));
    for handle in handles {
        let _ = handle.join();
    }
}

struct Watch<'a> {
    job: &'a Job,
    user: PathBuf,
    seen: Cell<(u64, u64)>,
    since: Cell<Instant>,
    gone: Cell<bool>,
}

impl Watch<'_> {
    fn size(path: Option<PathBuf>) -> u64 {
        path.and_then(|p| fs::metadata(p).ok())
            .map_or(0, |m| m.len())
    }

    fn alive(&self, note: &dyn Fn(String)) -> bool {
        if self.gone.get() {
            return false;
        }
        let host = &*self.job.host;
        let now = (
            Self::size(Some(self.user.clone())),
            Self::size(machine_dir(host, &self.job.run).map(|d| d.join(WORKER_EVENTS))),
        );
        if now != self.seen.get() {
            self.seen.set(now);
            self.since.set(host.now());
            return true;
        }
        if host.now().saturating_duration_since(self.since.get()) < host.quiet() {
            return true;
        }
        self.gone.set(true);
        note(format!(
            "El proceso de administrador no dio señales en {} min, así que se dejó de esperar.",
            host.quiet().as_secs().div_ceil(60).max(1)
        ));
        false
    }
}

fn session(job: &Job, tx: &Sender<Msg>, wake: &dyn Fn()) -> Result<UserExit, String> {
    let host = &*job.host;
    let user = user_run(&host.user_root(), &job.run);
    let poll = host.poll();
    let note = |text: String| {
        let _ = tx.send(Msg::Note(text));
        wake();
    };
    let selection = user.join(SELECTION);
    let mut started = match job.relaunch.then(|| host.relaunch(&selection)) {
        Some(Launched::Failed(text)) => {
            note(format!("{NO_TASK} ({text})."));
            host.launch(&selection)
        }
        Some(started) => started,
        None => host.launch(&selection),
    };
    let dead = match (&started, &job.ready) {
        (Launched::Running(alive), Some(before)) if job.relaunch => {
            let up = || !job.cancel.load(Ordering::SeqCst) && alive();
            wait(job, &up, |dir| {
                gui::ready_token(dir).filter(|t| before.as_deref() != Some(t.as_str()))
            })
            .is_none()
                && !job.cancel.load(Ordering::SeqCst)
        }
        _ => false,
    };
    if dead {
        note(format!(
            "{NO_TASK} (el proceso de administrador no respondió)."
        ));
        started = host.launch(&selection);
    }
    let launched: Box<dyn Fn() -> bool + Send> = match started {
        Launched::Running(alive) => alive,
        Launched::Denied if job.ready.is_some() => {
            return Err(format!(
                "{}, así que esta ventana no ejecuta ningún paso.",
                gui::DENIED
            ));
        }
        Launched::Denied => {
            let stop = || job.cancel.load(Ordering::SeqCst);
            return run_user(job, &job.expected, Peer::Denied, &stop, tx, wake);
        }
        Launched::Failed(text) => {
            note(format!(
                "No se pudo abrir el proceso de administrador: {text}"
            ));
            Box::new(|| false)
        }
    };
    let watch = Watch {
        job,
        user: user.join(USER_EVENTS),
        seen: Cell::new((u64::MAX, u64::MAX)),
        since: Cell::new(host.now()),
        gone: Cell::new(false),
    };
    let alive = || !job.cancel.load(Ordering::SeqCst) && launched() && watch.alive(&note);
    let stop = || job.cancel.load(Ordering::SeqCst) || watch.gone.get();
    if let Some(before) = &job.ready
        && wait(job, &alive, |dir| {
            gui::ready_token(dir).filter(|t| before.as_deref() != Some(t.as_str()))
        })
        .is_none()
    {
        return Err(NOT_READY.into());
    }
    let plan = match wait(job, &alive, |dir| load_plan(dir).ok()) {
        Some(plan) if !same_user_steps(&plan, &job.expected) => return Err(MISMATCH.into()),
        Some(plan) => {
            let _ = tx.send(Msg::Plan(plan.clone()));
            wake();
            plan
        }
        None => job.expected.clone(),
    };
    let exit = run_user(job, &plan, Peer::Running(&alive), &stop, tx, wake);
    let deadline = Instant::now() + LINGER;
    while alive() && Instant::now() < deadline {
        thread::sleep(poll);
    }
    exit
}

fn wait<T>(job: &Job, alive: &dyn Fn() -> bool, found: impl Fn(&Path) -> Option<T>) -> Option<T> {
    loop {
        let running = alive();
        if let Some(dir) = machine_dir(&*job.host, &job.run)
            && let Some(value) = found(&dir)
        {
            return Some(value);
        }
        if !running {
            return None;
        }
        thread::sleep(job.host.poll());
    }
}

fn run_user(
    job: &Job,
    plan: &Plan,
    peer: Peer,
    stop: &dyn Fn() -> bool,
    tx: &Sender<Msg>,
    wake: &dyn Fn(),
) -> Result<UserExit, String> {
    let host = &*job.host;
    let user = user_run(&host.user_root(), &job.run);
    let worker_events = machine_dir(host, &job.run).map(|d| d.join(WORKER_EVENTS));
    let cfg = UserConfig {
        run_dir: &user,
        worker_events: worker_events.as_deref(),
        plan,
        boot: &job.boot,
        poll: host.poll(),
        stop,
    };
    let mut exec = host.executor();
    gui::run(&cfg, &mut *exec, peer, &mut |e: &Event| {
        let _ = tx.send(Msg::Event(e.clone()));
        wake();
    })
    .map_err(|err| err.to_string())
}

pub fn same_user_steps(a: &Plan, b: &Plan) -> bool {
    let user = |plan: &Plan| -> Vec<(String, StepAction)> {
        plan.steps
            .iter()
            .filter(|s| s.process == Process::User)
            .map(|s| (s.id.clone(), s.action.clone()))
            .collect()
    };
    user(a) == user(b)
}

pub fn user_events(host: &dyn Host, run: &str) -> Result<Vec<Event>, WorkerError> {
    read_events(&user_run(&host.user_root(), run).join(USER_EVENTS))
}

pub fn worker_events(host: &dyn Host, run: &str) -> Result<Vec<Event>, WorkerError> {
    machine_dir(host, run).map_or(Ok(Vec::new()), |dir| read_events(&dir.join(WORKER_EVENTS)))
}

pub fn worker_plan(host: &dyn Host, run: &str) -> Result<Plan, String> {
    let dir =
        machine_dir(host, run).ok_or_else(|| format!("No se puede reanudar: {UNTRUSTED}."))?;
    load_plan(&dir).map_err(|err| err.to_string())
}

pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(LINE)
        .collect()
}

pub fn error_mark(host: &dyn Host, run: &str) -> u64 {
    machine_dir(host, run)
        .and_then(|dir| fs::symlink_metadata(dir.join(ERROR)).ok())
        .map_or(0, |m| m.len())
}

pub fn notes(host: &dyn Host, run: &str, from: u64) -> Vec<String> {
    let Some(dir) = machine_dir(host, run) else {
        return Vec::new();
    };
    let path = dir.join(ERROR);
    match read_optional(&path, ERROR_CAP) {
        Ok(Some(bytes)) => {
            let start = usize::try_from(from)
                .ok()
                .filter(|start| *start <= bytes.len())
                .unwrap_or(0);
            let text = String::from_utf8_lossy(&bytes[start..]);
            let lines: Vec<String> = text
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(clean)
                .collect();
            lines[lines.len().saturating_sub(NOTES)..].to_vec()
        }
        Ok(None) => Vec::new(),
        Err(err) => vec![clean(&format!("No se pudo leer {}: {err}", path.display()))],
    }
}

fn pending(host: &dyn Host) -> Result<Pending, String> {
    let machine = machine_root(host).ok_or(ABSENT)?;
    let bytes = read_optional(&state_path(&machine), FILE_CAP)
        .map_err(|err| err.to_string())?
        .ok_or(ABSENT)?;
    let state = State::from_bytes(&bytes).map_err(|err| err.to_string())?;
    state
        .pending
        .filter(|p| p.reboot && valid_run(&p.run))
        .ok_or_else(|| ABSENT.to_owned())
}

pub fn pending_run(host: &dyn Host) -> Result<String, String> {
    pending(host).map(|p| p.run)
}

pub fn resumable(host: &dyn Host, resolve: &dyn Fn(&Selection) -> Option<Plan>) -> Option<String> {
    let p = pending(host).ok()?;
    if host.boot().ok()? == p.boot {
        return None;
    }
    resolve(&selection(host, &p.run).ok()?)?;
    let plan = worker_plan(host, &p.run).ok()?;
    let log = Log::from_files(
        &plan,
        &user_events(host, &p.run).ok()?,
        &worker_events(host, &p.run).ok()?,
    );
    (!plan.steps.iter().all(|s| finished(&log, &s.id))).then_some(p.run)
}

pub fn selection(host: &dyn Host, run: &str) -> Result<Selection, String> {
    let path = user_run(&host.user_root(), run).join(SELECTION);
    let bytes = read_capped(&path, SELECTION_CAP).map_err(|err| err.to_string())?;
    Selection::from_bytes(&bytes).map_err(|err| err.to_string())
}

pub fn export(host: &dyn Host, run: &str) -> Result<PathBuf, String> {
    let machine = machine_dir(host, run);
    let files = [
        (
            USER_EVENTS,
            Some(user_run(&host.user_root(), run).join(USER_EVENTS)),
        ),
        (
            WORKER_EVENTS,
            machine.as_ref().map(|d| d.join(WORKER_EVENTS)),
        ),
        (ERROR, machine.as_ref().map(|d| d.join(ERROR))),
    ];
    let mut text = Vec::new();
    for (name, path) in files {
        text.extend(format!("== {name} ==\n").into_bytes());
        match path.map(|p| read_optional(&p, FILE_CAP)) {
            Some(Ok(Some(bytes))) => text.extend(bytes),
            Some(Ok(None)) => text.extend(b"(no existe)\n"),
            Some(Err(err)) => text.extend(format!("(no se pudo leer: {err})\n").into_bytes()),
            None => text.extend(format!("({UNTRUSTED})\n").into_bytes()),
        }
        if !text.ends_with(b"\n") {
            text.push(b'\n');
        }
    }
    let target = host
        .export_dir()?
        .join(format!("WinOSRust-registro-{run}.txt"));
    write_atomic(&target, &text).map_err(|err| err.to_string())?;
    Ok(target)
}

pub fn detach(host: &dyn Host, run: &str) -> Result<(), String> {
    fs::write(user_run(&host.user_root(), run).join(DETACHED), b"1")
        .map_err(|err| format!("No se pudo avisar al proceso de administrador: {err}"))
}

pub fn attach(host: &dyn Host, run: &str) -> Result<(), String> {
    match fs::remove_file(user_run(&host.user_root(), run).join(DETACHED)) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("No se pudo preparar el reintento: {err}"))
        }
        _ => Ok(()),
    }
}

pub fn check_claim(host: &dyn Host) -> Result<(), String> {
    match claim(host) {
        Claim::Held => Ok(()),
        Claim::Taken => Err(TAKEN.into()),
        Claim::Failed(err) => Err(format!("{UNCHECKED}: {err}.")),
    }
}

pub enum Claim {
    Held,
    Taken,
    Failed(String),
}

static LOCKS: Mutex<Vec<(PathBuf, File)>> = Mutex::new(Vec::new());

pub fn claim(host: &dyn Host) -> Claim {
    let root = host.user_root();
    let path = root.join(LOCK);
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    if locks.iter().any(|(held, _)| *held == path) {
        return Claim::Held;
    }
    let open = fs::create_dir_all(&root).and_then(|()| {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
    });
    let file = match open {
        Ok(file) => file,
        Err(err) => return Claim::Failed(err.to_string()),
    };
    match file.try_lock() {
        Ok(()) => {
            locks.push((path, file));
            Claim::Held
        }
        Err(TryLockError::WouldBlock) => Claim::Taken,
        Err(TryLockError::Error(err)) => Claim::Failed(err.to_string()),
    }
}
