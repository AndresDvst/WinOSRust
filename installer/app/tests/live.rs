mod common;

#[allow(dead_code)]
#[path = "../../worker/tests/common/mod.rs"]
mod worker_fake;

use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use slint::{ComponentHandle, Model};
use winosrust_app::live::{Host, Launched};
use winosrust_app::sys::fake;
use winosrust_app::ui::{self, Options};
use winosrust_app::{AppWindow, StepState, Wizard};
use winosrust_core::catalog::Catalog;
use winosrust_core::rules::{Env, Selection};
use winosrust_core::run::StepStatus;
use winosrust_core::state::State;
use winosrust_worker::exec::{Executor, Outcome};
use winosrust_worker::files::{SELECTION, USER_EVENTS, machine_run, state_path, user_run};
use winosrust_worker::worker::{self, Config};

use common::*;
use worker_fake::Fake;

struct Finished(Arc<AtomicBool>);

impl Drop for Finished {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

struct TestHost {
    root: PathBuf,
    boot: Mutex<String>,
    denied: bool,
    workers: Mutex<VecDeque<Fake>>,
    launches: AtomicUsize,
    opened: Mutex<Vec<PathBuf>>,
    reboots: AtomicUsize,
}

impl TestHost {
    fn new(name: &str, denied: bool, workers: Vec<Fake>) -> Arc<TestHost> {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("live")
            .join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Documents")).expect("documents");
        Arc::new(TestHost {
            root,
            boot: Mutex::new("b1".into()),
            denied,
            workers: Mutex::new(workers.into()),
            launches: AtomicUsize::new(0),
            opened: Mutex::new(Vec::new()),
            reboots: AtomicUsize::new(0),
        })
    }

    fn runs(&self) -> Vec<String> {
        let Ok(dir) = fs::read_dir(self.user_root().join("runs")) else {
            return Vec::new();
        };
        dir.map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect()
    }
}

impl Host for TestHost {
    fn machine(&self) -> PathBuf {
        self.root.join("ProgramData").join("WinOSRust")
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

    fn launch(&self, selection: &Path) -> Launched {
        self.launches.fetch_add(1, Ordering::SeqCst);
        if self.denied {
            return Launched::Denied;
        }
        let mut fake = self
            .workers
            .lock()
            .expect("workers")
            .pop_front()
            .unwrap_or_default();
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
                machine: &machine,
                user_root: &user_root,
                selection: &selection,
                catalog: &catalog,
                env: &env,
                boot: &boot,
                poll: Duration::from_millis(5),
                idle: Duration::from_secs(20),
            };
            let _ = worker::run(&cfg, &mut fake);
        });
        Launched::Running(Box::new(move || !done.load(Ordering::SeqCst)))
    }

    fn executor(&self) -> Box<dyn Executor + Send> {
        Box::new(Fake::new())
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
}

fn open(h: &Harness, host: &Arc<TestHost>, options: Options) -> AppWindow {
    let app = h.open_with(options, host.clone());
    h.advance(ms(50));
    h.advance(ui::SPLASH);
    h.advance(ms(400));
    app
}

fn install(h: &Harness, host: &Arc<TestHost>) -> AppWindow {
    let app = open(h, host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_screen(), 1);
    wizard.invoke_go_to(ui::PREVIEW);
    assert_eq!(wizard.get_errors().row_count(), 0);
    wizard.invoke_install();
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
    app
}

fn finish(h: &Harness, wizard: &Wizard) {
    for _ in 0..4000 {
        if wizard.get_screen() != ui::PROGRESS {
            break;
        }
        h.advance(ui::TICK);
        thread::sleep(ms(5));
    }
    assert_eq!(
        wizard.get_screen(),
        ui::SUMMARY,
        "the run never reached the summary"
    );
}

fn state(wizard: &Wizard, id: &str) -> StepState {
    wizard
        .get_steps()
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no step {id}"))
        .state
}

fn counted(wizard: &Wizard) -> i32 {
    wizard.get_ok_count()
        + wizard.get_fail_count()
        + wizard.get_skip_count()
        + wizard.get_reboot_count()
}

#[test]
fn install_runs_the_real_worker_and_user_loops_into_the_summary() {
    let h = harness();
    let host = TestHost::new("install", false, vec![]);
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &wizard);
    let total = wizard.get_steps().row_count() as i32;
    assert_eq!(wizard.get_done(), total);
    assert_eq!(wizard.get_fail_count(), 0);
    assert!(!wizard.get_reboot_pending());
    assert_eq!(counted(&wizard), total);
    assert_eq!(host.launches.load(Ordering::SeqCst), 1);
    let runs = host.runs();
    assert_eq!(runs.len(), 1, "{runs:?}");
    let run = &runs[0];
    let machine = machine_run(&host.machine(), run);
    let plan = worker::load_plan(&machine).expect("worker plan");
    assert_eq!(plan.steps.len() as i32, total);
    let selection = fs::read(user_run(&host.user_root(), run).join(SELECTION)).expect("selection");
    let selection = Selection::from_bytes(&selection).expect("parse");
    let state =
        State::from_bytes(&fs::read(state_path(&host.machine())).expect("state")).expect("state");
    assert_eq!(state.selection, selection);
    assert!(!state.installed.is_empty());
    assert!(wizard.get_log_folder().contains(run.as_str()));
    assert_eq!(wizard.get_worker_notes().row_count(), 0);

    wizard.invoke_open_log();
    assert_eq!(
        *host.opened.lock().expect("opened"),
        std::slice::from_ref(&machine)
    );
    wizard.invoke_export_log();
    let exported: Vec<PathBuf> = fs::read_dir(host.root.join("Documents"))
        .expect("documents")
        .map(|e| e.expect("entry").path())
        .collect();
    assert_eq!(exported.len(), 1, "{exported:?}");
    let text = fs::read_to_string(&exported[0]).expect("export");
    assert!(text.contains("events-worker.jsonl") && text.contains("events-user.jsonl"));
    assert!(text.contains("\"step\":\"summary\""), "{text}");
    assert!(
        wizard.get_note().contains("Documents"),
        "{}",
        wizard.get_note()
    );

    wizard.invoke_undo();
    assert_eq!(wizard.get_note(), "Llega en una versión posterior.");
    wizard.invoke_export_profile();
    assert_eq!(wizard.get_note(), "Llega en una versión posterior.");
}

