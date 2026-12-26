#![allow(dead_code)]

#[allow(dead_code)]
#[path = "../../../worker/tests/common/mod.rs"]
mod worker_fake;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model};
use winosrust_app::live::{Host, Launched, Pixels};
use winosrust_app::sys::fake;
use winosrust_app::ui::{self, Options};
use winosrust_app::{AppWindow, DriverScan, StepState, Wizard};
use winosrust_core::catalog::{App, Catalog};
use winosrust_core::drivers::Search;
use winosrust_core::hw::{Detected, Device, PnpDevice, vendors_of};
use winosrust_core::plan::{Plan, Process, Step};
use winosrust_core::rules::Env;
use winosrust_core::run::StepStatus;
use winosrust_core::state::{Recorded, UndoEntry};
use winosrust_core::undo::UndoResult;
use winosrust_worker::exec::{Attempt, Executor, Outcome};
use winosrust_worker::files::{ERROR, PLAN, machine_run};
use winosrust_worker::undo::{Revert, undo_machine};
use winosrust_worker::worker::{self, Config};

use crate::common::{Harness, ms, quiet};
pub use worker_fake::Fake;

struct Finished(Arc<AtomicBool>);

impl Drop for Finished {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

pub const SAFETY: Duration = Duration::from_secs(120);

#[derive(Default)]
pub struct Gate {
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

impl Gate {
    pub fn new() -> Arc<Gate> {
        Arc::new(Gate::default())
    }

    pub fn wait_entered(&self) {
        let state = self.state.lock().expect("gate");
        let timeout = self
            .changed
            .wait_timeout_while(state, SAFETY, |(entered, _)| !*entered)
            .expect("gate")
            .1;
        assert!(!timeout.timed_out(), "nothing reached the gate");
    }

    pub fn open(&self) {
        self.state.lock().expect("gate").1 = true;
        self.changed.notify_all();
    }

    fn pass(&self) {
        let mut state = self.state.lock().expect("gate");
        state.0 = true;
        self.changed.notify_all();
        let timeout = self
            .changed
            .wait_timeout_while(state, SAFETY, |(_, open)| !*open)
            .expect("gate")
            .1;
        assert!(!timeout.timed_out(), "the gate never opened");
    }
}

pub struct Clock {
    epoch: Instant,
    state: Mutex<(Duration, Duration, u64, bool)>,
    read: Condvar,
}

impl Clock {
    fn new() -> Arc<Clock> {
        Arc::new(Clock {
            epoch: Instant::now(),
            state: Mutex::new((Duration::ZERO, Duration::ZERO, 0, false)),
            read: Condvar::new(),
        })
    }

    fn now(&self) -> Instant {
        let mut guard = self.state.lock().expect("clock");
        let state = &mut *guard;
        state.0 += state.1;
        state.2 += 1;
        self.read.notify_all();
        self.epoch + state.0
    }

    pub fn drift(&self, per_read: Duration) {
        self.state.lock().expect("clock").1 = per_read;
    }

    pub fn pass(&self, by: Duration) {
        let mut state = self.state.lock().expect("clock");
        state.0 += by;
        let seen = state.2;
        let state = self
            .read
            .wait_timeout_while(state, SAFETY, |s| s.2 <= seen && !s.3)
            .expect("clock")
            .0;
        assert!(state.2 > seen, "the watchdog never read the clock");
    }

    fn settle(&self, idle: bool) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).3 = idle;
        self.read.notify_all();
    }
}

