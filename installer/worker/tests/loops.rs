mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::Fake;
use winosrust_core::catalog::{Catalog, Hardware, Hive, RegType};
use winosrust_core::plan::{Plan, Process};
use winosrust_core::rules::{Env, Resolution, Selection, TweakLevel, resolve};
use winosrust_core::run::{Event, StepStatus, append_line};
use winosrust_core::state::{State, UndoEntry, UndoRecord};
use winosrust_worker::WorkerError;
use winosrust_worker::exec::Outcome;
use winosrust_worker::files::{
    DETACHED, ERROR, PLAN, USER_EVENTS, WORKER_EVENTS, machine_run, read_events, record_path,
    state_path, user_run,
};
use winosrust_worker::gui::{self, Peer, UserConfig, UserExit};
use winosrust_worker::lock::Lock;
use winosrust_worker::worker::{self, Config, Exit, Report};

const POLL: Duration = Duration::from_millis(5);
const IDLE: Duration = Duration::from_secs(20);
const HANG: Duration = Duration::from_secs(60);

#[derive(Clone)]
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

fn selection_with(ids: &[&str], env: &Env) -> Selection {
    let cat = Catalog::embedded();
    let mut s = Selection {
        picked: ids.iter().map(|id| id.to_string()).collect(),
        ..Selection::default()
    };
    if let Ok(Resolution::Questions(q)) = resolve(&cat, &s, env) {
        s.answers = q
            .iter()
            .map(|q| (q.role.clone(), q.default.clone()))
            .collect();
    }
    s
}

fn selection(ids: &[&str]) -> Selection {
    selection_with(ids, &Env::default())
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

fn worker_env(
    d: &Dirs,
    selection: &Path,
    boot: &str,
    fake: Fake,
    env: &Env,
    idle: Duration,
) -> (Result<Report, WorkerError>, Fake) {
    worker_mode(d, selection, boot, fake, env, idle, false)
}

fn worker_mode(
    d: &Dirs,
    selection: &Path,
    boot: &str,
    fake: Fake,
    env: &Env,
    idle: Duration,
    resume: bool,
) -> (Result<Report, WorkerError>, Fake) {
    let cat = Catalog::embedded();
    let cfg = Config {
        machine: &d.machine,
        user_root: &d.user,
        selection,
        catalog: &cat,
        env,
        boot,
        poll: POLL,
        idle,
        resume,
        sid: SID,
    };
    let mut fake = fake;
    let report = worker::run(&cfg, &mut fake);
    (report, fake)
}

fn resumed(
    d: &Dirs,
    selection: &Path,
    boot: &str,
    fake: Fake,
) -> (Result<Report, WorkerError>, Fake) {
    worker_mode(
        d,
        selection,
        boot,
        fake,
        &Env::default(),
        Duration::from_millis(150),
        true,
    )
}

fn worker_side(
    d: &Dirs,
    selection: &Path,
    boot: &str,
    fake: Fake,
) -> (Result<Report, WorkerError>, Fake) {
    worker_env(d, selection, boot, fake, &Env::default(), IDLE)
}

#[derive(Clone)]
enum Side {
    Denied,
    Alive(Arc<AtomicBool>),
}

fn user_side(
    d: &Dirs,
    run: &str,
    boot: &str,
    fake: Fake,
    side: Side,
    plan: Option<Plan>,
) -> (UserExit, Fake, Vec<Event>) {
    let (d, run, boot) = (d.clone(), run.to_owned(), boot.to_owned());
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let done = match &side {
            Side::Alive(done) => done.clone(),
            Side::Denied => Arc::new(AtomicBool::new(true)),
        };
        let alive = move || !done.load(Ordering::SeqCst);
        let peer = match side {
            Side::Denied => Peer::Denied,
            Side::Alive(_) => Peer::Running(&alive),
        };
        let machine = machine_run(&d.machine, &run);
        let plan =
            plan.unwrap_or_else(|| gui::wait_plan(&machine, &alive, POLL).expect("worker plan"));
        let run_dir = user_run(&d.user, &run);
        let worker_events = machine.join(WORKER_EVENTS);
        let cfg = UserConfig {
            run_dir: &run_dir,
            worker_events: Some(&worker_events),
            stop: &|| false,
            plan: &plan,
            boot: &boot,
            poll: POLL,
        };
        let mut fake = fake;
        let mut seen = Vec::new();
        let exit = gui::run(&cfg, &mut fake, peer, &mut |e: &Event| seen.push(e.clone()));
        let _ = tx.send((exit.expect("user loop"), fake, seen));
    });
    rx.recv_timeout(HANG)
        .expect("the user loop hung or panicked")
}

fn both_env(
    d: &Dirs,
    run: &str,
    selection: &Path,
    boot: &str,
    worker: Fake,
    user: Fake,
    env: &Env,
) -> (Result<Report, WorkerError>, Fake, UserExit, Fake) {
    let done = Arc::new(AtomicBool::new(false));
    thread::scope(|scope| {
        let flag = done.clone();
        let w = scope.spawn(move || {
            let out = worker_env(d, selection, boot, worker, env, IDLE);
            flag.store(true, Ordering::SeqCst);
            out
        });
        let (exit, user, _) = user_side(d, run, boot, user, Side::Alive(done.clone()), None);
        let (report, worker) = w.join().expect("worker thread");
        (report, worker, exit, user)
    })
}

