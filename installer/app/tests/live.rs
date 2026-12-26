mod common;
mod live_host;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::platform::WindowEvent;
use slint::{ComponentHandle, Model};
use winosrust_app::live::Host;
use winosrust_app::ui::{self, Options};
use winosrust_app::undo;
use winosrust_app::{StepState, Wizard};
use winosrust_core::rules::Selection;
use winosrust_core::run::StepStatus;
use winosrust_core::state::{Pending, State};
use winosrust_worker::exec::Outcome;
use winosrust_worker::files::{
    DETACHED, SELECTION, USER_EVENTS, WORKER_EVENTS, machine_run, state_path, user_run,
};
use winosrust_worker::worker;

use common::*;
use live_host::*;

const START_OVER: (f32, f32) = (539.0, 391.0);

#[test]
fn install_runs_the_real_worker_and_user_loops_into_the_summary() {
    let h = harness();
    let host = Arc::new(TestHost::new("install", vec![]));
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    assert!(wizard.get_can_cancel());
    finish(&h, &host, &wizard);
    assert!(!wizard.get_can_cancel());
    let total = wizard.get_steps().row_count() as i32;
    assert_eq!(wizard.get_done(), total);
    assert_eq!(wizard.get_fail_count(), 0);
    assert!(!wizard.get_reboot_pending());
    assert_eq!(counted(&wizard), total);
    assert_eq!(host.launched(), 1);
    assert_eq!(host.logon(), [true, false]);
    let runs = host.runs();
    assert_eq!(runs.len(), 1, "{runs:?}");
    let run = &runs[0];
    let machine = machine_run(&host.machine(), run);
    let plan = worker::load_plan(&machine).expect("worker plan");
    let ids: Vec<String> = wizard
        .get_steps()
        .iter()
        .map(|s| s.id.to_string())
        .collect();
    let planned: Vec<String> = plan.steps.iter().map(|s| s.id.clone()).collect();
    assert_eq!(ids, planned);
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
    assert!(wizard.get_undo_busy());
    assert!(wizard.get_note().starts_with("Deshaciendo"));
    for _ in 0..2000 {
        if !wizard.get_undo_busy() {
            break;
        }
        h.advance(ui::TICK);
        thread::sleep(ms(5));
    }
    assert!(!wizard.get_undo_busy());
    assert_eq!(host.undo_launches.load(Ordering::SeqCst), 0);
    assert!(
        [undo::NOTHING, undo::NONE].contains(&wizard.get_note().as_str()),
        "{}",
        wizard.get_note()
    );
    wizard.invoke_export_profile();
    assert_eq!(wizard.get_note(), "Llega en una versión posterior.");
}

#[test]
fn a_rejected_uac_prompt_fails_the_worker_steps_only_in_the_window() {
    let h = harness();
    let host = Arc::new(TestHost {
        denied: AtomicBool::new(true),
        ..TestHost::new("denied", vec![])
    });
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &host, &wizard);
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
fn a_rejected_uac_prompt_then_retry_installs_everything() {
    let h = harness();
    let host = Arc::new(TestHost {
        denied: AtomicBool::new(true),
        ..TestHost::new("denied-retry", vec![])
    });
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &host, &wizard);
    assert_eq!(state(&wizard, "install:git"), StepState::Failed);
    host.denied.store(false, Ordering::SeqCst);
    wizard.invoke_retry("git".into());
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
    finish(&h, &host, &wizard);
    assert_eq!(host.launched(), 2);
    assert_eq!(state(&wizard, "install:git"), StepState::Ok);
    assert_eq!(wizard.get_fail_count(), 0, "{:?}", notes(&wizard));
    assert_eq!(wizard.get_done(), wizard.get_steps().row_count() as i32);
}

