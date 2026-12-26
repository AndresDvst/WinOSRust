use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use winosrust_core::catalog::{Catalog, Hive, RegType};
use winosrust_core::plan::{Plan, Process};
use winosrust_core::rules::{Env, Resolution, Selection, resolve};
use winosrust_core::run::{Event, StepStatus, append_line};
use winosrust_core::state::{State, UndoEntry, UndoRecord};
use winosrust_worker::WorkerError;
use winosrust_worker::exec::{Fake, Outcome};
use winosrust_worker::files::{
    PLAN, USER_EVENTS, WORKER_EVENTS, machine_run, read_events, record_path, state_path, user_run,
};
use winosrust_worker::gui::{self, Peer, UserConfig, UserExit};
use winosrust_worker::lock::Lock;
use winosrust_worker::worker::{self, Config, Exit, Report};

const POLL: Duration = Duration::from_millis(5);
const IDLE: Duration = Duration::from_secs(20);

struct Dirs {
    machine: PathBuf,
    user: PathBuf,
}

fn dirs(name: &str) -> Dirs {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("worker")
        .join(name);
    let _ = fs::remove_dir_all(&root);
    let d = Dirs {
        machine: root.join("ProgramData").join("WinOSRust"),
        user: root.join("LocalAppData").join("WinOSRust"),
    };
    fs::create_dir_all(&d.user).expect("user dir");
    d
}

fn selection(ids: &[&str]) -> Selection {
    let cat = Catalog::embedded();
    let mut s = Selection {
        picked: ids.iter().map(|id| id.to_string()).collect(),
        ..Selection::default()
    };
    if let Ok(Resolution::Questions(q)) = resolve(&cat, &s, &Env::default()) {
        s.answers = q
            .iter()
            .map(|q| (q.role.clone(), q.default.clone()))
            .collect();
    }
    s
}

fn plan_of(s: &Selection) -> Plan {
    match resolve(&Catalog::embedded(), s, &Env::default()) {
        Ok(Resolution::Plan(p)) => p,
        other => panic!("{other:?}"),
    }
}

fn ids(plan: &Plan, process: Process) -> Vec<String> {
    plan.steps
        .iter()
        .filter(|s| s.process == process)
        .map(|s| s.id.clone())
        .collect()
}

fn worker_side(
    d: &Dirs,
    selection: &Path,
    boot: &str,
    fake: Fake,
) -> (Result<Report, WorkerError>, Fake) {
    let cat = Catalog::embedded();
    let env = Env::default();
    let cfg = Config {
        machine: &d.machine,
        selection,
        catalog: &cat,
        env: &env,
        boot,
        poll: POLL,
        idle: IDLE,
    };
    let mut fake = fake;
    let report = worker::run(&cfg, &mut fake);
    (report, fake)
}

fn user_side(
    d: &Dirs,
    run: &str,
    boot: &str,
    fake: Fake,
    peer: Peer<'_>,
    plan: Option<Plan>,
) -> (UserExit, Fake, Vec<Event>) {
    let machine = machine_run(&d.machine, run);
    let plan = plan.unwrap_or_else(|| {
        let Peer::Running(alive) = peer else {
            panic!("a denied worker leaves no plan");
        };
        gui::wait_plan(&machine, alive, POLL).expect("worker plan")
    });
    let run_dir = user_run(&d.user, run);
    let worker_events = machine.join(WORKER_EVENTS);
    let cfg = UserConfig {
        run_dir: &run_dir,
        worker_events: &worker_events,
        plan: &plan,
        boot,
        poll: POLL,
    };
    let mut fake = fake;
    let mut seen = Vec::new();
    let exit =
        gui::run(&cfg, &mut fake, peer, &mut |e: &Event| seen.push(e.clone())).expect("user loop");
    (exit, fake, seen)
}

fn both(
    d: &Dirs,
    run: &str,
    selection: &Path,
    boot: &str,
    worker: Fake,
    user: Fake,
) -> (Report, Fake, UserExit, Fake) {
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        let w = scope.spawn(|| {
            let out = worker_side(d, selection, boot, worker);
            done.store(true, Ordering::SeqCst);
            out
        });
        let alive = || !done.load(Ordering::SeqCst);
        let (exit, user, _) = user_side(d, run, boot, user, Peer::Running(&alive), None);
        let (report, worker) = w.join().expect("worker thread");
        (report.expect("worker"), worker, exit, user)
    })
}

