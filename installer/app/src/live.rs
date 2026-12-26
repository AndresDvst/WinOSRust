use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use winosrust_core::atomic::write_atomic;
use winosrust_core::plan::Plan;
use winosrust_core::rules::Selection;
use winosrust_core::run::Event;
use winosrust_core::state::State;
use winosrust_worker::WorkerError;
use winosrust_worker::exec::Executor;
use winosrust_worker::files::{
    ERROR, ERROR_CAP, FILE_CAP, LINE, SELECTION, SELECTION_CAP, USER_EVENTS, WORKER_EVENTS,
    machine_run, read_capped, read_events, read_optional, state_path, user_run, valid_run,
};
use winosrust_worker::gui::{self, Peer, UserConfig, UserExit};

pub const NOTES: usize = 20;
pub const LINGER: Duration = Duration::from_secs(60);

pub enum Launched {
    Running(Box<dyn Fn() -> bool + Send>),
    Denied,
    Failed(String),
}

pub trait Host: Send + Sync {
    fn machine(&self) -> PathBuf;
    fn user_root(&self) -> PathBuf;
    fn boot(&self) -> Result<String, String>;
    fn poll(&self) -> Duration;
    fn launch(&self, selection: &Path) -> Launched;
    fn executor(&self) -> Box<dyn Executor + Send>;
    fn open_folder(&self, dir: &Path) -> Result<(), String>;
    fn export_dir(&self) -> Result<PathBuf, String>;
    fn reboot(&self) -> Result<(), String>;
}

pub enum Msg {
    Event(Event),
    Note(String),
    Exit(Result<UserExit, String>),
}

pub struct Job {
    pub host: Arc<dyn Host>,
    pub run: String,
    pub boot: String,
    pub plan: Plan,
    pub fresh: bool,
    pub ready: Option<Option<String>>,
}

pub fn spawn(job: Job, tx: Sender<Msg>, wake: Box<dyn Fn() + Send>) {
    thread::spawn(move || {
        let exit = session(&job, &tx, &*wake);
        let _ = tx.send(Msg::Exit(exit));
        wake();
    });
}

fn session(job: &Job, tx: &Sender<Msg>, wake: &dyn Fn()) -> Result<UserExit, String> {
    let machine = machine_run(&job.host.machine(), &job.run);
    let user = user_run(&job.host.user_root(), &job.run);
    let poll = job.host.poll();
    let note = |text: String| {
        let _ = tx.send(Msg::Note(text));
        wake();
    };
    let alive: Box<dyn Fn() -> bool + Send> = match job.host.launch(&user.join(SELECTION)) {
        Launched::Running(alive) => alive,
        Launched::Denied => {
            return run_user(job, &machine, &user, &job.plan, Peer::Denied, tx, wake);
        }
        Launched::Failed(text) => {
            note(format!(
                "No se pudo abrir el proceso de administrador: {text}"
            ));
            Box::new(|| false)
        }
    };
    let plan = if job.fresh {
        gui::wait_plan(&machine, &*alive, poll).unwrap_or_else(|| job.plan.clone())
    } else {
        job.plan.clone()
    };
    if let Some(before) = &job.ready
        && !gui::wait_ready(&machine, before.as_deref(), &*alive, poll)
    {
        note("El proceso de administrador se cerró antes de estar listo para reintentar.".into());
    }
    let exit = run_user(
        job,
        &machine,
        &user,
        &plan,
        Peer::Running(&*alive),
        tx,
        wake,
    );
    let deadline = Instant::now() + LINGER;
    while alive() && Instant::now() < deadline {
        thread::sleep(poll);
    }
    exit
}

fn run_user(
    job: &Job,
    machine: &Path,
    user: &Path,
    plan: &Plan,
    peer: Peer,
    tx: &Sender<Msg>,
    wake: &dyn Fn(),
) -> Result<UserExit, String> {
    let worker_events = machine.join(WORKER_EVENTS);
    let cfg = UserConfig {
        run_dir: user,
        worker_events: &worker_events,
        plan,
        boot: &job.boot,
        poll: job.host.poll(),
    };
    let mut exec = job.host.executor();
    gui::run(&cfg, &mut *exec, peer, &mut |e: &Event| {
        let _ = tx.send(Msg::Event(e.clone()));
        wake();
    })
    .map_err(|err| err.to_string())
}

pub fn user_events(host: &dyn Host, run: &str) -> Result<Vec<Event>, WorkerError> {
    read_events(&user_run(&host.user_root(), run).join(USER_EVENTS))
}

pub fn worker_events(host: &dyn Host, run: &str) -> Result<Vec<Event>, WorkerError> {
    read_events(&machine_run(&host.machine(), run).join(WORKER_EVENTS))
}

pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(LINE)
        .collect()
}

pub fn notes(host: &dyn Host, run: &str) -> Vec<String> {
    let path = machine_run(&host.machine(), run).join(ERROR);
    match read_optional(&path, ERROR_CAP) {
        Ok(Some(bytes)) => {
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<String> = text
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(clean)
                .collect();
            lines[lines.len().saturating_sub(NOTES)..].to_vec()
        }
        Ok(None) => Vec::new(),
        Err(err) => vec![format!("No se pudo leer {}: {err}", path.display())],
    }
}

pub fn pending_run(host: &dyn Host) -> Result<String, String> {
    let bytes = read_optional(&state_path(&host.machine()), FILE_CAP)
        .map_err(|err| err.to_string())?
        .ok_or("No hay ninguna instalación a medias.")?;
    let state = State::from_bytes(&bytes).map_err(|err| err.to_string())?;
    state
        .pending
        .map(|p| p.run)
        .filter(|run| valid_run(run))
        .ok_or_else(|| "No hay ninguna instalación a medias.".to_owned())
}

pub fn selection(host: &dyn Host, run: &str) -> Result<Selection, String> {
    let path = user_run(&host.user_root(), run).join(SELECTION);
    let bytes = read_capped(&path, SELECTION_CAP).map_err(|err| err.to_string())?;
    Selection::from_bytes(&bytes).map_err(|err| err.to_string())
}

pub fn export(host: &dyn Host, run: &str) -> Result<PathBuf, String> {
    let machine = machine_run(&host.machine(), run);
    let files = [
        (
            USER_EVENTS,
            user_run(&host.user_root(), run).join(USER_EVENTS),
        ),
        (WORKER_EVENTS, machine.join(WORKER_EVENTS)),
        (ERROR, machine.join(ERROR)),
    ];
    let mut text = Vec::new();
    for (name, path) in files {
        text.extend(format!("== {name} ==\n").into_bytes());
        match read_optional(&path, FILE_CAP) {
            Ok(Some(bytes)) => text.extend(bytes),
            Ok(None) => text.extend(b"(no existe)\n"),
            Err(err) => text.extend(format!("(no se pudo leer: {err})\n").into_bytes()),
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