#[test]
fn retry_relaunches_the_worker_and_waits_for_it() {
    let h = harness();
    let broken = Fake::new().on("install:git", Outcome::failed("sin red"));
    let host = Arc::new(TestHost::new("retry", vec![broken]));
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &host, &wizard);
    assert_eq!(state(&wizard, "install:git"), StepState::Failed);
    assert!(wizard.get_fail_count() >= 1);
    wizard.invoke_retry("git".into());
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
    finish(&h, &host, &wizard);
    assert_eq!(host.launched(), 2);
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
    let (host, run, plan) = rebooted(&h, "resume");
    let error = machine_run(&host.machine(), &run).join("error.txt");
    fs::write(&error, "from an earlier attempt\n").expect("error.txt");
    *host.error_line.lock().expect("error line") = Some("bad\u{1b}[2Jline".into());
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
    finish(&h, &host, &wizard);
    assert!(!wizard.get_reboot_pending());
    assert_eq!(wizard.get_done(), total);
    assert_eq!(wizard.get_fail_count(), 0);
    assert_eq!(host.launched(), 2);
    assert_eq!(host.relaunched(), 1);
    assert_eq!(host.logon(), [true, true, false]);
    assert_eq!(host.runs(), [run]);
    assert_eq!(notes(&wizard), ["bad [2Jline"]);
}

#[test]
fn without_the_resume_task_the_resume_asks_for_admin_again() {
    let h = harness();
    let (host, run, _) = rebooted(&h, "no-task");
    host.no_task.store(true, Ordering::SeqCst);
    let app = open(
        &h,
        &host,
        Options {
            resume: true,
            ..quiet()
        },
    );
    let wizard = app.global::<Wizard>();
    wizard.invoke_resume_now();
    finish(&h, &host, &wizard);
    assert_eq!(wizard.get_fail_count(), 0, "{:?}", notes(&wizard));
    assert_eq!((host.relaunched(), host.launched()), (1, 2));
    assert_eq!(host.runs(), [run]);
    assert!(
        notes(&wizard)
            .iter()
            .any(|n| n.contains("tarea de reanudación")),
        "{:?}",
        notes(&wizard)
    );
}

#[test]
fn a_task_that_starts_but_never_gets_ready_falls_back_to_admin() {
    let h = harness();
    let (host, run, _) = rebooted(&h, "task-dead");
    host.task_dead.store(true, Ordering::SeqCst);
    let app = open(
        &h,
        &host,
        Options {
            resume: true,
            ..quiet()
        },
    );
    let wizard = app.global::<Wizard>();
    wizard.invoke_resume_now();
    finish(&h, &host, &wizard);
    assert_eq!(wizard.get_fail_count(), 0, "{:?}", notes(&wizard));
    assert_eq!((host.relaunched(), host.launched()), (1, 2));
    assert_eq!(host.runs(), [run]);
    assert!(
        notes(&wizard)
            .iter()
            .any(|n| n.contains("tarea de reanudación")),
        "{:?}",
        notes(&wizard)
    );
}

#[test]
fn a_reboot_without_the_installed_copy_says_to_reopen_by_hand() {
    let h = harness();
    let reboot = Fake::new().on("drivers", Outcome::new(StepStatus::RebootNeeded));
    let host = Arc::new(TestHost::new("no-copy", vec![reboot]));
    host.no_installed_copy.store(true, Ordering::SeqCst);
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &host, &wizard);
    assert!(wizard.get_reboot_pending());
    assert!(host.logon().is_empty());
    assert!(
        notes(&wizard).iter().any(|n| n.contains("a mano")),
        "{:?}",
        notes(&wizard)
    );
}

#[test]
fn resume_without_a_pending_run_says_so() {
    let h = harness();
    let host = Arc::new(TestHost::new("resume-none", vec![]));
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
    assert_eq!(host.launched(), 0);
    assert_eq!(host.logon(), [false]);
}

#[test]
fn opening_by_hand_after_the_reboot_offers_the_resume() {
    let h = harness();
    let (host, _, _) = rebooted(&h, "by-hand");
    *host.boot.lock().expect("boot") = "b1".into();
    let same_boot = open(&h, &host, quiet());
    assert_eq!(same_boot.global::<Wizard>().get_screen(), 1);
    drop(same_boot);
    *host.boot.lock().expect("boot") = "b2".into();
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_screen(), ui::RESUME);
    assert!(!wizard.get_resume_failed());
    assert_eq!(host.launched(), 1);
}

