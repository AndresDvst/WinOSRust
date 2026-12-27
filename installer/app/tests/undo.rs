mod common;
mod live_host;

use std::fs;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use slint::{ComponentHandle, Model};
use winosrust_app::live::{Host, resumable};
use winosrust_app::ui::{self, Options};
use winosrust_app::undo;
use winosrust_app::{AppWindow, Wizard};
use winosrust_core::plan::Process;
use winosrust_core::state::{UndoEntry, UndoRecord};
use winosrust_worker::files::record_path;

use common::*;
use live_host::*;

fn tweaks(step: &str, id: &str) -> UndoEntry {
    UndoEntry::Tweaks {
        run: "r1".into(),
        step: step.into(),
        ids: vec![id.into()],
        winutil: "26.12.13".into(),
        undoable: true,
    }
}

fn recorded(name: &str) -> Arc<TestHost> {
    let host = Arc::new(TestHost::new(name, vec![]));
    write_record(&host);
    host
}

fn write_record(host: &TestHost) {
    let mut record = UndoRecord::new();
    record.push(Process::Worker, tweaks("tweaks:machine", "WPFTweaksTele"));
    record.push(Process::User, tweaks("tweaks:user", "WPFTweaksDarkMode"));
    record.push(
        Process::Worker,
        UndoEntry::Appx {
            run: "r1".into(),
            step: "appx".into(),
            names: vec!["Microsoft.BingNews".into()],
            undoable: false,
        },
    );
    record.sign(0, SID);
    let path = record_path(&host.machine());
    fs::create_dir_all(path.parent().expect("undo dir")).expect("undo dir");
    fs::write(&path, record.to_bytes().expect("record")).expect("record");
}

fn texts(model: slint::ModelRc<slint::SharedString>) -> Vec<String> {
    model.iter().map(|s| s.to_string()).collect()
}

fn undo_mode(h: &Harness, host: &Arc<TestHost>) -> AppWindow {
    open(
        h,
        host,
        Options {
            undo: true,
            ..quiet()
        },
    )
}

fn settle(h: &Harness, host: &TestHost, wizard: &Wizard) {
    host.wait_sessions();
    h.advance(ui::TICK);
    assert!(!wizard.get_undo_busy(), "undo never finished");
}

#[test]
fn the_undo_mode_opens_the_dialog_with_what_will_and_will_not_be_undone() {
    let h = harness();
    let host = recorded("undo-dialog");
    let app = undo_mode(&h, &host);
    let wizard = app.global::<Wizard>();
    assert!(wizard.get_undo_open());
    let lines = texts(wizard.get_undo_lines());
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("WPFTweaksTele")));
    assert!(lines.iter().any(|l| l.contains("WPFTweaksDarkMode")));
    let cannot = texts(wizard.get_undo_cannot());
    assert_eq!(cannot.len(), 1, "{cannot:?}");
    assert!(cannot[0].contains("quitadas: Noticias") && cannot[0].contains("Store"));
    assert!(host.reverted.lock().expect("reverted").is_empty());
    assert_eq!(host.undo_launches.load(Ordering::SeqCst), 0);
}

#[test]
fn confirming_runs_the_user_pass_then_the_admin_pass_and_clears_the_record() {
    let h = harness();
    let host = recorded("undo-run");
    let app = undo_mode(&h, &host);
    let wizard = app.global::<Wizard>();
    wizard.invoke_undo();
    settle(&h, &host, &wizard);
    let seen = host.reverted.lock().expect("reverted").clone();
    assert_eq!(
        seen,
        vec![
            (Process::User, tweaks("tweaks:user", "WPFTweaksDarkMode")),
            (Process::Worker, tweaks("tweaks:machine", "WPFTweaksTele")),
        ]
    );
    assert_eq!(host.undo_launches.load(Ordering::SeqCst), 1);
    let notes = texts(wizard.get_worker_notes());
    assert!(
        notes.last().is_some_and(|n| n.contains("2 de 2")),
        "{notes:?}"
    );
    assert!(undo::preview(&*host).is_ok_and(|plan| plan.steps.is_empty()));
}

#[test]
fn a_denied_prompt_keeps_the_admin_part_for_later() {
    let h = harness();
    let host = recorded("undo-denied");
    host.denied.store(true, Ordering::SeqCst);
    let app = undo_mode(&h, &host);
    let wizard = app.global::<Wizard>();
    wizard.invoke_undo();
    settle(&h, &host, &wizard);
    let notes = texts(wizard.get_worker_notes());
    assert!(notes.iter().any(|n| n == undo::DENIED), "{notes:?}");
    let plan = undo::preview(&*host).expect("plan");
    assert!(
        plan.steps
            .contains(&tweaks("tweaks:machine", "WPFTweaksTele"))
    );
}