fn statuses(path: &Path) -> Vec<(String, StepStatus)> {
    read_events(path)
        .expect("events")
        .into_iter()
        .map(|e| (e.step, e.status))
        .collect()
}

fn state(d: &Dirs) -> State {
    State::from_bytes(&fs::read(state_path(&d.machine)).expect("state.json")).expect("state")
}

fn record(d: &Dirs) -> UndoRecord {
    UndoRecord::from_bytes(&fs::read(record_path(&d.machine)).expect("record.json"))
        .expect("record")
}

const APPS: [&str; 3] = ["argus", "kopuz", "zed"];

#[test]
fn the_gui_and_the_worker_finish_together_through_the_files() {
    let d = dirs("together");
    let s = selection(&APPS);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let (report, worker, exit, user) = both(&d, "r1", &path, "b1", Fake::new(), Fake::new());
    assert_eq!(report.exit, Exit::Done);
    assert_eq!(report.rejected, 0);
    assert_eq!(exit, UserExit::Done);
    let plan = plan_of(&s);
    assert_eq!(worker.calls(), ids(&plan, Process::Worker).as_slice());
    assert_eq!(user.calls(), ids(&plan, Process::User).as_slice());
    let machine = machine_run(&d.machine, "r1");
    let saved: Plan =
        serde_json::from_slice(&fs::read(machine.join(PLAN)).expect("plan")).expect("plan json");
    assert_eq!(saved, plan);
    let worker_lines = statuses(&machine.join(WORKER_EVENTS));
    let user_lines = statuses(&user_run(&d.user, "r1").join(USER_EVENTS));
    for (lines, process) in [
        (&worker_lines, Process::Worker),
        (&user_lines, Process::User),
    ] {
        let own = ids(&plan, process);
        assert!(
            lines.iter().all(|(step, _)| own.contains(step)),
            "{lines:?}"
        );
        for id in &own {
            assert_eq!(
                lines
                    .iter()
                    .filter(|(s, _)| s == id)
                    .map(|(_, st)| *st)
                    .collect::<Vec<_>>(),
                [StepStatus::Started, StepStatus::Ok],
                "{id}"
            );
        }
    }
    let state = state(&d);
    for id in APPS {
        assert!(
            state.installed.contains_key(id),
            "{id}: {:?}",
            state.installed
        );
    }
    assert_eq!(state.selection, s);
    assert_eq!(
        state.owners.get("ctrl-shift-esc").map(String::as_str),
        Some("argus")
    );
    assert_eq!(state.pending, None);
    assert!(record(&d).entries().is_empty());
    assert!(machine.join("selection.json").exists());
}

#[test]
fn a_reboot_stops_both_sides_and_the_next_boot_resumes() {
    let d = dirs("reboot");
    let s = selection(&["argus", "kopuz", "rtaskmgr-win32"]);
    let plan = plan_of(&s);
    assert!(plan.steps.iter().any(|st| (7..=8).contains(&st.phase)));
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let reboot = Fake::new().on("install:argus", Outcome::new(StepStatus::RebootNeeded));
    let (report, worker, exit, _) = both(&d, "r1", &path, "b1", reboot, Fake::new());
    assert_eq!(report.exit, Exit::NeedReboot);
    assert_eq!(exit, UserExit::NeedReboot);
    let held: Vec<String> = plan
        .steps
        .iter()
        .filter(|st| (7..=9).contains(&st.phase))
        .map(|st| st.id.clone())
        .collect();
    assert!(
        worker.calls().iter().all(|c| !held.contains(c)),
        "{:?}",
        worker.calls()
    );
    let pending = state(&d).pending.expect("pending");
    assert!(pending.reboot);
    assert_eq!(pending.boot, "b1");
    let (report, worker, exit, user) = both(&d, "r1", &path, "b2", Fake::new(), Fake::new());
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    let ran: Vec<String> = worker.calls().iter().chain(user.calls()).cloned().collect();
    for id in &held {
        assert!(
            ran.contains(id),
            "{id} did not run after the reboot: {ran:?}"
        );
    }
    assert!(!ran.contains(&"install:argus".to_string()));
    assert_eq!(state(&d).pending, None);
}

