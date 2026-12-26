use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::rc::{Rc, Weak};
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, PlatformError, Timer, TimerMode, VecModel};
use winosrust_core::cli::{self, Command};
use winosrust_core::plan::Plan;
use winosrust_core::rules::TweakLevel;

use crate::choices::Choices;
use crate::progress::Progress;
use crate::sys::fake;
use crate::{AppWindow, Appx, Status, Theme, Wizard};

pub const QUESTIONS: i32 = 8;
pub const PREVIEW: i32 = 9;
pub const PROGRESS: i32 = 10;
pub const SUMMARY: i32 = 11;
pub const RESUME: i32 = 12;
pub const LAST_SCREEN: i32 = SUMMARY;
pub const SPLASH: Duration = Duration::from_millis(2000);
pub const TICK: Duration = Duration::from_millis(300);
pub const RESUME_WAIT: i32 = 10;
const SPLASH_START: Duration = Duration::from_millis(30);
const RESUMED_THROUGH: u8 = 6;

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub startup: bool,
    pub reduce_motion: bool,
    pub resume: bool,
}

impl Options {
    pub fn from_args<I: IntoIterator<Item = OsString>>(args: I) -> Result<Self, String> {
        let wizard = Self::default();
        match cli::parse(args).map_err(|e| e.to_string())? {
            Command::Wizard | Command::Once => Ok(wizard),
            Command::Startup => Ok(Self {
                startup: true,
                ..wizard
            }),
            Command::Resume => Ok(Self {
                resume: true,
                ..wizard
            }),
            other => Err(format!("{other:?} is not handled by this build yet")),
        }
    }
}

#[derive(Default)]
struct Run {
    plan: Option<Plan>,
    progress: Option<Progress>,
    ticker: Timer,
    clock: Timer,
}

type Shared = Rc<RefCell<Run>>;