#[test]
fn startup_with_nothing_left_does_nothing() {
    let h = harness();
    let host = Arc::new(TestHost::new("startup-done", vec![]));
    let app = install(&h, &host);
    finish(&h, &host, &app.global::<Wizard>());
    drop(app);
    let run = host.runs()[0].clone();
    let path = state_path(&host.machine());
    let mut state = State::from_bytes(&fs::read(&path).expect("state")).expect("state");
    state.pending = Some(Pending {
        run,
        reboot: true,
        boot: "b1".into(),
        temp_exe: None,
    });
    fs::write(&path, state.to_bytes().expect("bytes")).expect("write state");
    *host.boot.lock().expect("boot") = "b2".into();
    let app = open(
        &h,
        &host,
        Options {
            startup: true,
            ..quiet()
        },
    );
    assert_eq!(app.global::<Wizard>().get_screen(), 1);
    assert_eq!(host.launched(), 1);
}

#[test]
fn an_untrusted_machine_folder_is_treated_as_absent() {
    let h = harness();
    let (host, run, _) = rebooted(&h, "untrusted");
    host.untrusted.store(true, Ordering::SeqCst);
    let events = user_run(&host.user_root(), &run).join(USER_EVENTS);
    let before = fs::read(&events).ok();

    let by_hand = open(&h, &host, quiet());
    assert_eq!(by_hand.global::<Wizard>().get_screen(), 1);
    drop(by_hand);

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
    wizard.invoke_resume_now();
    h.advance(ui::TICK);
    assert_eq!(wizard.get_screen(), ui::RESUME);
    wizard.invoke_open_log();
    assert!(host.opened.lock().expect("opened").is_empty());
    assert!(!wizard.get_note().is_empty());
    assert_eq!(host.launched(), 1);
    assert_eq!(fs::read(&events).ok(), before);
}

#[test]
fn a_worker_plan_whose_user_steps_differ_from_the_selection_is_refused() {
    let h = harness();
    let (host, run, plan) = rebooted(&h, "tampered");
    tamper(&host, &run, &plan);
    let before = user_events(&host, &run);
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
    assert!(
        wizard.get_note().contains("no coincide"),
        "{}",
        wizard.get_note()
    );
    assert!(drawn(&h, &wizard), "the reason is not on the resume screen");
    assert_eq!(host.launched(), 1);
    assert_eq!(user_events(&host, &run), before);
    h.click(START_OVER.0, START_OVER.1);
    assert_eq!(wizard.get_screen(), 1);
    assert!(!wizard.get_resume_failed());
    assert!(wizard.get_note().contains("no coincide"));
    assert!(
        drawn(&h, &wizard),
        "the reason is not on the welcome screen"
    );
    assert_eq!(host.launched(), 1);
}

#[test]
fn a_failed_resume_opened_by_hand_goes_to_the_wizard_with_the_reason() {
    let h = harness();
    let (host, run, plan) = rebooted(&h, "hand-failed");
    tamper(&host, &run, &plan);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_screen(), 1);
    assert!(
        wizard.get_note().contains("no coincide"),
        "{}",
        wizard.get_note()
    );
    assert!(
        drawn(&h, &wizard),
        "the reason is not on the welcome screen"
    );
    assert_eq!(host.launched(), 1);
    wizard.invoke_next();
    assert_eq!(wizard.get_note(), "");
}

#[test]
fn resume_is_not_offered_without_the_saved_selection() {
    let h = harness();
    let (host, run, _) = rebooted(&h, "no-selection");
    fs::remove_file(user_run(&host.user_root(), &run).join(SELECTION)).expect("remove selection");
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_screen(), 1);
    assert_eq!(wizard.get_note(), "");
    assert_eq!(host.launched(), 1);
}