#[test]
fn a_rejected_uac_prompt_fails_the_worker_steps_only_in_memory() {
    let d = dirs("denied");
    let s = selection(&APPS);
    let plan = plan_of(&s);
    gui::write_selection(&d.user, "r1", &s).expect("selection");
    let (exit, user, seen) = user_side(
        &d,
        "r1",
        "b1",
        Fake::new(),
        Peer::Denied,
        Some(plan.clone()),
    );
    assert_eq!(exit, UserExit::Done);
    let workers = ids(&plan, Process::Worker);
    let lines = statuses(&user_run(&d.user, "r1").join(USER_EVENTS));
    assert!(
        lines.iter().all(|(step, _)| !workers.contains(step)),
        "{lines:?}"
    );
    assert!(lines.contains(&("summary".to_string(), StepStatus::Ok)));
    assert!(lines.contains(&("install:kopuz".to_string(), StepStatus::Skipped)));
    assert!(!user.calls().contains(&"install:kopuz".to_string()));
    for id in &workers {
        let failed = seen.iter().find(|e| &e.step == id).expect(id);
        assert_eq!(failed.status, StepStatus::Failed);
        assert_eq!(failed.tail, ["Sin permiso de administrador"]);
    }
    assert!(!d.machine.exists());
}

#[test]
fn a_worker_that_dies_leaves_its_open_steps_failed_in_the_gui() {
    let d = dirs("died");
    let s = selection(&APPS);
    let plan = plan_of(&s);
    gui::write_selection(&d.user, "r1", &s).expect("selection");
    let gone = || false;
    let (exit, _, seen) = user_side(
        &d,
        "r1",
        "b1",
        Fake::new(),
        Peer::Running(&gone),
        Some(plan),
    );
    assert_eq!(exit, UserExit::Done);
    let git = seen.iter().find(|e| e.step == "install:git").expect("git");
    assert_eq!(
        git.tail,
        ["El proceso de administrador se cerró antes de acabar."]
    );
}

#[test]
fn retry_reruns_the_failed_item_in_both_processes() {
    let d = dirs("retry");
    let mut s = selection(&APPS);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let broken = Fake::new().on("install:git", Outcome::failed("sin red"));
    let (report, _, exit, user) = both(&d, "r1", &path, "b1", broken, Fake::new());
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    assert!(!user.calls().contains(&"install:kopuz".to_string()));
    assert!(!state(&d).installed.contains_key("kopuz"));

    s.retry = vec!["kopuz".into()];
    gui::write_selection(&d.user, "r1", &s).expect("retry selection");
    let machine = machine_run(&d.machine, "r1");
    let plan = worker::load_plan(&machine).expect("plan");
    let run_dir = user_run(&d.user, "r1");
    let worker_events = machine.join(WORKER_EVENTS);
    let cfg = UserConfig {
        run_dir: &run_dir,
        worker_events: &worker_events,
        plan: &plan,
        boot: "b1",
        poll: POLL,
    };
    let before = gui::ready_token(&machine);
    gui::retry(&cfg, &s.retry).expect("user retry");
    let done = AtomicBool::new(false);
    let (worker, user) = thread::scope(|scope| {
        let w = scope.spawn(|| {
            let out = worker_side(&d, &path, "b1", Fake::new());
            done.store(true, Ordering::SeqCst);
            out
        });
        let alive = || !done.load(Ordering::SeqCst);
        assert!(gui::wait_ready(&machine, before.as_deref(), &alive, POLL));
        let mut user = Fake::new();
        let exit =
            gui::run(&cfg, &mut user, Peer::Running(&alive), &mut |_: &Event| {}).expect("user");
        assert_eq!(exit, UserExit::Done);
        let (report, worker) = w.join().expect("worker thread");
        assert_eq!(report.expect("worker").exit, Exit::Done);
        (worker, user)
    });
    assert_eq!(worker.calls(), ["install:git"]);
    assert!(user.calls().contains(&"scoop".to_string()));
    assert!(user.calls().contains(&"install:kopuz".to_string()));
    assert_eq!(user.calls().last().map(String::as_str), Some("summary"));
    assert!(state(&d).installed.contains_key("kopuz"));
}