pub fn build(options: Options) -> Result<AppWindow, PlatformError> {
    let app = AppWindow::new()?;
    app.global::<Theme>()
        .set_reduce_motion(options.reduce_motion);

    let wizard = app.global::<Wizard>();
    wizard.set_startup(options.startup);
    wizard.set_version(env!("CARGO_PKG_VERSION").into());

    let checks = fake::checks();
    let notices = checks.iter().filter(|c| c.status != Status::Ok).count();
    wizard.set_notices(notices as i32);
    wizard.set_checks(ModelRc::new(VecModel::from(checks)));
    wizard.set_levels(ModelRc::new(VecModel::from(fake::levels())));

    let appx = Rc::new(VecModel::from(fake::appx()));
    wizard.set_appx(ModelRc::from(appx.clone()));
    wizard.set_appx_checked(checked(&appx));

    let choices = Rc::new(RefCell::new(Choices::new(&app)));
    wire(&app, &choices);
    let run: Shared = Rc::default();
    wire_run(&app, &choices, &run, &appx);

    let nav = {
        let weak = app.as_weak();
        let choices = choices.clone();
        let run = run.clone();
        let appx = appx.clone();
        Rc::new(move |target: Target| {
            if let Some(app) = weak.upgrade() {
                go(&app, &choices.borrow(), &run, &appx, target);
            }
        })
    };
    let n = nav.clone();
    wizard.on_next(move || n(Target::Step(1)));
    let n = nav.clone();
    wizard.on_back(move || n(Target::Step(-1)));
    let n = nav.clone();
    wizard.on_go_to(move |screen| n(Target::Screen(screen)));
    let weak = app.as_weak();
    wizard.on_about(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<Wizard>().set_about_open(true);
        }
    });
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
    let all = appx.clone();
    wizard.on_appx_set_all(move |on| {
        for index in 0..all.row_count() {
            if let Some(mut row) = all.row_data(index) {
                row.checked = on;
                all.set_row_data(index, row);
            }
        }
        sync_count(&weak, &all);
    });

    let weak = app.as_weak();
    Timer::single_shot(SPLASH_START, move || {
        if let Some(app) = weak.upgrade() {
            app.global::<Wizard>().set_splash_started(true);
        }
    });
    if options.resume {
        prepare_resume(&app, &choices.borrow(), &run, &appx);
    }
    let weak = app.as_weak();
    let resume = options.resume;
    let later = Rc::downgrade(&run);
    Timer::single_shot(SPLASH, move || {
        if let Some(app) = weak.upgrade() {
            let wizard = app.global::<Wizard>();
            if wizard.get_screen() != 0 {
                return;
            }
            if resume {
                wizard.set_screen(RESUME);
                start_countdown(&app, &later);
            } else {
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

fn wire(app: &AppWindow, choices: &Rc<RefCell<Choices>>) {
    let wizard = app.global::<Wizard>();
    let run = {
        let weak = app.as_weak();
        let choices = choices.clone();
        Rc::new(move |change: &dyn Fn(&mut Choices) -> bool| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let mut choices = choices.borrow_mut();
            if change(&mut choices) {
                choices.refresh(&app);
            }
        })
    };
    let r = run.clone();
    wizard.on_toggled(move |id| r(&|c| c.toggle(&id)));
    let r = run.clone();
    wizard.on_pick(move |role, id| r(&|c| c.pick(&role, &id)));
    let r = run.clone();
    wizard.on_step(move |role, delta| r(&|c| c.step(&role, delta)));
    let r = run.clone();
    wizard.on_answer(move |role, id| r(&|c| c.answer(&role, &id)));
    let r = run.clone();
    wizard.on_answer_step(move |role, delta| r(&|c| c.answer_step(&role, delta)));
    let r = run.clone();
    wizard.on_search(move |text| {
        r(&|c| {
            c.search(&text);
            true
        })
    });
    let weak = app.as_weak();
    let rescan = choices.clone();
    wizard.on_rescan(move || {
        if let Some(app) = weak.upgrade() {
            rescan.borrow_mut().rescan(&app);
        }
    });
    let choices = choices.clone();
    wizard.on_driver_toggled(move |id| choices.borrow_mut().toggle_driver(&id));
}

#[derive(Clone, Copy)]
enum Target {
    Step(i32),
    Screen(i32),
}

fn level(wizard: &Wizard) -> Option<TweakLevel> {
    match wizard.get_level() {
        1 => Some(TweakLevel::Basico),
        2 => Some(TweakLevel::Medio),
        3 => Some(TweakLevel::Extremo),
        _ => None,
    }
}

fn removals(appx: &VecModel<Appx>) -> BTreeSet<String> {
    appx.iter()
        .filter(|a| a.checked)
        .map(|a| a.package.to_string())
        .collect()
}

fn preview(app: &AppWindow, choices: &Choices, run: &Shared, appx: &VecModel<Appx>) {
    let wizard = app.global::<Wizard>();
    run.borrow_mut().plan = choices.preview(app, level(&wizard), removals(appx));
}

fn go(app: &AppWindow, choices: &Choices, run: &Shared, appx: &VecModel<Appx>, to: Target) {
    let wizard = app.global::<Wizard>();
    let current = wizard.get_screen();
    if current >= PROGRESS {
        return;
    }
    let target = match to {
        Target::Step(delta) => {
            let mut target = (current + delta).clamp(1, PREVIEW);
            if target == QUESTIONS && wizard.get_questions().row_count() == 0 {
                target += delta;
            }
            if !(1..=PREVIEW).contains(&target) {
                return;
            }
            target
        }
        Target::Screen(screen) => screen.clamp(1, PREVIEW),
    };
    if target == PREVIEW {
        preview(app, choices, run, appx);
    }
    wizard.set_scroll(0.0);
    wizard.set_screen(target);
}

fn tick(weak: &slint::Weak<AppWindow>, run: &Weak<RefCell<Run>>) {
    let (Some(app), Some(run)) = (weak.upgrade(), run.upgrade()) else {
        return;
    };
    let mut run = run.borrow_mut();
    let Some(progress) = run.progress.as_mut() else {
        return;
    };
    let running = progress.tick();
    progress.show(&app);
    if !running {
        run.ticker.stop();
        let wizard = app.global::<Wizard>();
        wizard.set_scroll(0.0);
        wizard.set_screen(SUMMARY);
    }
}

fn start_ticking(app: &AppWindow, run: &Shared) {
    let weak = app.as_weak();
    let shared = Rc::downgrade(run);
    let wizard = app.global::<Wizard>();
    wizard.set_scroll(0.0);
    wizard.set_screen(PROGRESS);
    run.borrow()
        .ticker
        .start(TimerMode::Repeated, TICK, move || tick(&weak, &shared));
}

fn prepare_resume(app: &AppWindow, choices: &Choices, run: &Shared, appx: &VecModel<Appx>) {
    preview(app, choices, run, appx);
    let mut run = run.borrow_mut();
    let Some(plan) = run.plan.as_ref() else {
        return;
    };
    let mut progress = Progress::new(plan, choices.step_rows(plan));
    progress.advance_to(RESUMED_THROUGH);
    let wizard = app.global::<Wizard>();
    wizard.set_steps(progress.model());
    progress.show(app);
    wizard.set_countdown(RESUME_WAIT);
    run.progress = Some(progress);
}

fn start_countdown(app: &AppWindow, run: &Weak<RefCell<Run>>) {
    let Some(shared) = run.upgrade() else {
        return;
    };
    let weak = app.as_weak();
    let later = run.clone();
    shared
        .borrow()
        .clock
        .start(TimerMode::Repeated, Duration::from_secs(1), move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let wizard = app.global::<Wizard>();
            let left = wizard.get_countdown() - 1;
            wizard.set_countdown(left.max(0));
            if left <= 0
                && let Some(run) = later.upgrade()
            {
                resume_now(&app, &run);
            }
        });
}

fn resume_now(app: &AppWindow, run: &Shared) {
    if app.global::<Wizard>().get_screen() != RESUME {
        return;
    }
    run.borrow().clock.stop();
    start_ticking(app, run);
}

fn wire_run(
    app: &AppWindow,
    choices: &Rc<RefCell<Choices>>,
    run: &Shared,
    appx: &Rc<VecModel<Appx>>,
) {
    let wizard = app.global::<Wizard>();
    let weak = app.as_weak();
    let shared = run.clone();
    let picks = choices.clone();
    let packages = appx.clone();
    wizard.on_install(move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let wizard = app.global::<Wizard>();
        if wizard.get_screen() != PREVIEW {
            return;
        }
        preview(&app, &picks.borrow(), &shared, &packages);
        let progress = {
            let run = shared.borrow();
            let Some(plan) = run.plan.as_ref() else {
                return;
            };
            Progress::new(plan, picks.borrow().step_rows(plan))
        };
        wizard.set_steps(progress.model());
        progress.show(&app);
        shared.borrow_mut().progress = Some(progress);
        start_ticking(&app, &shared);
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_retry(move |item| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let retried = {
            let mut run = shared.borrow_mut();
            let Some(progress) = run.progress.as_mut() else {
                return;
            };
            let retried = progress.retry(&item);
            progress.show(&app);
            retried
        };
        if retried {
            start_ticking(&app, &shared);
        }
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_resume_now(move || {
        if let Some(app) = weak.upgrade() {
            resume_now(&app, &shared);
        }
    });
}