#[test]
fn a_second_window_does_not_start_a_second_install() {
    let h = harness();
    let host = Arc::new(TestHost::new("second", vec![]));
    fs::create_dir_all(host.user_root()).expect("user root");
    let held = fs::File::create(host.user_root().join("gui.lock")).expect("lock file");
    held.try_lock().expect("hold the lock");
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_screen(), 1);
    assert!(
        wizard.get_note().contains("ya está abierto"),
        "{}",
        wizard.get_note()
    );
    assert!(drawn(&h, &wizard));
    wizard.invoke_go_to(ui::PREVIEW);
    wizard.invoke_install();
    assert_eq!(wizard.get_screen(), ui::PREVIEW);
    assert!(wizard.get_note().contains("ya está abierto"));
    assert_eq!(host.launched(), 0);
    assert!(host.runs().is_empty());
}

#[test]
fn an_elevated_window_refuses_to_install_or_resume() {
    let h = harness();
    let host = Arc::new(TestHost {
        elevated: true,
        ..TestHost::new("elevated", vec![])
    });
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    let refusal =
        "Abre WinOSRust sin \"Ejecutar como administrador\"; ya pedirá permiso cuando haga falta.";
    assert_eq!(wizard.get_note().as_str(), refusal);
    assert!(!host.user_root().join("gui.lock").exists());
    wizard.invoke_go_to(ui::PREVIEW);
    wizard.invoke_install();
    assert_eq!(wizard.get_screen(), ui::PREVIEW);
    assert_eq!(wizard.get_note().as_str(), refusal);
    wizard.invoke_resume_now();
    assert_eq!(wizard.get_note().as_str(), refusal);
    assert_eq!(host.launched(), 0);
    assert!(host.runs().is_empty());
}

#[test]
#[should_panic(expected = "the watchdog never read the clock")]
fn a_slow_step_after_the_session_ended_fails_at_once() {
    let host = TestHost::new("clock-idle", vec![]);
    host.session_started();
    host.session_ended();
    host.clock.pass(ms(700));
}

#[test]
fn slow_steps_shorter_than_quiet_do_not_trip_the_watchdog() {
    let h = harness();
    let host = Arc::new(TestHost {
        quiet: ms(1500),
        slow: vec![
            ("tweaks", ms(700)),
            ("drivers", ms(700)),
            ("install:git", ms(700)),
        ],
        ..TestHost::new("slow", vec![])
    });
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &host, &wizard);
    assert_eq!(wizard.get_fail_count(), 0, "{:?}", notes(&wizard));
    assert_eq!(wizard.get_done(), wizard.get_steps().row_count() as i32);
    assert!(notes(&wizard).is_empty(), "{:?}", notes(&wizard));
}

#[test]
fn closing_mid_run_asks_first_and_the_install_goes_on() {
    let h = harness();
    let slow = Fake::new().slow("install:git", ms(1500));
    let host = Arc::new(TestHost::new("close", vec![slow]));
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    h.dispatch(WindowEvent::CloseRequested);
    assert!(app.window().is_visible());
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
    assert!(
        wizard.get_note().contains("segundo plano"),
        "{}",
        wizard.get_note()
    );
    h.dispatch(WindowEvent::CloseRequested);
    assert!(!app.window().is_visible());
    let run = host.runs()[0].clone();
    let events = user_run(&host.user_root(), &run).join(USER_EVENTS);
    wait_for("the install did not go on after the window closed", || {
        fs::read_to_string(&events).is_ok_and(|t| t.contains("\"step\":\"summary\""))
    });
}

#[test]
fn a_worker_that_does_not_respond_is_given_up() {
    let h = harness();
    let host = Arc::new(TestHost {
        hang: AtomicBool::new(true),
        quiet: Duration::from_secs(60 * 60),
        ..TestHost::new("hang", vec![])
    });
    host.clock.drift(Duration::from_secs(30 * 60));
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &host, &wizard);
    assert_eq!(state(&wizard, "install:git"), StepState::Failed);
    assert!(
        notes(&wizard).iter().any(|n| n.contains("no dio señales")),
        "{:?}",
        notes(&wizard)
    );
    let written = user_events(&host, &host.runs()[0]);
    assert!(!written.contains("skipped"), "{written}");
    assert!(!written.contains("\"step\":\"summary\""), "{written}");
    assert!(
        user_run(&host.user_root(), &host.runs()[0])
            .join(DETACHED)
            .is_file()
    );
}