#[test]
fn a_crash_mid_step_runs_the_step_again_on_the_next_start() {
    let d = dirs("crash");
    let s = selection(&APPS);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let crashed = thread::scope(|scope| {
        scope
            .spawn(|| worker_side(&d, &path, "b1", Fake::new().crash_on("install:argus")))
            .join()
    });
    assert!(crashed.is_err());
    let machine = machine_run(&d.machine, "r1");
    let lines = statuses(&machine.join(WORKER_EVENTS));
    assert_eq!(
        lines.last(),
        Some(&("install:argus".to_string(), StepStatus::Started))
    );
    fs::remove_file(state_path(&d.machine)).expect("drop state");
    let (report, worker, exit, _) = both(&d, "r1", &path, "b1", Fake::new(), Fake::new());
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    assert!(worker.calls().contains(&"install:argus".to_string()));
    let argus: Vec<StepStatus> = statuses(&machine.join(WORKER_EVENTS))
        .into_iter()
        .filter(|(step, _)| step == "install:argus")
        .map(|(_, st)| st)
        .collect();
    assert_eq!(
        argus,
        [StepStatus::Started, StepStatus::Started, StepStatus::Ok]
    );
    let state = state(&d);
    for id in APPS {
        assert!(state.installed.contains_key(id), "{id}");
    }
}

#[test]
fn forged_user_events_never_reach_the_state() {
    let d = dirs("forged");
    let s = selection(&APPS);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let user_events = user_run(&d.user, "r1").join(USER_EVENTS);
    let forged = |step: &str, undo: Vec<UndoEntry>| Event {
        t: 1,
        boot: "b1".into(),
        step: step.into(),
        status: StepStatus::Ok,
        code: None,
        ms: 0,
        tail: vec![],
        undo,
    };
    let hklm = UndoEntry::Registry {
        run: "r1".into(),
        step: "post:zed".into(),
        hive: Hive::Hklm,
        key: r"SYSTEM\CurrentControlSet\Services\X".into(),
        name: "ImagePath".into(),
        value_type: RegType::Sz,
        before: Some("evil.exe".into()),
        after: None,
        owner: "zed".into(),
        target: None,
    };
    append_line(&user_events, &forged("install:argus", vec![])).expect("forged worker step");
    append_line(&user_events, &forged("post:zed", vec![hklm])).expect("forged hklm");
    let (report, worker, exit, _) = both(&d, "r1", &path, "b1", Fake::new(), Fake::new());
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    assert_eq!(report.rejected, 1);
    assert!(worker.calls().contains(&"install:argus".to_string()));
    assert!(record(&d).entries().is_empty());
}

#[test]
fn the_worker_gives_up_when_the_gui_goes_quiet() {
    let d = dirs("quiet");
    let s = selection(&["argus"]);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let cat = Catalog::embedded();
    let env = Env::default();
    let cfg = Config {
        machine: &d.machine,
        selection: &path,
        catalog: &cat,
        env: &env,
        boot: "b1",
        poll: POLL,
        idle: Duration::from_millis(200),
    };
    let report = worker::run(&cfg, &mut Fake::new()).expect("worker");
    assert_eq!(report.exit, Exit::UserGone);
    assert!(state(&d).installed.contains_key("argus"));
}

#[test]
fn only_one_worker_holds_the_lock() {
    let d = dirs("lock");
    fs::create_dir_all(&d.machine).expect("machine");
    let path = d.machine.join("lock");
    let first = Lock::acquire(&path).expect("first");
    assert!(matches!(Lock::acquire(&path), Err(WorkerError::Locked)));
    let s = selection(&["argus"]);
    let selection_path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let (report, fake) = worker_side(&d, &selection_path, "b1", Fake::new());
    assert!(matches!(report, Err(WorkerError::Locked)));
    assert!(fake.calls().is_empty());
    drop(first);
    let pid = fs::read_to_string(&path).expect("pid");
    assert_eq!(pid.trim(), std::process::id().to_string());
    Lock::acquire(&path).expect("free again");
}

#[test]
fn a_bad_selection_is_refused_before_anything_runs() {
    let d = dirs("bad");
    let run = user_run(&d.user, "r1");
    fs::create_dir_all(&run).expect("run dir");
    let path = run.join("selection.json");
    fs::write(&path, br#"{"picked":["argus","no-such-app"]}"#).expect("write");
    let (report, fake) = worker_side(&d, &path, "b1", Fake::new());
    assert!(matches!(report, Err(WorkerError::Rules(_))), "{report:?}");
    assert!(fake.calls().is_empty());
    let odd = d.user.join("runs").join("..bad").join("selection.json");
    let (report, _) = worker_side(&d, &odd, "b1", Fake::new());
    assert!(matches!(report, Err(WorkerError::BadRun(_))), "{report:?}");
}