#[test]
fn a_rejected_uac_prompt_fails_the_worker_steps_only_in_the_window() {
    let h = harness();
    let host = TestHost::new("denied", true, vec![]);
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &wizard);
    assert!(wizard.get_fail_count() > 0);
    let denied: Vec<String> = wizard
        .get_steps()
        .iter()
        .filter(|s| s.state == StepState::Failed)
        .map(|s| s.detail.to_string())
        .collect();
    assert!(
        denied.iter().all(|d| d == "Sin permiso de administrador"),
        "{denied:?}"
    );
    assert_eq!(state(&wizard, "install:git"), StepState::Failed);
    assert!(!host.machine().exists());
    let run = &host.runs()[0];
    let user = fs::read_to_string(user_run(&host.user_root(), run).join(USER_EVENTS))
        .expect("user events");
    assert!(!user.contains("Sin permiso"), "{user}");
    assert!(!user.contains("\"install:git\""), "{user}");
}

#[test]
fn retry_relaunches_the_worker_and_waits_for_it() {
    let h = harness();
    let broken = Fake::new().on("install:git", Outcome::failed("sin red"));
    let host = TestHost::new("retry", false, vec![broken]);
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &wizard);
    assert_eq!(state(&wizard, "install:git"), StepState::Failed);
    assert!(wizard.get_fail_count() >= 1);
    wizard.invoke_retry("git".into());
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
    finish(&h, &wizard);
    assert_eq!(host.launches.load(Ordering::SeqCst), 2);
    assert_eq!(state(&wizard, "install:git"), StepState::Ok);
    assert_eq!(wizard.get_fail_count(), 0);
    assert_eq!(wizard.get_done(), wizard.get_steps().row_count() as i32);
    let run = &host.runs()[0];
    let selection = fs::read(user_run(&host.user_root(), run).join(SELECTION)).expect("selection");
    assert_eq!(
        Selection::from_bytes(&selection).expect("parse").retry,
        ["git"]
    );
}

#[test]
fn resume_reads_the_plan_the_worker_kept() {
    let h = harness();
    let reboot = Fake::new().on("drivers", Outcome::new(StepStatus::RebootNeeded));
    let host = TestHost::new("resume", false, vec![reboot]);
    let first = install(&h, &host);
    let wizard = first.global::<Wizard>();
    finish(&h, &wizard);
    assert!(wizard.get_reboot_pending());
    wizard.invoke_reboot_now();
    assert_eq!(host.reboots.load(Ordering::SeqCst), 1);
    let run = host.runs()[0].clone();
    let plan = worker::load_plan(&machine_run(&host.machine(), &run)).expect("plan");
    drop(first);
    let error = machine_run(&host.machine(), &run).join("error.txt");
    fs::write(&error, "bad\u{1b}[2Jline\n\n").expect("error.txt");

    *host.boot.lock().expect("boot") = "b2".into();
    let app = open(
        &h,
        &host,
        Options {
            resume: true,
            ..quiet()
        },
    );
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_screen(), ui::RESUME);
    assert!(!wizard.get_resume_failed());
    let ids: Vec<String> = wizard
        .get_steps()
        .iter()
        .map(|s| s.id.to_string())
        .collect();
    let planned: Vec<String> = plan.steps.iter().map(|s| s.id.clone()).collect();
    assert_eq!(ids, planned);
    let total = ids.len() as i32;
    assert!(wizard.get_done() > 0 && wizard.get_done() < total);
    wizard.invoke_resume_now();
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
    finish(&h, &wizard);
    assert!(!wizard.get_reboot_pending());
    assert_eq!(wizard.get_done(), total);
    assert_eq!(wizard.get_fail_count(), 0);
    assert_eq!(host.launches.load(Ordering::SeqCst), 2);
    assert_eq!(host.runs(), [run]);
    let notes: Vec<String> = wizard
        .get_worker_notes()
        .iter()
        .map(|n| n.to_string())
        .collect();
    assert_eq!(notes, ["bad [2Jline"]);
}

#[test]
fn resume_without_a_pending_run_says_so() {
    let h = harness();
    let host = TestHost::new("resume-none", false, vec![]);
    let app = open(
        &h,
        &host,
        Options {
            resume: true,
            ..quiet()
        },
    );
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_screen(), ui::RESUME);
    assert!(wizard.get_resume_failed());
    assert_eq!(host.launches.load(Ordering::SeqCst), 0);
}