#[test]
fn cancel_wait_detaches_and_only_keeps_the_running_step() {
    let h = harness();
    let gate = Gate::new();
    let host = Arc::new(TestHost {
        gate: Some(gate.clone()),
        ..TestHost::new("cancel", vec![])
    });
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    assert!(wizard.get_can_cancel());
    gate.wait_entered();
    let run = host.runs()[0].clone();
    let before = user_events(&host, &run);
    assert!(before.contains("install:norbanner"), "{before}");
    wizard.invoke_cancel_wait();
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    assert!(!wizard.get_can_cancel());
    assert_eq!(host.logon(), [true]);
    assert!(
        notes(&wizard)
            .iter()
            .any(|n| n.contains("Dejaste de esperar") && n.contains("segundo plano")),
        "{:?}",
        notes(&wizard)
    );
    wizard.invoke_retry("git".into());
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    assert!(
        wizard.get_note().contains("segundo plano"),
        "{}",
        wizard.get_note()
    );
    let selection = fs::read(user_run(&host.user_root(), &run).join(SELECTION)).expect("selection");
    assert!(
        Selection::from_bytes(&selection)
            .expect("parse")
            .retry
            .is_empty()
    );
    wizard.set_note(Default::default());
    h.dispatch(WindowEvent::CloseRequested);
    assert!(app.window().is_visible());
    assert!(
        wizard.get_note().contains("segundo plano"),
        "{}",
        wizard.get_note()
    );
    assert!(user_run(&host.user_root(), &run).join(DETACHED).is_file());
    gate.open();
    host.wait_sessions();
    let after = user_events(&host, &run);
    let added = after.strip_prefix(before.as_str()).expect("only appended");
    assert_eq!(added.lines().count(), 1, "{added}");
    assert!(
        added.contains("\"step\":\"install:norbanner\"") && added.contains("\"status\":\"ok\""),
        "{added}"
    );
}

#[test]
fn retry_while_the_previous_worker_still_runs_writes_nothing() {
    let h = harness();
    let gate = Gate::new();
    let host = Arc::new(TestHost {
        held: Mutex::new(Some(("install:git", gate.clone()))),
        ..TestHost::new("retry-busy", vec![])
    });
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    let run = host.runs()[0].clone();
    gate.wait_entered();
    wizard.invoke_cancel_wait();
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    let before = user_events(&host, &run);
    host.wait_sessions();
    h.advance(ui::TICK);
    wizard.invoke_retry("git".into());
    assert_eq!(wizard.get_screen(), ui::PROGRESS, "{}", wizard.get_note());
    finish(&h, &host, &wizard);
    assert_eq!(host.launched(), 2);
    assert_eq!(user_events(&host, &run), before);
    assert!(
        notes(&wizard)
            .iter()
            .any(|n| n.contains("La instalación anterior sigue en marcha en segundo plano")),
        "{:?}",
        notes(&wizard)
    );
    assert!(
        notes(&wizard).iter().all(|n| !n.contains("another worker")),
        "{:?}",
        notes(&wizard)
    );
    gate.open();
}

#[test]
fn a_denied_retry_while_the_previous_worker_still_runs_writes_nothing() {
    let h = harness();
    let gate = Gate::new();
    let host = Arc::new(TestHost {
        held: Mutex::new(Some(("install:git", gate.clone()))),
        ..TestHost::new("retry-denied", vec![])
    });
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    let run = host.runs()[0].clone();
    gate.wait_entered();
    wizard.invoke_cancel_wait();
    let before = user_events(&host, &run);
    host.denied.store(true, Ordering::SeqCst);
    host.wait_sessions();
    h.advance(ui::TICK);
    wizard.invoke_retry("git".into());
    assert_eq!(wizard.get_screen(), ui::PROGRESS, "{}", wizard.get_note());
    finish(&h, &host, &wizard);
    assert_eq!(host.launched(), 2);
    assert_eq!(user_events(&host, &run), before);
    assert!(
        notes(&wizard)
            .iter()
            .any(|n| n.contains("Sin permiso de administrador")),
        "{:?}",
        notes(&wizard)
    );
    gate.open();
}

