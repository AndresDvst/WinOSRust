mod common;
mod live_host;

use std::fs;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use slint::{ComponentHandle, Model};
use winosrust_app::live::Host;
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
    host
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

fn settle(h: &Harness, wizard: &Wizard) {
    for _ in 0..2000 {
        h.advance(ui::TICK);
        if !wizard.get_undo_busy() {
            return;
        }
        std::thread::sleep(ms(5));
    }
    panic!("undo never finished");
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
    assert!(cannot[0].contains("Microsoft.BingNews") && cannot[0].contains("Store"));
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
    settle(&h, &wizard);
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
    settle(&h, &wizard);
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
        settle(&h, &wizard);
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
    settle(&h, &wizard);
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