#[test]
fn a_second_admin_pass_that_fails_the_same_way_is_still_reported() {
    let h = harness();
    let host = recorded("undo-again");
    host.undo_fails.store(true, Ordering::SeqCst);
    let app = undo_mode(&h, &host);
    let wizard = app.global::<Wizard>();
    for round in 1..=2 {
        wizard.invoke_undo();
        settle(&h, &host, &wizard);
        let notes = texts(wizard.get_worker_notes());
        assert!(
            notes.iter().all(|n| n != undo::NO_RESULT),
            "round {round}: {notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|n| n.contains("WPFTweaksTele") && n.contains("no se pudo")),
            "round {round}: {notes:?}"
        );
    }
    assert_eq!(host.undo_launches.load(Ordering::SeqCst), 2);
}

#[test]
fn what_another_account_did_is_listed_and_never_replayed() {
    let h = harness();
    let host = recorded("undo-foreign");
    let path = record_path(&host.machine());
    let mut record = UndoRecord::from_bytes(&fs::read(&path).expect("record")).expect("record");
    let start = record.recorded().len();
    let theirs = tweaks("tweaks:user", "WPFTweaksTheirs");
    record.push(Process::User, theirs.clone());
    record.sign(start, "S-1-5-21-2000");
    fs::write(&path, record.to_bytes().expect("record")).expect("record");
    let app = undo_mode(&h, &host);
    let wizard = app.global::<Wizard>();
    let cannot = texts(wizard.get_undo_cannot());
    assert!(
        cannot
            .iter()
            .any(|l| l.contains("WPFTweaksTheirs") && l.contains("otra cuenta")),
        "{cannot:?}"
    );
    wizard.invoke_undo();
    settle(&h, &host, &wizard);
    let seen = host.reverted.lock().expect("reverted").clone();
    assert!(seen.iter().all(|(_, e)| *e != theirs), "{seen:?}");
    let left = UndoRecord::from_bytes(&fs::read(&path).expect("kept")).expect("record");
    assert!(left.entries().contains(&theirs));
}

#[test]
fn the_undo_flag_starts_the_wizard_in_undo_mode() {
    let options = Options::from_args(["--undo"].map(Into::into)).expect("undo");
    assert!(options.undo);
}

#[test]
fn undo_waits_for_a_running_install() {
    let h = harness();
    let gate = Gate::new();
    let host = Arc::new(TestHost {
        gate: Some(gate.clone()),
        ..TestHost::new("undo-while-installing", vec![])
    });
    write_record(&host);
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    gate.wait_entered();
    wizard.invoke_undo();
    assert!(!wizard.get_undo_busy());
    assert_eq!(wizard.get_note(), undo::INSTALLING);
    gate.open();
    finish(&h, &host, &wizard);
    assert_eq!(host.undo_launches.load(Ordering::SeqCst), 0);
    assert!(host.reverted.lock().expect("reverted").is_empty());
}

#[test]
fn retry_and_resume_wait_for_a_running_undo() {
    let h = harness();
    let gate = Gate::new();
    let host = Arc::new(TestHost {
        undo_gate: Some(gate.clone()),
        ..TestHost::new("install-while-undoing", vec![])
    });
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &host, &wizard);
    write_record(&host);
    let launches = host.launches.load(Ordering::SeqCst);
    wizard.invoke_undo();
    gate.wait_entered();
    wizard.invoke_retry("".into());
    assert_eq!(wizard.get_note(), undo::UNDOING_NOW);
    wizard.invoke_resume_now();
    assert_eq!(wizard.get_note(), undo::UNDOING_NOW);
    assert_eq!(host.launches.load(Ordering::SeqCst), launches);
    gate.open();
    settle(&h, &host, &wizard);
}

#[test]
fn a_crash_while_undoing_frees_the_dialog() {
    let h = harness();
    let host = recorded("undo-crash");
    host.undo_panics.store(true, Ordering::SeqCst);
    let app = undo_mode(&h, &host);
    let wizard = app.global::<Wizard>();
    wizard.invoke_undo();
    settle(&h, &host, &wizard);
    assert_eq!(wizard.get_note(), undo::CRASHED);
}

#[test]
fn undoing_leaves_nothing_to_resume() {
    let h = harness();
    let (host, run, plan) = rebooted(&h, "undo-pending");
    assert_eq!(resumable(&*host, &|_| Some(plan.clone())), Some(run));
    write_record(&host);
    let app = undo_mode(&h, &host);
    let wizard = app.global::<Wizard>();
    wizard.invoke_undo();
    settle(&h, &host, &wizard);
    assert_eq!(resumable(&*host, &|_| Some(plan.clone())), None);
}

#[test]
fn what_was_left_as_it_is_shows_in_the_summary() {
    let h = harness();
    let host = recorded("undo-left");
    let left = format!("settings.ini cambió después de instalar; {}.", undo::LEFT);
    *host.undo_note.lock().expect("note") = Some(left.clone());
    let app = undo_mode(&h, &host);
    let wizard = app.global::<Wizard>();
    wizard.invoke_undo();
    settle(&h, &host, &wizard);
    let notes = texts(wizard.get_worker_notes());
    assert!(
        notes
            .iter()
            .any(|n| n.contains(&left) && n.contains("WPFTweaksDarkMode")),
        "{notes:?}"
    );
}