fn both(
    d: &Dirs,
    run: &str,
    selection: &Path,
    boot: &str,
    worker: Fake,
    user: Fake,
) -> (Report, Fake, UserExit, Fake) {
    let (report, worker, exit, user) =
        both_env(d, run, selection, boot, worker, user, &Env::default());
    (report.expect("worker"), worker, exit, user)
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

fn error_text(dir: &Path) -> String {
    fs::read_to_string(dir.join(ERROR)).unwrap_or_default()
}

const APPS: [&str; 3] = ["argus", "kopuz", "zed"];
const SID: &str = "S-1-5-21-1000";
const REBOOTING: [&str; 3] = ["argus", "kopuz", "rtaskmgr-win32"];

fn tweaks_entry(run: &str) -> UndoEntry {
    UndoEntry::Tweaks {
        run: run.into(),
        step: "tweaks".into(),
        ids: vec!["WPFTweaksTele".into()],
        winutil: "26.12.13".into(),
        undoable: true,
    }
}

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
    assert!(worker.resumed().is_empty());
    let machine = machine_run(&d.machine, "r1");
    assert_eq!(worker::load_plan(&machine).expect("plan"), plan);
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
    let copy = Selection::from_bytes(&fs::read(machine.join("selection.json")).expect("copy"))
        .expect("parse");
    assert_eq!(copy, s);
    assert_eq!(error_text(&machine), "");
}

#[test]
fn a_hardware_gated_app_runs_with_the_detected_hardware() {
    let d = dirs("hardware");
    let env = Env {
        vendors: BTreeSet::from([Hardware::Intel]),
        ..Env::default()
    };
    let s = selection_with(&["intel-dsa", "argus"], &env);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let (report, worker, exit, _) = both_env(&d, "r1", &path, "b1", Fake::new(), Fake::new(), &env);
    let machine = machine_run(&d.machine, "r1");
    let report = report.unwrap_or_else(|err| panic!("{err}: {}", error_text(&machine)));
    assert_eq!(report.exit, Exit::Done);
    assert_eq!(exit, UserExit::Done);
    for step in ["install:intel-dsa", "install:argus"] {
        assert!(
            worker.calls().contains(&step.to_string()),
            "{step}: {:?}",
            worker.calls()
        );
    }
    let d = dirs("no-hardware");
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let (report, fake) = worker_side(&d, &path, "b1", Fake::new());
    assert!(matches!(report, Err(WorkerError::Rules(_))), "{report:?}");
    assert!(fake.calls().is_empty());
}

