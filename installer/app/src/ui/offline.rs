#[cfg(not(windows))]
pub use fake::*;
#[cfg(windows)]
pub use none::*;

#[cfg(not(windows))]
mod fake {
    use std::rc::Rc;

    use slint::{ComponentHandle, VecModel};

    use super::super::{
        RESUME, RESUME_WAIT, Run, SUMMARY, Shared, preview, show, start_countdown, start_ticking,
    };
    use crate::choices::Choices;
    use crate::progress::Board;
    use crate::sys::fake::Executor;
    use crate::{AppWindow, Appx, Wizard};

    pub fn start(app: &AppWindow, choices: &Choices, run: &Shared) -> bool {
        let mut run = run.borrow_mut();
        let Some(plan) = run.plan.clone() else {
            return false;
        };
        let board = Board::new(&plan, choices.step_rows(&plan));
        app.global::<Wizard>().set_steps(board.model());
        run.board = Some(board);
        run.executor = Some(Executor::new(&plan));
        show(app, &run);
        true
    }

    pub fn tick(app: &AppWindow, run: &Shared) {
        let mut run = run.borrow_mut();
        let Some(executor) = run.executor.as_mut() else {
            return;
        };
        let running = executor.tick();
        show(app, &run);
        if !running {
            run.ticker.stop();
            let wizard = app.global::<Wizard>();
            wizard.set_scroll(0.0);
            wizard.set_screen(SUMMARY);
        }
    }

    pub fn resume(app: &AppWindow, choices: &Choices, run: &Shared, appx: &VecModel<Appx>) {
        preview(app, choices, run, appx);
        let wizard = app.global::<Wizard>();
        wizard.set_screen(RESUME);
        if !start(app, choices, run) {
            wizard.set_resume_failed(true);
            return;
        }
        {
            let mut shared = run.borrow_mut();
            if let Some(executor) = shared.executor.as_mut() {
                while executor.tick() {}
                executor.reboot();
            }
            show(app, &shared);
        }
        wizard.set_countdown(RESUME_WAIT);
        start_countdown(app, &Rc::downgrade(run));
    }

    pub fn resume_now(app: &AppWindow, run: &Shared) {
        if run.borrow().executor.is_some() {
            run.borrow().clock.stop();
            start_ticking(app, run);
        }
    }

    pub fn show_board(app: &AppWindow, run: &Run) {
        if let (Some(board), Some(executor)) = (&run.board, &run.executor) {
            let (user, worker) = executor.files();
            board.show(app, &user, &worker, &executor.boot());
        }
    }

    pub fn install(app: &AppWindow, choices: &Choices, run: &Shared) {
        if start(app, choices, run) {
            start_ticking(app, run);
        }
    }

    pub fn retry(app: &AppWindow, shared: &Shared, item: &str) {
        let retried = {
            let mut run = shared.borrow_mut();
            let retried = run
                .executor
                .as_mut()
                .is_some_and(|executor| executor.retry(item));
            show(app, &run);
            retried
        };
        if retried {
            start_ticking(app, shared);
        }
    }
}

#[cfg(windows)]
mod none {
    use slint::VecModel;

    use super::super::{Run, Shared};
    use crate::choices::Choices;
    use crate::{AppWindow, Appx};

    pub fn show_board(_: &AppWindow, _: &Run) {}

    pub fn tick(_: &AppWindow, _: &Shared) {}

    pub fn resume(_: &AppWindow, _: &Choices, _: &Shared, _: &VecModel<Appx>) {}

    pub fn resume_now(_: &AppWindow, _: &Shared) {}

    pub fn install(_: &AppWindow, _: &Choices, _: &Shared) {}

    pub fn retry(_: &AppWindow, _: &Shared, _: &str) {}
}
