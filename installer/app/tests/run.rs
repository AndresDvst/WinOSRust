mod common;

use std::collections::BTreeSet;

use slint::{ComponentHandle, Model};
use winosrust_app::choices::Choices;
use winosrust_app::progress::Board;
use winosrust_app::sys::fake::{self, Executor};
use winosrust_app::{AppWindow, StepState, Wizard};
use winosrust_core::plan::{Plan, Process, Step, StepAction};
use winosrust_core::rules::TweakLevel;
use winosrust_core::run::{Event, Log, StepStatus};
use winosrust_core::tweaks::{TweakLevels, Undo};

use common::*;

fn plan(app: &AppWindow) -> (Choices, Plan) {
    let choices = Choices::new(app);
    let plan = choices
        .preview(app, Some(TweakLevel::Medio), BTreeSet::new())
        .expect("plan");
    (choices, plan)
}

#[test]
fn a_failed_step_without_an_item_can_be_retried() {
    let h = harness();
    let app = h.open(quiet());
    let (_, plan) = plan(&app);
    let mut run = Executor::failing(&plan, &["restore"]);
    while run.tick() {}
    assert_eq!(run.log().status("restore"), Some(StepStatus::Failed));
    let after: Vec<&str> = plan
        .steps
        .iter()
        .filter(|s| s.deps.iter().any(|d| d == "restore"))
        .map(|s| s.id.as_str())
        .collect();
    assert!(!after.is_empty());
    for id in &after {
        assert_eq!(run.log().status(id), Some(StepStatus::Skipped), "{id}");
    }
    assert!(!run.retry("glint"));
    assert!(run.retry(""));
    assert_eq!(run.log().status("restore"), None);
    for id in &after {
        assert_eq!(run.log().status(id), None, "{id}");
    }
    while run.tick() {}
    assert_eq!(run.log().status("restore"), Some(StepStatus::Ok));
    for id in &after {
        assert_ne!(run.log().status(id), Some(StepStatus::Skipped), "{id}");
    }
}

#[test]
fn the_board_reads_rows_and_counters_from_any_log() {
    let h = harness();
    let app = h.open(quiet());
    let (choices, plan) = plan(&app);
    let board = Board::new(&plan, choices.step_rows(&plan));
    let mut run = Executor::new(&plan);
    while run.tick() {}
    let (mut user, worker) = run.files();
    let log = Log::from_files(&plan, &user, &worker);
    let mut forged = worker
        .iter()
        .rfind(|e| e.status == StepStatus::Ok)
        .cloned()
        .expect("an ok worker step");
    forged.status = StepStatus::Failed;
    user.push(forged);
    board.show(&app, &user, &worker, &run.boot());
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_done() as usize, log.progress(&plan).0);
    assert!(log.reboot_pending(&run.boot()));
    assert!(wizard.get_done() > 0);
    assert!(wizard.get_reboot_pending());
    assert_eq!(wizard.get_fail_count(), 1);
    assert_eq!(wizard.get_current().id, "");

    assert_eq!(wizard.get_reboot_count(), 1);

    run.reboot();
    board.show(&app, &user, &worker, &run.boot());
    assert!(!wizard.get_reboot_pending());
    assert_eq!(wizard.get_reboot_count(), 0);
}

#[test]
fn a_skipped_step_names_the_kind_and_name_of_what_it_waited_for() {
    let h = harness();
    let app = h.open(quiet());
    let (choices, plan) = plan(&app);
    let board = Board::new(&plan, choices.step_rows(&plan));
    let mut run = Executor::failing(&plan, &["restore"]);
    while run.tick() {}
    let (user, worker) = run.files();
    board.show(&app, &user, &worker, &run.boot());
    let rows = board.model();
    let skipped: Vec<_> = rows
        .iter()
        .filter(|r| r.state == StepState::Skipped)
        .collect();
    assert!(!skipped.is_empty());
    for row in &skipped {
        let waited = if row.id == "tweaks-user" {
            "tweaks"
        } else {
            "restore"
        };
        assert_eq!(row.because_kind, waited, "{}", row.id);
        assert_ne!(row.because, waited, "{}", row.id);
    }
    let restore = rows
        .iter()
        .find(|r| r.id == "restore")
        .expect("restore row");
    assert_eq!(restore.state, StepState::Failed);
    assert_eq!(restore.detail, "El paso terminó con el código 1.");
}

#[test]
fn an_appx_row_shows_what_the_worker_found_in_every_state() {
    let h = harness();
    let app = h.open(quiet());
    let choices = Choices::new(&app);
    let plan = Plan {
        steps: vec![Step {
            id: "appx-remove".into(),
            phase: 2,
            process: Process::Worker,
            action: StepAction::AppxRemove(vec!["Microsoft.BingNews".into()]),
            deps: vec![],
        }],
        ..Plan::default()
    };
    let board = Board::new(&plan, choices.step_rows(&plan));
    for (status, last) in [
        (StepStatus::AlreadyDone, "No estaban: Noticias."),
        (StepStatus::Ok, "Quitadas: Noticias."),
        (StepStatus::Failed, "No se pudo quitar Noticias (x)."),
    ] {
        let event = Event {
            t: 0,
            boot: String::new(),
            step: "appx-remove".into(),
            status,
            code: None,
            ms: 0,
            tail: vec!["PowerShell".into(), last.into()],
            undo: Vec::new(),
        };
        board.show(&app, &[], &[event], "");
        let row = board.model().row_data(0).expect("appx row");
        assert_eq!(row.kind, "appx");
        assert_eq!(row.detail, last, "{status:?}");
    }
}

#[test]
fn the_level_screen_marks_every_tweak_that_cannot_be_undone() {
    let levels = TweakLevels::embedded();
    let shown = fake::levels();
    for (index, level) in [
        (1, TweakLevel::Basico),
        (2, TweakLevel::Medio),
        (3, TweakLevel::Extremo),
    ] {
        let want = levels
            .tweak
            .iter()
            .filter(|t| t.level == level && t.undo == Undo::No)
            .count();
        let marked = shown[index]
            .notes
            .iter()
            .filter(|n| n.as_str() == "Sin deshacer")
            .count();
        assert_eq!(marked, want, "{level:?}");
    }
}
