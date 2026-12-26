use std::panic::{self, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use slint::{ComponentHandle, TimerMode};

use super::{LATER, Shared, TICK, note, strings};
use crate::live::Ended;
use crate::undo;
use crate::{AppWindow, Wizard};

pub const UNDOING: &str =
    "Deshaciendo los cambios. Primero lo de tu cuenta; después se pide permiso para lo del equipo.";

pub fn prepare(app: &AppWindow, shared: &Shared) {
    let wizard = app.global::<Wizard>();
    let host = shared.borrow().host.clone();
    let (lines, cannot) = match host.as_deref().map(undo::preview) {
        Some(Ok(plan)) => (
            plan.steps.iter().map(undo::describe).collect(),
            plan.cannot.iter().map(undo::cannot).collect(),
        ),
        Some(Err(text)) => {
            note(app, &text);
            (Vec::new(), Vec::new())
        }
        None => (Vec::new(), Vec::new()),
    };
    wizard.set_undo_lines(strings(&lines));
    wizard.set_undo_cannot(strings(&cannot));
}

pub fn start(app: &AppWindow, shared: &Shared) {
    let wizard = app.global::<Wizard>();
    let (host, blocked) = {
        let run = shared.borrow();
        (run.host.clone(), run.blocked)
    };
    if let Some(reason) = blocked {
        note(app, reason);
        return;
    }
    let Some(host) = host else {
        note(app, LATER);
        return;
    };
    if wizard.get_undo_busy() {
        return;
    }
    if shared.borrow().live.as_ref().is_some_and(|l| l.active()) {
        note(app, undo::INSTALLING);
        return;
    }
    wizard.set_undo_busy(true);
    note(app, UNDOING);
    let done: Arc<Mutex<Option<Vec<String>>>> = Arc::default();
    let out = done.clone();
    host.session_started();
    let ended = Ended(host.clone());
    thread::spawn(move || {
        let _ended = ended;
        let lines = panic::catch_unwind(AssertUnwindSafe(|| undo::run(&*host)))
            .unwrap_or_else(|_| vec![undo::CRASHED.to_owned()]);
        *out.lock().unwrap_or_else(PoisonError::into_inner) = Some(lines);
    });
    let weak = app.as_weak();
    let clock = Rc::downgrade(shared);
    shared
        .borrow()
        .undoing
        .start(TimerMode::Repeated, TICK, move || {
            let Some(lines) = done.lock().unwrap_or_else(PoisonError::into_inner).take() else {
                return;
            };
            if let Some(run) = clock.upgrade() {
                run.borrow().undoing.stop();
            }
            if let Some(app) = weak.upgrade() {
                let wizard = app.global::<Wizard>();
                wizard.set_undo_busy(false);
                wizard.set_worker_notes(strings(&lines));
                note(&app, lines.last().map_or("", String::as_str));
            }
        });
}