struct Paced {
    fake: Fake,
    clock: Arc<Clock>,
    slow: Vec<(&'static str, Duration)>,
    held: Option<(&'static str, Arc<Gate>)>,
}

impl Executor for Paced {
    fn run(&mut self, run: &str, step: &Step, attempt: &Attempt) -> Outcome {
        if let Some((_, by)) = self.slow.iter().find(|(id, _)| *id == step.id) {
            self.clock.pass(*by);
        }
        if let Some((_, gate)) = self.held.as_ref().filter(|(id, _)| *id == step.id) {
            gate.pass();
        }
        self.fake.run(run, step, attempt)
    }
}

struct Gated {
    fake: Fake,
    gate: Arc<Gate>,
}

impl Executor for Gated {
    fn run(&mut self, run: &str, step: &Step, attempt: &Attempt) -> Outcome {
        if step.id != "tweaks-user" {
            self.gate.pass();
        }
        self.fake.run(run, step, attempt)
    }
}

pub struct TestHost {
    pub root: PathBuf,
    pub boot: Mutex<String>,
    pub denied: AtomicBool,
    pub untrusted: AtomicBool,
    pub elevated: bool,
    pub hang: AtomicBool,
    pub quiet: Duration,
    pub workers: Mutex<VecDeque<Fake>>,
    pub user: Mutex<Option<Fake>>,
    pub gate: Option<Arc<Gate>>,
    pub error_line: Mutex<Option<String>>,
    pub launches: AtomicUsize,
    pub decided: Mutex<usize>,
    pub decision: Condvar,
    pub clock: Arc<Clock>,
    pub slow: Vec<(&'static str, Duration)>,
    pub held: Mutex<Option<(&'static str, Arc<Gate>)>>,
    pub sessions: Mutex<(usize, usize)>,
    pub settled: Condvar,
    pub opened: Mutex<Vec<PathBuf>>,
    pub reboots: AtomicUsize,
    pub devices: Mutex<Vec<Device>>,
    pub pnp: Mutex<Vec<PnpDevice>>,
    pub search: Mutex<Search>,
    pub searches: AtomicUsize,
    pub search_gate: Option<Arc<Gate>>,
    pub search_panics: AtomicBool,
    pub hardware_error: Mutex<Option<String>>,
    pub relaunches: AtomicUsize,
    pub no_task: AtomicBool,
    pub task_dead: AtomicBool,
    pub logon: Mutex<Vec<bool>>,
    pub no_installed_copy: AtomicBool,
    pub reverted: Arc<Mutex<Vec<(Process, UndoEntry)>>>,
    pub undo_launches: AtomicUsize,
    pub undo_fails: AtomicBool,
    pub undo_gate: Option<Arc<Gate>>,
    pub undo_panics: AtomicBool,
    pub undo_note: Mutex<Option<String>>,
    pub served: Mutex<BTreeMap<String, Vec<u8>>>,
    pub fetched: Mutex<Vec<String>>,
    pub installed: Mutex<Vec<String>>,
    pub icon_lookups: AtomicUsize,
    pub icon_gate: Option<Arc<Gate>>,
    pub catalog: Catalog,
}

pub const SID: &str = "S-1-5-21-1000";

pub struct Reverter {
    pass: Process,
    fail: bool,
    seen: Arc<Mutex<Vec<(Process, UndoEntry)>>>,
    gate: Option<Arc<Gate>>,
    panics: bool,
    note: Option<String>,
}

impl Revert for Reverter {
    fn revert(&mut self, entries: &[Recorded]) -> Vec<UndoResult> {
        if let Some(gate) = &self.gate {
            gate.pass();
        }
        assert!(!self.panics, "undo crashed");
        entries
            .iter()
            .map(|recorded| {
                self.seen
                    .lock()
                    .expect("reverted")
                    .push((self.pass, recorded.entry.clone()));
                UndoResult {
                    entry: recorded.clone(),
                    ok: !self.fail,
                    tail: if self.fail {
                        vec!["no se pudo".into()]
                    } else {
                        self.note.clone().into_iter().collect()
                    },
                }
            })
            .collect()
    }
}

impl TestHost {
    pub fn new(name: &str, workers: Vec<Fake>) -> TestHost {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("live")
            .join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Documents")).expect("documents");
        TestHost {
            root,
            boot: Mutex::new("b1".into()),
            denied: AtomicBool::new(false),
            untrusted: AtomicBool::new(false),
            elevated: false,
            hang: AtomicBool::new(false),
            quiet: Duration::from_secs(20),
            workers: Mutex::new(workers.into()),
            user: Mutex::new(None),
            gate: None,
            error_line: Mutex::new(None),
            launches: AtomicUsize::new(0),
            decided: Mutex::new(0),
            decision: Condvar::new(),
            clock: Clock::new(),
            slow: Vec::new(),
            held: Mutex::new(None),
            sessions: Mutex::new((0, 0)),
            settled: Condvar::new(),
            opened: Mutex::new(Vec::new()),
            reboots: AtomicUsize::new(0),
            devices: Mutex::new(fake::devices()),
            pnp: Mutex::new(Vec::new()),
            search: Mutex::new(Search::Found(fake::updates())),
            searches: AtomicUsize::new(0),
            search_gate: None,
            search_panics: AtomicBool::new(false),
            hardware_error: Mutex::new(None),
            relaunches: AtomicUsize::new(0),
            no_task: AtomicBool::new(false),
            task_dead: AtomicBool::new(false),
            logon: Mutex::new(Vec::new()),
            no_installed_copy: AtomicBool::new(false),
            reverted: Arc::new(Mutex::new(Vec::new())),
            undo_launches: AtomicUsize::new(0),
            undo_fails: AtomicBool::new(false),
            undo_gate: None,
            undo_panics: AtomicBool::new(false),
            undo_note: Mutex::new(None),
            served: Mutex::new(BTreeMap::new()),
            fetched: Mutex::new(Vec::new()),
            installed: Mutex::new(Vec::new()),
            icon_lookups: AtomicUsize::new(0),
            icon_gate: None,
            catalog: Catalog::embedded(),
        }
    }

    pub fn runs(&self) -> Vec<String> {
        let Ok(dir) = fs::read_dir(self.user_root().join("runs")) else {
            return Vec::new();
        };
        dir.map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect()
    }

    pub fn wait_decided(&self, launches: usize) {
        let decided = self.decided.lock().expect("decided");
        let (decided, timeout) = self
            .decision
            .wait_timeout_while(decided, SAFETY, |n| *n < launches)
            .expect("decided");
        assert!(!timeout.timed_out(), "only {} launches decided", *decided);
    }

    pub fn wait_sessions(&self) {
        let sessions = self.sessions.lock().expect("sessions");
        let (started, ended) = *self
            .settled
            .wait_timeout_while(sessions, SAFETY, |(started, ended)| ended < started)
            .expect("sessions")
            .0;
        assert!(ended >= started, "{ended} of {started} sessions ended");
    }

    fn decide(&self) {
        *self.decided.lock().expect("decided") += 1;
        self.decision.notify_all();
    }

    pub fn launched(&self) -> usize {
        self.launches.load(Ordering::SeqCst)
    }

    pub fn relaunched(&self) -> usize {
        self.relaunches.load(Ordering::SeqCst)
    }

    pub fn logon(&self) -> Vec<bool> {
        self.logon.lock().expect("logon").clone()
    }

    fn note_error(&self, selection: &Path) {
        let Some(line) = self.error_line.lock().expect("error line").take() else {
            return;
        };
        let run = selection
            .parent()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .expect("run folder");
        let dir = machine_run(&self.machine(), run);
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(ERROR))
            .expect("error.txt");
        writeln!(file, "{line}").expect("write error.txt");
    }
}

impl Host for TestHost {
    fn machine(&self) -> PathBuf {
        self.root.join("ProgramData").join("WinOSRust")
    }

    fn trusted(&self, machine: &Path) -> bool {
        !self.untrusted.load(Ordering::SeqCst) && machine.is_dir()
    }

    fn elevated(&self) -> bool {
        self.elevated
    }

    fn user_root(&self) -> PathBuf {
        self.root.join("LocalAppData").join("WinOSRust")
    }

    fn boot(&self) -> Result<String, String> {
        Ok(self.boot.lock().expect("boot").clone())
    }

    fn poll(&self) -> Duration {
        Duration::from_millis(5)
    }

    fn quiet(&self) -> Duration {
        self.quiet
    }

    fn now(&self) -> Instant {
        self.clock.now()
    }

    fn session_started(&self) {
        self.sessions.lock().expect("sessions").0 += 1;
        self.clock.settle(false);
    }

    fn session_ended(&self) {
        let idle = {
            let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
            sessions.1 += 1;
            sessions.1 >= sessions.0
        };
        self.settled.notify_all();
        if idle {
            self.clock.settle(true);
        }
    }

    fn launch(&self, selection: &Path) -> Launched {
        self.launches.fetch_add(1, Ordering::SeqCst);
        self.note_error(selection);
        let (denied, hang) = (
            self.denied.load(Ordering::SeqCst),
            self.hang.load(Ordering::SeqCst),
        );
        self.decide();
        if denied {
            return Launched::Denied;
        }
        if hang {
            return Launched::Running(Box::new(|| true));
        }
        let mut worker = Paced {
            fake: self
                .workers
                .lock()
                .expect("workers")
                .pop_front()
                .unwrap_or_default(),
            clock: self.clock.clone(),
            slow: self.slow.clone(),
            held: self.held.lock().expect("held").take(),
        };
        let done = Arc::new(AtomicBool::new(false));
        let finished = Finished(done.clone());
        let (machine, user_root, selection) =
            (self.machine(), self.user_root(), selection.to_path_buf());
        let boot = self.boot().expect("boot");
        thread::spawn(move || {
            let _finished = finished;
            let catalog = Catalog::embedded();
            let env = Env {
                vendors: fake::vendors(),
                appx: BTreeSet::new(),
            };
            let cfg = Config {
                resume: false,
                sid: SID,
                machine: &machine,
                user_root: &user_root,
                selection: &selection,
                catalog: &catalog,
                env: &env,
                boot: &boot,
                poll: Duration::from_millis(5),
                idle: SAFETY,
            };
            let _ = worker::run(&cfg, &mut worker);
        });
        Launched::Running(Box::new(move || !done.load(Ordering::SeqCst)))
    }

    fn executor(&self) -> Box<dyn Executor + Send> {
        let fake = self.user.lock().expect("user").take().unwrap_or_default();
        match &self.gate {
            Some(gate) => Box::new(Gated {
                fake,
                gate: gate.clone(),
            }),
            None => Box::new(fake),
        }
    }

    fn open_folder(&self, dir: &Path) -> Result<(), String> {
        self.opened.lock().expect("opened").push(dir.to_path_buf());
        Ok(())
    }

    fn export_dir(&self) -> Result<PathBuf, String> {
        Ok(self.root.join("Documents"))
    }

    fn reboot(&self) -> Result<(), String> {
        self.reboots.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn hardware(&self, _: &Catalog) -> Detected {
        let devices = self.devices.lock().expect("devices").clone();
        let pnp = self.pnp.lock().expect("pnp").clone();
        let env = Env {
            vendors: vendors_of(&devices, &pnp),
            appx: BTreeSet::new(),
        };
        Detected {
            devices,
            pnp,
            env,
            error: self.hardware_error.lock().expect("error").clone(),
        }
    }

    fn search_drivers(&self) -> Search {
        if let Some(gate) = &self.search_gate {
            gate.pass();
        }
        self.searches.fetch_add(1, Ordering::SeqCst);
        assert!(!self.search_panics.load(Ordering::SeqCst), "search crashed");
        self.search.lock().expect("search").clone()
    }

    fn relaunch(&self, selection: &Path) -> Launched {
        self.relaunches.fetch_add(1, Ordering::SeqCst);
        if self.no_task.load(Ordering::SeqCst) {
            return Launched::Failed("the task does not exist".into());
        }
        if self.task_dead.load(Ordering::SeqCst) {
            return Launched::Running(Box::new(|| false));
        }
        self.launch(selection)
    }

    fn resume_at_logon(&self, on: bool) -> Result<(), String> {
        if on && self.no_installed_copy.load(Ordering::SeqCst) {
            return Err("WinOSRust is not in Program Files".into());
        }
        self.logon.lock().expect("logon").push(on);
        Ok(())
    }

    fn undoer(&self) -> Box<dyn Revert + Send> {
        Box::new(Reverter {
            pass: Process::User,
            fail: false,
            seen: self.reverted.clone(),
            gate: self.undo_gate.clone(),
            panics: self.undo_panics.load(Ordering::SeqCst),
            note: self.undo_note.lock().expect("note").clone(),
        })
    }

    fn user_sid(&self) -> Result<String, String> {
        Ok(SID.to_owned())
    }

    fn catalog(&self) -> Catalog {
        self.catalog.clone()
    }

    fn installed_icons(&self, apps: &[App]) -> Vec<(String, Pixels)> {
        self.icon_lookups.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.icon_gate {
            gate.pass();
        }
        let installed = self.installed.lock().expect("installed");
        apps.iter()
            .filter(|a| installed.contains(&a.id))
            .map(|a| {
                (
                    a.id.clone(),
                    Pixels {
                        width: 2,
                        height: 2,
                        rgba: [200, 30, 30, 255].repeat(4),
                    },
                )
            })
            .collect()
    }

    fn fetch_icon(&self, url: &str, out: &Path) -> bool {
        self.fetched.lock().expect("fetched").push(url.to_owned());
        match self.served.lock().expect("served").get(url) {
            Some(bytes) => fs::write(out, bytes).is_ok(),
            None => false,
        }
    }

    fn launch_undo(&self) -> Launched {
        self.undo_launches.fetch_add(1, Ordering::SeqCst);
        if self.denied.load(Ordering::SeqCst) {
            return Launched::Denied;
        }
        let done = Arc::new(AtomicBool::new(false));
        let finished = Finished(done.clone());
        let (machine, user_root) = (self.machine(), self.user_root());
        let mut worker = Reverter {
            pass: Process::Worker,
            fail: self.undo_fails.load(Ordering::SeqCst),
            seen: self.reverted.clone(),
            gate: None,
            panics: false,
            note: None,
        };
        thread::spawn(move || {
            let _finished = finished;
            let _ = undo_machine(&machine, &user_root, &mut worker, Some(SID));
        });
        Launched::Running(Box::new(move || !done.load(Ordering::SeqCst)))
    }
}

pub fn open(h: &Harness, host: &Arc<TestHost>, options: Options) -> AppWindow {
    let app = h.open_with(options, host.clone());
    h.advance(ms(50));
    h.advance(ui::SPLASH);
    h.advance(ms(400));
    if host.search_gate.is_none() {
        searched(h, &app.global::<Wizard>());
    }
    app
}

pub fn searched(h: &Harness, wizard: &Wizard) {
    wait_for("the driver search", || {
        h.advance(ui::DRIVER_POLL);
        wizard.get_driver_scan() != DriverScan::Searching
    });
}

pub fn install(h: &Harness, host: &Arc<TestHost>) -> AppWindow {
    let app = open(h, host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_screen(), 1);
    wizard.invoke_go_to(ui::PREVIEW);
    assert_eq!(wizard.get_errors().row_count(), 0);
    wizard.invoke_install();
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
    app
}

pub fn finish(h: &Harness, host: &TestHost, wizard: &Wizard) {
    host.wait_sessions();
    for _ in 0..20 {
        if wizard.get_screen() != ui::PROGRESS {
            break;
        }
        h.advance(ui::TICK);
    }
    assert_eq!(
        wizard.get_screen(),
        ui::SUMMARY,
        "the run never reached the summary"
    );
}

pub fn state(wizard: &Wizard, id: &str) -> StepState {
    wizard
        .get_steps()
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no step {id}"))
        .state
}

pub fn counted(wizard: &Wizard) -> i32 {
    wizard.get_ok_count()
        + wizard.get_fail_count()
        + wizard.get_skip_count()
        + wizard.get_reboot_count()
}

pub fn notes(wizard: &Wizard) -> Vec<String> {
    wizard
        .get_worker_notes()
        .iter()
        .map(|n| n.to_string())
        .collect()
}

pub fn rebooted(h: &Harness, name: &str) -> (Arc<TestHost>, String, Plan) {
    let reboot = Fake::new().on("drivers", Outcome::new(StepStatus::RebootNeeded));
    let host = Arc::new(TestHost::new(name, vec![reboot]));
    let first = install(h, &host);
    let wizard = first.global::<Wizard>();
    finish(h, &host, &wizard);
    assert!(wizard.get_reboot_pending());
    assert_eq!(host.logon(), [true]);
    assert_eq!(host.relaunched(), 0);
    wizard.invoke_reboot_now();
    assert_eq!(host.reboots.load(Ordering::SeqCst), 1);
    drop(first);
    let run = host.runs()[0].clone();
    let plan = worker::load_plan(&machine_run(&host.machine(), &run)).expect("plan");
    *host.boot.lock().expect("boot") = "b2".into();
    (host, run, plan)
}

pub fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < SAFETY, "{what}");
        thread::sleep(ms(10));
    }
}

pub fn tamper(host: &TestHost, run: &str, plan: &Plan) {
    let held = plan
        .steps
        .iter()
        .find(|s| s.process == winosrust_core::plan::Process::User && (7..=8).contains(&s.phase))
        .expect("a held user step");
    let file = machine_run(&host.machine(), run).join(PLAN);
    let text = fs::read_to_string(&file).expect("plan.json");
    let quoted = format!("\"{}\"", held.id);
    assert!(text.contains(&quoted));
    fs::write(&file, text.replace(&quoted, "\"post:forged\"")).expect("tamper");
}

pub fn drawn(h: &Harness, wizard: &Wizard) -> bool {
    let note = wizard.get_note();
    let (_, with) = h.render();
    wizard.set_note(Default::default());
    let (_, without) = h.render();
    wizard.set_note(note);
    h.render();
    with != without
}

pub fn user_events(host: &TestHost, run: &str) -> String {
    fs::read_to_string(
        winosrust_worker::files::user_run(&host.user_root(), run)
            .join(winosrust_worker::files::USER_EVENTS),
    )
    .unwrap_or_default()
}
