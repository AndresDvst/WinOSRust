use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, PlatformError, Timer, VecModel};

use crate::sys::fake;
use crate::{AppWindow, Appx, Status, Theme, Wizard};

pub const LAST_SCREEN: i32 = 3;
pub const SPLASH: Duration = Duration::from_millis(2000);
const SPLASH_START: Duration = Duration::from_millis(30);

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub startup: bool,
    pub reduce_motion: bool,
}

impl Options {
    pub fn from_args<I: IntoIterator<Item = String>>(args: I) -> Self {
        Self {
            startup: args.into_iter().any(|a| a == "--startup"),
            reduce_motion: false,
        }
    }
}

pub fn build(options: Options) -> Result<AppWindow, PlatformError> {
    let app = AppWindow::new()?;
    app.global::<Theme>()
        .set_reduce_motion(options.reduce_motion);

    let wizard = app.global::<Wizard>();
    wizard.set_startup(options.startup);

    let checks = fake::checks();
    let notices = checks.iter().filter(|c| c.status != Status::Ok).count();
    wizard.set_notices(notices as i32);
    wizard.set_checks(ModelRc::new(VecModel::from(checks)));
    wizard.set_levels(ModelRc::new(VecModel::from(fake::levels())));

    let appx = Rc::new(VecModel::from(fake::appx()));
    wizard.set_appx(ModelRc::from(appx.clone()));
    wizard.set_appx_checked(checked(&appx));

    let weak = app.as_weak();
    wizard.on_next(move || go(&weak, 1));
    let weak = app.as_weak();
    wizard.on_back(move || go(&weak, -1));
    wizard.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
    wizard.on_never_show(|| {
        let _ = slint::quit_event_loop();
    });

    let weak = app.as_weak();
    let model = appx.clone();
    wizard.on_appx_toggled(move |index| {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        if let Some(mut row) = model.row_data(index) {
            row.checked = !row.checked;
            model.set_row_data(index, row);
        }
        sync_count(&weak, &model);
    });
    let weak = app.as_weak();
    wizard.on_appx_set_all(move |on| {
        for index in 0..appx.row_count() {
            if let Some(mut row) = appx.row_data(index) {
                row.checked = on;
                appx.set_row_data(index, row);
            }
        }
        sync_count(&weak, &appx);
    });

    let weak = app.as_weak();
    Timer::single_shot(SPLASH_START, move || {
        if let Some(app) = weak.upgrade() {
            app.global::<Wizard>().set_splash_started(true);
        }
    });
    let weak = app.as_weak();
    Timer::single_shot(SPLASH, move || {
        if let Some(app) = weak.upgrade() {
            let wizard = app.global::<Wizard>();
            if wizard.get_screen() == 0 {
                wizard.set_screen(1);
            }
        }
    });

    Ok(app)
}

pub fn run(options: Options) -> Result<(), PlatformError> {
    build(options)?.run()
}

fn checked(model: &VecModel<Appx>) -> i32 {
    model.iter().filter(|a| a.checked).count() as i32
}

fn sync_count(weak: &slint::Weak<AppWindow>, model: &VecModel<Appx>) {
    if let Some(app) = weak.upgrade() {
        app.global::<Wizard>().set_appx_checked(checked(model));
    }
}

fn go(weak: &slint::Weak<AppWindow>, delta: i32) {
    if let Some(app) = weak.upgrade() {
        let wizard = app.global::<Wizard>();
        let target = (wizard.get_screen() + delta).clamp(1, LAST_SCREEN);
        wizard.set_scroll(0.0);
        wizard.set_screen(target);
    }
}