#[test]
fn a_retry_clears_the_detached_marker_before_it_launches() {
    let h = harness();
    let host = Arc::new(TestHost {
        hang: AtomicBool::new(true),
        ..TestHost::new("reattach", vec![])
    });
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    host.wait_decided(1);
    wizard.invoke_cancel_wait();
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    let run = host.runs()[0].clone();
    let marker = user_run(&host.user_root(), &run).join(DETACHED);
    assert!(marker.is_file());
    host.hang.store(false, Ordering::SeqCst);
    host.wait_sessions();
    h.advance(ui::TICK);
    wizard.invoke_retry("git".into());
    assert_eq!(wizard.get_screen(), ui::PROGRESS, "{}", wizard.get_note());
    finish(&h, &host, &wizard);
    assert_eq!(wizard.get_fail_count(), 0, "{:?}", notes(&wizard));
    assert!(!marker.exists());
}

#[test]
fn the_window_lock_is_checked_again_on_install() {
    let h = harness();
    let host = Arc::new(TestHost::new("lock-again", vec![]));
    fs::create_dir_all(host.user_root()).expect("user root");
    let held = fs::File::create(host.user_root().join("gui.lock")).expect("lock file");
    held.try_lock().expect("hold the lock");
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert!(wizard.get_note().contains("ya está abierto"));
    drop(held);
    wizard.invoke_go_to(ui::PREVIEW);
    wizard.invoke_install();
    assert_eq!(wizard.get_screen(), ui::PROGRESS, "{}", wizard.get_note());
    finish(&h, &host, &wizard);
    assert_eq!(wizard.get_fail_count(), 0);
}

#[test]
fn a_window_lock_that_cannot_be_checked_is_shown() {
    let h = harness();
    let host = Arc::new(TestHost::new("lock-broken", vec![]));
    fs::create_dir_all(host.user_root().join("gui.lock")).expect("a folder in the way");
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert!(
        wizard.get_note().contains("No se pudo comprobar"),
        "{}",
        wizard.get_note()
    );
    assert!(drawn(&h, &wizard));
    wizard.invoke_go_to(ui::PREVIEW);
    wizard.invoke_install();
    assert_eq!(wizard.get_screen(), ui::PREVIEW);
    assert!(wizard.get_note().contains("No se pudo comprobar"));
    assert_eq!(host.launched(), 0);
}

#[test]
fn a_crashed_session_ends_on_the_summary() {
    let h = harness();
    let host = Arc::new(TestHost {
        user: Mutex::new(Some(Fake::new().crash_on("summary"))),
        ..TestHost::new("crash", vec![])
    });
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &host, &wizard);
    assert!(
        notes(&wizard).iter().any(|n| n.contains("se detuvo")),
        "{:?}",
        notes(&wizard)
    );
}

#[test]
fn read_errors_show_in_the_notes() {
    let h = harness();
    let host = Arc::new(TestHost {
        hang: AtomicBool::new(true),
        quiet: ms(300),
        ..TestHost::new("unreadable", vec![])
    });
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    let run = host.runs()[0].clone();
    let dir = machine_run(&host.machine(), &run);
    fs::create_dir_all(&dir).expect("machine run");
    fs::write(dir.join(WORKER_EVENTS), "garbage\n").expect("garbage");
    host.clock.drift(ms(100));
    finish(&h, &host, &wizard);
    assert!(
        notes(&wizard)
            .iter()
            .any(|n| n.starts_with("No se pudo leer el registro")),
        "{:?}",
        notes(&wizard)
    );
}