#[test]
fn a_reboot_stops_both_sides_and_the_next_boot_resumes() {
    let d = dirs("reboot");
    let s = selection(&REBOOTING);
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
fn a_reboot_with_only_user_steps_held_stops_the_worker_at_once() {
    let d = dirs("reboot-user-held");
    let s = selection(&["argus", "zed"]);
    let plan = plan_of(&s);
    let held: Vec<&str> = plan
        .steps
        .iter()
        .filter(|st| (7..=8).contains(&st.phase))
        .map(|st| st.id.as_str())
        .collect();
    assert!(held.contains(&"post:zed"), "{held:?}");
    assert!(
        plan.steps
            .iter()
            .filter(|st| (7..=8).contains(&st.phase))
            .all(|st| st.process == Process::User)
    );
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let reboot = Fake::new().on("install:argus", Outcome::new(StepStatus::RebootNeeded));
    let start = Instant::now();
    let (report, _, exit, _) = both(&d, "r1", &path, "b1", reboot, Fake::new());
    assert_eq!(
        (report.exit, exit),
        (Exit::NeedReboot, UserExit::NeedReboot)
    );
    assert!(start.elapsed() < IDLE / 4, "{:?}", start.elapsed());
    assert!(state(&d).pending.is_some_and(|p| p.reboot));
}

#[test]
fn a_new_boot_with_nothing_left_clears_the_pending_reboot() {
    let d = dirs("pending-done");
    let s = selection(&["argus"]);
    let plan = plan_of(&s);
    assert!(plan.steps.iter().all(|st| !(7..=8).contains(&st.phase)));
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let reboot = Fake::new().on("install:argus", Outcome::new(StepStatus::RebootNeeded));
    let (report, _, exit, _) = both(&d, "r1", &path, "b1", reboot, Fake::new());
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    assert!(
        state(&d)
            .pending
            .is_some_and(|p| p.reboot && p.boot == "b1")
    );
    let (report, worker) = worker_side(&d, &path, "b1", Fake::new());
    assert_eq!(report.expect("same boot").exit, Exit::Done);
    assert!(state(&d).pending.is_some(), "the same boot keeps it");
    let (report, worker_b2) = worker_side(&d, &path, "b2", Fake::new());
    assert_eq!(report.expect("new boot").exit, Exit::Done);
    assert!(worker.calls().is_empty() && worker_b2.calls().is_empty());
    assert_eq!(state(&d).pending, None);
}

#[test]
fn another_run_on_a_new_boot_settles_a_finished_pending_run() {
    let d = dirs("pending-two-done");
    let first = gui::write_selection(&d.user, "r1", &selection(&["argus"])).expect("r1");
    let reboot = Fake::new().on("install:argus", Outcome::new(StepStatus::RebootNeeded));
    let (report, _, exit, _) = both(&d, "r1", &first, "b1", reboot, Fake::new());
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    assert!(state(&d).pending.is_some_and(|p| p.run == "r1"));
    let second = gui::write_selection(&d.user, "r2", &selection(&["zed"])).expect("r2");
    let (report, _) = worker_env(
        &d,
        &second,
        "b2",
        Fake::new(),
        &Env::default(),
        Duration::from_millis(300),
    );
    assert_eq!(report.expect("r2").exit, Exit::UserGone);
    assert_eq!(state(&d).pending, None);
}

#[test]
fn another_run_keeps_the_pending_reboot_of_an_unfinished_run() {
    let d = dirs("pending-two-open");
    let first = gui::write_selection(&d.user, "r1", &selection(&REBOOTING)).expect("r1");
    let reboot = Fake::new().on("install:argus", Outcome::new(StepStatus::RebootNeeded));
    let (report, _, exit, _) = both(&d, "r1", &first, "b1", reboot, Fake::new());
    assert_eq!(
        (report.exit, exit),
        (Exit::NeedReboot, UserExit::NeedReboot)
    );
    let second = gui::write_selection(&d.user, "r2", &selection(&["zed"])).expect("r2");
    let (report, _) = worker_env(
        &d,
        &second,
        "b2",
        Fake::new(),
        &Env::default(),
        Duration::from_millis(300),
    );
    assert_eq!(report.expect("r2").exit, Exit::UserGone);
    let pending = state(&d).pending.expect("r1 is still pending");
    assert_eq!((pending.run.as_str(), pending.boot.as_str()), ("r1", "b1"));
    assert!(pending.reboot);
}

#[test]
fn a_detached_gui_lets_the_worker_finish_its_steps_and_exit() {
    let d = dirs("detached");
    let s = selection(&APPS);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    fs::write(user_run(&d.user, "r1").join(DETACHED), b"1").expect("marker");
    let start = Instant::now();
    let (report, worker) = worker_side(&d, &path, "b1", Fake::new());
    assert_eq!(report.expect("worker").exit, Exit::UserGone);
    assert!(start.elapsed() < IDLE / 4, "{:?}", start.elapsed());
    assert!(worker.calls().contains(&"install:argus".to_string()));
    assert!(state(&d).installed.contains_key("argus"));
}

#[test]
fn an_odd_detached_marker_still_lets_the_worker_finish() {
    let d = dirs("detached-odd");
    let s = selection(&APPS);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    fs::create_dir(user_run(&d.user, "r1").join(DETACHED)).expect("a folder as marker");
    let (report, worker) = worker_side(&d, &path, "b1", Fake::new());
    assert_eq!(report.expect("worker").exit, Exit::UserGone);
    assert!(worker.calls().contains(&"install:argus".to_string()));
}

#[test]
fn a_busy_lock_is_reported_in_spanish() {
    assert_eq!(WorkerError::Locked.to_string(), winosrust_worker::LOCKED);
    assert!(winosrust_worker::LOCKED.contains("segundo plano"));
}

#[test]
fn a_stopped_user_loop_writes_nothing() {
    let d = dirs("stopped");
    let s = selection(&APPS);
    let plan = plan_of(&s);
    gui::write_selection(&d.user, "r1", &s).expect("selection");
    let run_dir = user_run(&d.user, "r1");
    let (tx, rx) = mpsc::channel();
    let (dir, steps) = (run_dir.clone(), plan.clone());
    thread::spawn(move || {
        let alive = || true;
        let cfg = UserConfig {
            run_dir: &dir,
            worker_events: None,
            plan: &steps,
            boot: "b1",
            poll: POLL,
            stop: &|| true,
        };
        let mut fake = Fake::new();
        let mut seen = Vec::new();
        let exit = gui::run(&cfg, &mut fake, Peer::Running(&alive), &mut |e: &Event| {
            seen.push(e.clone())
        });
        let _ = tx.send((exit.expect("user loop"), fake, seen));
    });
    let (exit, fake, seen) = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the stopped user loop kept running");
    assert_eq!(exit, UserExit::Stopped);
    assert!(fake.calls().is_empty());
    assert!(!run_dir.join(USER_EVENTS).exists());
    for id in ids(&plan, Process::Worker) {
        let failed = seen.iter().find(|e| e.step == id).expect(&id);
        assert_eq!(failed.status, StepStatus::Failed);
        assert_eq!(failed.tail, [gui::STOPPED]);
    }
}

#[test]
fn the_worker_waits_for_slow_user_steps_before_stopping_for_a_reboot() {
    let d = dirs("slow-user");
    let s = selection(&REBOOTING);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let reboot = Fake::new().on("install:argus", Outcome::new(StepStatus::RebootNeeded));
    let slow = Fake::new().slow("install:kopuz", Duration::from_millis(400));
    let (report, _, exit, _) = both(&d, "r1", &path, "b1", reboot, slow);
    assert_eq!(
        (report.exit, exit),
        (Exit::NeedReboot, UserExit::NeedReboot)
    );
    assert!(
        state(&d).installed.contains_key("kopuz"),
        "{:?}",
        state(&d).installed
    );
}

#[test]
fn resuming_an_older_run_keeps_what_a_newer_finished_run_did() {
    let d = dirs("two-runs");
    let first = selection(&REBOOTING);
    let r1 = gui::write_selection(&d.user, "r1", &first).expect("r1");
    let reboot = Fake::new().on("install:argus", Outcome::new(StepStatus::RebootNeeded));
    let (report, _, _, _) = both(&d, "r1", &r1, "b1", reboot, Fake::new());
    assert_eq!(report.exit, Exit::NeedReboot);

    let mut second = selection(&["zed", "glint"]);
    second.tweak_level = Some(TweakLevel::Medio);
    let r2 = gui::write_selection(&d.user, "r2", &second).expect("r2");
    let tweaks = Fake::new().on(
        "tweaks",
        Outcome {
            undo: vec![tweaks_entry("r2")],
            ..Outcome::new(StepStatus::Ok)
        },
    );
    let (report, _, exit, _) = both(&d, "r2", &r2, "b1", tweaks, Fake::new());
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    assert!(state(&d).installed.contains_key("zed"));

    let (report, _, exit, _) = both(&d, "r1", &r1, "b2", Fake::new(), Fake::new());
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    let state = state(&d);
    for id in ["zed", "argus", "kopuz", "rtaskmgr-win32"] {
        assert!(
            state.installed.contains_key(id),
            "{id}: {:?}",
            state.installed
        );
    }
    assert_eq!(state.selection, second);
    assert_eq!(
        state.owners.get("win-e").map(String::as_str),
        Some("glint"),
        "{:?}",
        state.owners
    );
    assert_eq!(
        state.assoc.get("folders").map(String::as_str),
        Some("glint"),
        "{:?}",
        state.assoc
    );
    assert!(
        state.owners.contains_key("ctrl-shift-esc"),
        "{:?}",
        state.owners
    );
    assert!(record(&d).entries().contains(&tweaks_entry("r2")));
}

#[test]
fn a_crash_between_the_state_and_the_applied_counts_changes_nothing() {
    let d = dirs("applied-lag");
    let mut s = selection(&APPS);
    s.tweak_level = Some(TweakLevel::Medio);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let tweaks = Fake::new().on(
        "tweaks",
        Outcome {
            undo: vec![tweaks_entry("r1")],
            ..Outcome::new(StepStatus::Ok)
        },
    );
    let (report, _, exit, _) = both(&d, "r1", &path, "b1", tweaks, Fake::new());
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    let (before_state, before_record) = (state(&d), record(&d));
    let applied = machine_run(&d.machine, "r1").join("applied");
    assert!(applied.exists());
    fs::write(&applied, b"0 0").expect("roll back the counts");
    let (report, fake) = worker_side(&d, &path, "b1", Fake::new());
    assert_eq!(report.expect("replay").exit, Exit::Done);
    assert!(fake.calls().is_empty());
    assert_eq!(state(&d), before_state);
    assert_eq!(record(&d), before_record);
    assert_eq!(record(&d).entries().len(), 1);
}

#[test]
fn resuming_after_a_used_retry_does_not_retry_again() {
    let d = dirs("retry-reboot");
    let mut s = selection(&REBOOTING);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let first = Fake::new()
        .on("install:argus", Outcome::new(StepStatus::RebootNeeded))
        .on("install:git", Outcome::failed("sin red"));
    let (report, _, exit, user) = both(&d, "r1", &path, "b1", first, Fake::new());
    assert_eq!(
        (report.exit, exit),
        (Exit::NeedReboot, UserExit::NeedReboot)
    );
    assert!(!user.calls().contains(&"install:kopuz".to_string()));
    s.retry = vec!["kopuz".into()];
    let path = gui::write_selection(&d.user, "r1", &s).expect("retry selection");
    let machine = machine_run(&d.machine, "r1");
    let plan = worker::load_plan(&machine).expect("plan");
    let run_dir = user_run(&d.user, "r1");
    let worker_events = machine.join(WORKER_EVENTS);
    let cfg = UserConfig {
        run_dir: &run_dir,
        worker_events: Some(&worker_events),
        stop: &|| false,
        plan: &plan,
        boot: "b1",
        poll: POLL,
    };
    let before = gui::ready_token(&machine);
    gui::retry(&cfg, &s.retry).expect("user retry");
    let done = Arc::new(AtomicBool::new(false));
    thread::scope(|scope| {
        let flag = done.clone();
        let (d, path) = (&d, &path);
        let w = scope.spawn(move || {
            let out = worker_side(d, path, "b1", Fake::new());
            flag.store(true, Ordering::SeqCst);
            out
        });
        let alive = || !done.load(Ordering::SeqCst);
        assert!(gui::wait_ready(&machine, before.as_deref(), &alive, POLL));
        let side = Side::Alive(done.clone());
        let (exit, user, _) = user_side(d, "r1", "b1", Fake::new(), side, Some(plan.clone()));
        let (report, worker) = w.join().expect("worker thread");
        assert_eq!(
            (report.expect("worker").exit, exit),
            (Exit::NeedReboot, UserExit::NeedReboot)
        );
        assert_eq!(worker.calls(), ["install:git"]);
        assert!(user.calls().contains(&"install:kopuz".to_string()));
    });
    let (report, worker, exit, user) = both(&d, "r1", &path, "b2", Fake::new(), Fake::new());
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    let ran: Vec<&String> = worker.calls().iter().chain(user.calls()).collect();
    assert!(
        !ran.iter()
            .any(|c| *c == "install:git" || *c == "install:kopuz"),
        "{ran:?}"
    );
    assert!(ran.iter().any(|c| *c == "summary"), "{ran:?}");
    let state = state(&d);
    for id in REBOOTING.iter().chain(&["kopuz"]) {
        assert!(
            state.installed.contains_key(*id),
            "{id}: {:?}",
            state.installed
        );
    }
}

#[test]
fn a_broken_plan_in_another_run_stops_the_worker() {
    let d = dirs("other-plan");
    let other = machine_run(&d.machine, "r-old");
    fs::create_dir_all(&other).expect("other run");
    fs::write(other.join(PLAN), b"{ broken").expect("broken plan");
    let path = gui::write_selection(&d.user, "r1", &selection(&["argus"])).expect("selection");
    let (report, fake) = worker_side(&d, &path, "b1", Fake::new());
    assert!(
        matches!(&report, Err(WorkerError::Plan(text)) if text.contains("r-old")),
        "{report:?}"
    );
    assert!(fake.calls().is_empty());
}

#[test]
fn an_older_run_does_not_resume_while_a_newer_one_is_unfinished() {
    let d = dirs("superseded");
    let r1 = gui::write_selection(&d.user, "r1", &selection(&REBOOTING)).expect("r1");
    let reboot = Fake::new().on("install:argus", Outcome::new(StepStatus::RebootNeeded));
    let (report, _, _, _) = both(&d, "r1", &r1, "b1", reboot, Fake::new());
    assert_eq!(report.exit, Exit::NeedReboot);
    let r2 = gui::write_selection(&d.user, "r2", &selection(&["zed"])).expect("r2");
    let crashed = thread::scope(|scope| {
        scope
            .spawn(|| worker_side(&d, &r2, "b1", Fake::new().crash_on("install:zed")))
            .join()
    });
    assert!(crashed.is_err());
    let (report, fake) = worker_side(&d, &r1, "b2", Fake::new());
    assert!(
        matches!(&report, Err(WorkerError::Superseded(run)) if run == "r2"),
        "{report:?}"
    );
    assert!(fake.calls().is_empty());
    let text = error_text(&machine_run(&d.machine, "r1"));
    assert!(
        text.contains("r2") && text.contains("Termina o deshaz"),
        "{text}"
    );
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
        Side::Denied,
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
    let gone = Side::Alive(Arc::new(AtomicBool::new(true)));
    let (exit, _, seen) = user_side(&d, "r1", "b1", Fake::new(), gone, Some(plan));
    assert_eq!(exit, UserExit::Done);
    let git = seen.iter().find(|e| e.step == "install:git").expect("git");
    assert_eq!(
        git.tail,
        ["El proceso de administrador se cerró antes de acabar."]
    );
}

fn retry_run(d: &Dirs, s: &mut Selection) -> PathBuf {
    let path = gui::write_selection(&d.user, "r1", s).expect("selection");
    let broken = Fake::new().on("install:git", Outcome::failed("sin red"));
    let (report, _, exit, user) = both(d, "r1", &path, "b1", broken, Fake::new());
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    assert!(!user.calls().contains(&"install:kopuz".to_string()));
    s.retry = vec!["kopuz".into()];
    gui::write_selection(&d.user, "r1", s).expect("retry selection")
}

#[test]
fn retry_reruns_the_failed_item_in_both_processes() {
    let d = dirs("retry");
    let mut s = selection(&APPS);
    let path = retry_run(&d, &mut s);
    assert!(!state(&d).installed.contains_key("kopuz"));
    let machine = machine_run(&d.machine, "r1");
    let plan = worker::load_plan(&machine).expect("plan");
    let run_dir = user_run(&d.user, "r1");
    let worker_events = machine.join(WORKER_EVENTS);
    let cfg = UserConfig {
        run_dir: &run_dir,
        worker_events: Some(&worker_events),
        stop: &|| false,
        plan: &plan,
        boot: "b1",
        poll: POLL,
    };
    let before = gui::ready_token(&machine);
    gui::retry(&cfg, &s.retry).expect("user retry");
    let done = Arc::new(AtomicBool::new(false));
    let worker = thread::scope(|scope| {
        let flag = done.clone();
        let (d, path) = (&d, &path);
        let w = scope.spawn(move || {
            let out = worker_side(d, path, "b1", Fake::new());
            flag.store(true, Ordering::SeqCst);
            out
        });
        let alive = || !done.load(Ordering::SeqCst);
        assert!(gui::wait_ready(&machine, before.as_deref(), &alive, POLL));
        let (exit, user, _) = user_side(
            d,
            "r1",
            "b1",
            Fake::new(),
            Side::Alive(done.clone()),
            Some(plan.clone()),
        );
        assert_eq!(exit, UserExit::Done);
        assert!(user.calls().contains(&"scoop".to_string()));
        assert!(user.calls().contains(&"install:kopuz".to_string()));
        assert_eq!(user.calls().last().map(String::as_str), Some("summary"));
        let (report, worker) = w.join().expect("worker thread");
        assert_eq!(report.expect("worker").exit, Exit::Done);
        worker
    });
    assert_eq!(worker.calls(), ["install:git"]);
    assert!(state(&d).installed.contains_key("kopuz"));
}

#[test]
fn a_retry_request_is_used_once_even_if_the_worker_starts_again() {
    let d = dirs("retry-once");
    let mut s = selection(&APPS);
    let path = retry_run(&d, &mut s);
    let again = Fake::new().on("install:git", Outcome::failed("sin red"));
    let quick = Duration::from_millis(150);
    let (report, fake) = worker_env(&d, &path, "b1", again, &Env::default(), quick);
    report.expect("first start");
    assert_eq!(fake.calls(), ["install:git"]);
    let (report, fake) = worker_env(&d, &path, "b2", Fake::new(), &Env::default(), quick);
    report.expect("second start");
    assert!(fake.calls().is_empty(), "{:?}", fake.calls());
}

#[test]
fn an_unreadable_retry_selection_stops_the_worker() {
    let d = dirs("retry-broken");
    let mut s = selection(&APPS);
    let path = retry_run(&d, &mut s);
    let machine = machine_run(&d.machine, "r1");
    let before = gui::ready_token(&machine);
    fs::write(&path, b"{ not json").expect("break selection");
    let (report, fake) = worker_side(&d, &path, "b1", Fake::new());
    assert!(matches!(report, Err(WorkerError::State(_))), "{report:?}");
    assert!(fake.calls().is_empty());
    assert_eq!(gui::ready_token(&machine), before);
    assert!(!error_text(&machine).is_empty());
}

#[test]
fn a_crash_mid_step_runs_the_step_again_without_calling_it_preexisting() {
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
    assert_eq!(worker.resumed(), ["install:argus"]);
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
    let d = dirs("crash-early");
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let crashed = thread::scope(|scope| {
        scope
            .spawn(|| worker_side(&d, &path, "b1", Fake::new().crash_early_on("install:argus")))
            .join()
    });
    assert!(crashed.is_err());
    let (report, worker, _, _) = both(&d, "r1", &path, "b1", Fake::new(), Fake::new());
    assert_eq!(report.exit, Exit::Done);
    assert!(worker.calls().contains(&"install:argus".to_string()));
    assert!(worker.resumed().is_empty(), "{:?}", worker.resumed());
}

#[test]
fn user_entries_are_tied_to_the_account_of_the_worker_and_worker_entries_are_not() {
    let d = dirs("signed");
    let mut s = selection(&["ouch"]);
    s.tweak_level = Some(TweakLevel::Medio);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let mut old = UndoRecord::new();
    let unsigned = UndoEntry::Scoop {
        run: "r0".into(),
        step: "install:ouch".into(),
        app: "ouch".into(),
    };
    old.push(Process::User, unsigned.clone());
    fs::create_dir_all(record_path(&d.machine).parent().expect("undo")).expect("undo");
    fs::write(record_path(&d.machine), old.to_bytes().expect("bytes")).expect("old record");
    let scoop = UndoEntry::Scoop {
        run: "r1".into(),
        step: "install:ouch".into(),
        app: "ouch".into(),
    };
    let user = Fake::new().on(
        "install:ouch",
        Outcome {
            undo: vec![scoop.clone()],
            ..Outcome::new(StepStatus::Ok)
        },
    );
    let worker = Fake::new().on(
        "tweaks",
        Outcome {
            undo: vec![tweaks_entry("r1")],
            ..Outcome::new(StepStatus::Ok)
        },
    );
    let (report, _, exit, _) = both(&d, "r1", &path, "b1", worker, user);
    assert_eq!((report.exit, exit), (Exit::Done, UserExit::Done));
    let record = record(&d);
    let signed: Vec<(Process, Option<&str>, &UndoEntry)> = record
        .recorded()
        .iter()
        .map(|r| (r.from, r.sid.as_deref(), &r.entry))
        .collect();
    assert!(
        signed.contains(&(Process::User, None, &unsigned)),
        "{signed:?}"
    );
    assert!(
        signed.contains(&(Process::User, Some(SID), &scoop)),
        "{signed:?}"
    );
    assert!(
        signed.contains(&(Process::Worker, None, &tweaks_entry("r1"))),
        "{signed:?}"
    );
}

#[test]
fn forged_user_events_never_reach_the_state_and_are_reported() {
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
    assert!(error_text(&machine_run(&d.machine, "r1")).contains("post:zed"));
}

#[test]
fn the_worker_gives_up_when_the_gui_goes_quiet() {
    let d = dirs("quiet");
    let path = gui::write_selection(&d.user, "r1", &selection(&["argus"])).expect("selection");
    let (report, _) = worker_env(
        &d,
        &path,
        "b1",
        Fake::new(),
        &Env::default(),
        Duration::from_millis(200),
    );
    assert_eq!(report.expect("worker").exit, Exit::UserGone);
    assert!(state(&d).installed.contains_key("argus"));
}

#[test]
fn only_one_worker_holds_the_lock() {
    let d = dirs("lock");
    fs::create_dir_all(&d.machine).expect("machine");
    let path = d.machine.join("lock");
    let first = Lock::acquire(&path).expect("first");
    assert!(matches!(Lock::acquire(&path), Err(WorkerError::Locked)));
    let selection_path =
        gui::write_selection(&d.user, "r1", &selection(&["argus"])).expect("selection");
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
    assert!(error_text(&machine_run(&d.machine, "r1")).contains("no-such-app"));
    let odd = d.user.join("runs").join("..bad").join("selection.json");
    let (report, _) = worker_side(&d, &odd, "b1", Fake::new());
    assert!(matches!(report, Err(WorkerError::BadRun(_))), "{report:?}");
    assert!(!error_text(&d.machine).is_empty());
}

#[test]
fn the_selection_must_sit_in_its_run_folder_under_the_user_root() {
    let d = dirs("shape");
    let s = selection(&["argus"]);
    let good = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let elsewhere = d.user.parent().expect("root").join("elsewhere").join("r1");
    fs::create_dir_all(&elsewhere).expect("dir");
    fs::copy(&good, elsewhere.join("selection.json")).expect("copy");
    let renamed = user_run(&d.user, "r1").join("other.json");
    fs::copy(&good, &renamed).expect("copy");
    for path in [elsewhere.join("selection.json"), renamed] {
        let (report, fake) = worker_side(&d, &path, "b1", Fake::new());
        assert!(
            matches!(report, Err(WorkerError::BadRun(_))),
            "{path:?}: {report:?}"
        );
        assert!(fake.calls().is_empty());
    }
    let big = user_run(&d.user, "r2");
    fs::create_dir_all(&big).expect("dir");
    fs::write(big.join("selection.json"), vec![b' '; 2 << 20]).expect("big");
    let (report, _) = worker_side(&d, &big.join("selection.json"), "b1", Fake::new());
    assert!(matches!(report, Err(WorkerError::Io(_))), "{report:?}");
}

#[cfg(unix)]
#[test]
fn links_in_the_user_or_worker_folders_are_refused() {
    use std::os::unix::fs::symlink;
    let d = dirs("links");
    let s = selection(&["argus"]);
    let real = gui::write_selection(&d.user, "real", &s).expect("selection");
    let linked = user_run(&d.user, "r1");
    fs::create_dir_all(&linked).expect("dir");
    symlink(&real, linked.join("selection.json")).expect("symlink");
    let (report, fake) = worker_side(&d, &linked.join("selection.json"), "b1", Fake::new());
    assert!(matches!(report, Err(WorkerError::Io(_))), "{report:?}");
    assert!(fake.calls().is_empty());
    symlink(user_run(&d.user, "real"), user_run(&d.user, "r2")).expect("dir symlink");
    let (report, _) = worker_side(
        &d,
        &user_run(&d.user, "r2").join("selection.json"),
        "b1",
        Fake::new(),
    );
    assert!(matches!(report, Err(WorkerError::Io(_))), "{report:?}");
    let outside = d.machine.parent().expect("parent").join("outside");
    fs::create_dir_all(&outside).expect("outside");
    fs::create_dir_all(d.machine.join("runs")).expect("runs");
    symlink(&outside, machine_run(&d.machine, "real")).expect("machine symlink");
    let (report, fake) = worker_side(&d, &real, "b1", Fake::new());
    assert!(matches!(report, Err(WorkerError::Io(_))), "{report:?}");
    assert!(fake.calls().is_empty());
    assert!(fs::read_dir(&outside).expect("outside").next().is_none());
}

#[test]
fn a_plan_from_another_schema_is_refused() {
    let d = dirs("plan-schema");
    let path = gui::write_selection(&d.user, "r1", &selection(&["argus"])).expect("selection");
    let quick = Duration::from_millis(100);
    let (report, _) = worker_env(&d, &path, "b1", Fake::new(), &Env::default(), quick);
    assert_eq!(report.expect("first").exit, Exit::UserGone);
    let file = machine_run(&d.machine, "r1").join(PLAN);
    let text = fs::read_to_string(&file).expect("plan");
    assert!(text.contains("\"schema\": 1"), "{text}");
    fs::write(&file, text.replacen("\"schema\": 1", "\"schema\": 99", 1)).expect("rewrite");
    let (report, _) = worker_side(&d, &path, "b1", Fake::new());
    assert!(
        matches!(report, Err(WorkerError::PlanSchema(99))),
        "{report:?}"
    );
}

#[test]
fn the_resume_mode_needs_a_kept_plan_and_a_reboot_from_an_earlier_boot() {
    let d = dirs("resume-mode");
    let s = selection(&REBOOTING);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let (report, fake) = resumed(&d, &path, "b1", Fake::new());
    assert!(
        matches!(report, Err(WorkerError::NotResumable(_))),
        "{report:?}"
    );
    assert!(fake.calls().is_empty());
    assert!(!machine_run(&d.machine, "r1").join(PLAN).exists());
    let reboot = Fake::new().on("install:argus", Outcome::new(StepStatus::RebootNeeded));
    let (report, _, _, _) = both(&d, "r1", &path, "b1", reboot, Fake::new());
    assert_eq!(report.exit, Exit::NeedReboot);
    let (report, fake) = resumed(&d, &path, "b1", Fake::new());
    assert!(
        matches!(report, Err(WorkerError::NotResumable(_))),
        "{report:?}"
    );
    assert!(fake.calls().is_empty());
    let (report, fake) = resumed(&d, &path, "b2", Fake::new());
    report.expect("a new boot resumes");
    assert!(!fake.calls().is_empty());
}

#[test]
fn a_finished_run_is_not_resumed_by_the_task() {
    let d = dirs("resume-finished");
    let s = selection(&["argus"]);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let (report, _, _, _) = both(&d, "r1", &path, "b1", Fake::new(), Fake::new());
    assert_eq!(report.exit, Exit::Done);
    let (report, fake) = resumed(&d, &path, "b2", Fake::new());
    assert!(
        matches!(report, Err(WorkerError::NotResumable(_))),
        "{report:?}"
    );
    assert!(fake.calls().is_empty());
}

#[test]
fn the_resume_mode_ignores_retry_requests_in_the_user_selection() {
    for (name, resume) in [("retry-normal", false), ("retry-resume", true)] {
        let d = dirs(name);
        let mut s = selection(&REBOOTING);
        let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
        let first = Fake::new()
            .on("install:argus", Outcome::new(StepStatus::RebootNeeded))
            .on("install:git", Outcome::failed("sin red"));
        let (report, _, _, _) = both(&d, "r1", &path, "b1", first, Fake::new());
        assert_eq!(report.exit, Exit::NeedReboot);
        s.retry = vec!["kopuz".into()];
        gui::write_selection(&d.user, "r1", &s).expect("retry");
        let (report, fake) = worker_mode(
            &d,
            &path,
            "b2",
            Fake::new(),
            &Env::default(),
            Duration::from_millis(150),
            resume,
        );
        report.expect("worker");
        assert_eq!(
            fake.calls().contains(&"install:git".to_string()),
            !resume,
            "{name}: {:?}",
            fake.calls()
        );
    }
}

#[test]
fn only_a_worker_step_that_needs_a_reboot_asks_for_the_task() {
    let d = dirs("worker-reboot");
    let s = selection(&REBOOTING);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let reboot = Fake::new().on("install:argus", Outcome::new(StepStatus::RebootNeeded));
    let (report, _, _, _) = both(&d, "r1", &path, "b1", reboot, Fake::new());
    assert_eq!(report.exit, Exit::NeedReboot);
    assert!(report.worker_reboot);
    let d = dirs("user-reboot");
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let user = Fake::new().on("install:kopuz", Outcome::new(StepStatus::RebootNeeded));
    let (report, _, _, _) = both(&d, "r1", &path, "b1", Fake::new(), user);
    assert_eq!(report.exit, Exit::NeedReboot);
    assert!(!report.worker_reboot);
}

#[test]
fn the_interface_waits_for_a_user_step_that_asks_for_a_reboot_late() {
    let d = dirs("late-user-reboot");
    let s = selection(&REBOOTING);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let user_events = user_run(&d.user, "r1").join(USER_EVENTS);
    let worker_events = machine_run(&d.machine, "r1").join(WORKER_EVENTS);
    let interface = "winrust:rtaskmgr-win32";
    let worker = Fake::new().after(
        "install:argus",
        user_events,
        "install:kopuz",
        StepStatus::Started,
    );
    let user = Fake::new()
        .after("install:kopuz", worker_events, interface, StepStatus::Ok)
        .on("install:kopuz", Outcome::new(StepStatus::RebootNeeded));
    let (report, worker, exit, user) = both(&d, "r1", &path, "b1", worker, user);
    assert_eq!(report.exit, Exit::NeedReboot);
    assert_eq!(exit, UserExit::NeedReboot);
    assert!(!report.worker_reboot);
    assert!(!worker.calls().iter().any(|c| c == interface));
    assert!(!user.calls().iter().any(|c| c == "summary"));
}

#[test]
fn the_finishing_hook_runs_while_the_lock_is_held_even_on_errors() {
    let d = dirs("hook");
    let s = selection(&["argus"]);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let cat = Catalog::embedded();
    let env = Env::default();
    let cfg = Config {
        machine: &d.machine,
        user_root: &d.user,
        selection: &path,
        catalog: &cat,
        env: &env,
        boot: "b1",
        poll: POLL,
        idle: Duration::from_millis(150),
        resume: true,
        sid: SID,
    };
    let mut seen = Vec::new();
    let lock = d.machine.join("lock");
    let report = worker::run_then(&cfg, &mut Fake::new(), &mut |report| {
        seen.push((
            report.is_some(),
            matches!(Lock::acquire(&lock), Err(WorkerError::Locked)),
        ));
    });
    assert!(report.is_err());
    assert_eq!(seen, [(false, true)]);
}

#[test]
fn a_resumed_run_that_finishes_leaves_no_task_behind() {
    let d = dirs("resume-done");
    let s = selection(&REBOOTING);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let reboot = Fake::new().on("install:argus", Outcome::new(StepStatus::RebootNeeded));
    let (report, _, _, _) = both(&d, "r1", &path, "b1", reboot, Fake::new());
    assert!(report.worker_reboot);
    let (report, _, _, _) = both(&d, "r1", &path, "b2", Fake::new(), Fake::new());
    assert_eq!(report.exit, Exit::Done);
    assert!(!report.worker_reboot);
}

#[test]
fn a_user_reboot_alone_cannot_open_the_resume_gate() {
    let d = dirs("resume-user");
    let s = selection(&REBOOTING);
    let path = gui::write_selection(&d.user, "r1", &s).expect("selection");
    let user = Fake::new().on("install:kopuz", Outcome::new(StepStatus::RebootNeeded));
    let (report, _, _, _) = both(&d, "r1", &path, "b1", Fake::new(), user);
    assert_eq!(report.exit, Exit::NeedReboot);
    assert!(state(&d).pending.is_some_and(|p| p.reboot));
    let (report, fake) = resumed(&d, &path, "b2", Fake::new());
    assert!(
        matches!(report, Err(WorkerError::NotResumable(_))),
        "{report:?}"
    );
    assert!(fake.calls().is_empty());
}
