use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use slint::{
    ComponentHandle, Model, ModelRc, PlatformError, SharedString, Timer, TimerMode, VecModel,
};
use winosrust_core::cli::{self, Command};
use winosrust_core::plan::Plan;
use winosrust_core::rules::{Selection, TweakLevel, join};

use crate::choices::Choices;
use crate::live::{self, Host};
use crate::progress::Board;
use crate::sys::fake;
#[cfg(not(windows))]
use crate::sys::fake::Executor;
use crate::{AppWindow, Appx, Status, Theme, Wizard};

mod live_run;
mod offline;
mod undoing;

use live_run::Live;

pub const PERSONAL: i32 = 5;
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

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub startup: bool,
    pub reduce_motion: bool,
    pub resume: bool,
    pub undo: bool,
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
            Command::Undo => Ok(Self {
                undo: true,
                ..wizard
            }),
            other => Err(format!("{other:?} is not handled by this build yet")),
        }
    }
}

pub const LATER: &str = "Llega en una versión posterior.";
pub const DRIVER_POLL: Duration = Duration::from_millis(250);
pub const ICON_POLL: Duration = Duration::from_millis(250);
pub const SEARCHING: &str = "Buscando drivers… espera a que termine para instalar.";

#[derive(Default)]
struct Run {
    plan: Option<Plan>,
    selection: Option<Selection>,
    board: Option<Board>,
    #[cfg(not(windows))]
    executor: Option<Executor>,
    host: Option<Arc<dyn Host>>,
    live: Option<Live>,
    blocked: Option<&'static str>,
    ticker: Timer,
    clock: Timer,
    undoing: Timer,
}

const NOTICES: &str = include_str!("../assets/THIRD-PARTY.txt");

type Shared = Rc<RefCell<Run>>;

#[cfg(windows)]
pub fn build(options: Options) -> Result<AppWindow, PlatformError> {
    let host = crate::sys::windows::WindowsHost::new()
        .map_err(|err| PlatformError::Other(err.to_string()))?;
    build_with(options, Some(Arc::new(host)))
}

#[cfg(not(windows))]
pub fn build(options: Options) -> Result<AppWindow, PlatformError> {
    build_with(options, None)
}

pub fn build_with(
    options: Options,
    host: Option<Arc<dyn Host>>,
) -> Result<AppWindow, PlatformError> {
    let app = AppWindow::new()?;
    app.global::<Theme>()
        .set_reduce_motion(options.reduce_motion);

    let wizard = app.global::<Wizard>();
    wizard.set_startup(options.startup);
    wizard.set_version(env!("CARGO_PKG_VERSION").into());
    let lines: Vec<SharedString> = NOTICES.lines().map(Into::into).collect();
    wizard.set_notice_lines(ModelRc::new(VecModel::from(lines)));

    let checks = fake::checks();
    let notices = checks.iter().filter(|c| c.status != Status::Ok).count();
    wizard.set_notices(notices as i32);
    wizard.set_checks(ModelRc::new(VecModel::from(checks)));
    wizard.set_levels(ModelRc::new(VecModel::from(fake::levels())));

    let appx = Rc::new(VecModel::from(fake::appx()));
    wizard.set_appx(ModelRc::from(appx.clone()));
    wizard.set_appx_checked(checked(&appx));

    let choices = Rc::new(RefCell::new(Choices::with_host(&app, host.clone())));
    wire(&app, &choices);
    let blocked = host
        .as_deref()
        .is_some_and(|h| h.elevated())
        .then_some(live::ELEVATED);
    let claimed = match (blocked, host.as_deref()) {
        (Some(reason), _) => Err(reason.to_owned()),
        (None, Some(h)) => live::check_claim(h),
        (None, None) => Ok(()),
    };
    if let Err(text) = &claimed {
        note(&app, text);
    }
    let pending = claimed.is_ok()
        && host.as_ref().is_some_and(|h| {
            let picks = choices.borrow();
            live::resumable(&**h, &|sel| picks.resolve(sel)).is_some()
        });
    let explicit = options.resume || options.startup;
    let run: Shared = Rc::new(RefCell::new(Run {
        host,
        blocked,
        ..Run::default()
    }));
    wire_run(&app, &choices, &run, &appx);
    let weak = app.as_weak();
    let polled = Rc::downgrade(&choices);
    let shared = Rc::downgrade(&run);
    let packages = appx.clone();
    choices
        .borrow()
        .poll
        .start(TimerMode::Repeated, DRIVER_POLL, move || {
            let (Some(app), Some(choices)) = (weak.upgrade(), polled.upgrade()) else {
                return;
            };
            let arrived = choices.borrow_mut().poll_drivers(&app);
            let wizard = app.global::<Wizard>();
            if arrived && wizard.get_note() == SEARCHING {
                wizard.set_note(SharedString::new());
            }
            if arrived
                && app.global::<Wizard>().get_screen() == PREVIEW
                && let Some(run) = shared.upgrade()
            {
                preview(&app, &choices.borrow(), &run, &packages);
            }
        });
    let weak = app.as_weak();
    let polled = Rc::downgrade(&choices);
    let shared = Rc::downgrade(&run);
    let packages = appx.clone();
    choices
        .borrow()
        .icon_poll
        .start(TimerMode::Repeated, ICON_POLL, move || {
            let (Some(app), Some(choices)) = (weak.upgrade(), polled.upgrade()) else {
                return;
            };
            let got = choices.borrow_mut().poll_icons(&app);
            if got
                && app.global::<Wizard>().get_screen() == PREVIEW
                && let Some(run) = shared.upgrade()
            {
                preview(&app, &choices.borrow(), &run, &packages);
            }
        });
    choices.borrow().icon_poll.stop();

    let nav = {
        let weak = app.as_weak();
        let choices = choices.clone();
        let run = run.clone();
        let appx = appx.clone();
        Rc::new(move |target: Target| {
            if let Some(app) = weak.upgrade() {
                go(&app, &choices.borrow(), &run, &appx, target);
                if (PERSONAL..=PREVIEW).contains(&app.global::<Wizard>().get_screen()) {
                    choices.borrow_mut().fetch_icons();
                }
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
    let weak = app.as_weak();
    let resume = options.resume || pending;
    let undo = options.undo;
    let later = run.clone();
    let picks = choices.clone();
    let packages = appx.clone();
    Timer::single_shot(SPLASH, move || {
        if let Some(app) = weak.upgrade() {
            let wizard = app.global::<Wizard>();
            if wizard.get_screen() != 0 {
                return;
            }
            if undo {
                wizard.set_screen(1);
                undoing::prepare(&app, &later);
                wizard.set_undo_open(true);
            } else if resume {
                prepare_resume(&app, &picks, &later, &packages, explicit);
            } else {
                wizard.set_screen(1);
            }
        }
    });

    let weak = app.as_weak();
    let closing = Rc::downgrade(&run);
    app.window()
        .on_close_requested(move || match (weak.upgrade(), closing.upgrade()) {
            (Some(app), Some(run)) => live_run::close(&app, &run),
            _ => slint::CloseRequestResponse::HideWindow,
        });

    Ok(app)
}

pub fn run(options: Options) -> Result<(), PlatformError> {
    build(options)?.run()?;
    live::wait_all();
    Ok(())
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
    let names: Vec<String> = appx
        .iter()
        .filter(|a| a.checked)
        .map(|a| a.name.to_string())
        .collect();
    wizard.set_removed_appx(join(&names).into());
    let mut run = run.borrow_mut();
    run.plan = choices.preview(app, level(&wizard), removals(appx));
    run.selection = Some(choices.selection(app, level(&wizard), removals(appx)));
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
    wizard.set_note(SharedString::new());
    wizard.set_scroll(0.0);
    wizard.set_screen(target);
}

fn show(app: &AppWindow, run: &Run) {
    if let (Some(board), Some(live)) = (&run.board, &run.live) {
        live.show(app, board);
    } else {
        offline::show_board(app, run);
    }
}

fn note(app: &AppWindow, text: &str) {
    app.global::<Wizard>().set_note(live::clean(text).into());
}

fn strings(lines: &[String]) -> ModelRc<SharedString> {
    let lines: Vec<SharedString> = lines.iter().map(|l| l.as_str().into()).collect();
    ModelRc::new(VecModel::from(lines))
}

fn tick(weak: &slint::Weak<AppWindow>, run: &Weak<RefCell<Run>>) {
    let (Some(app), Some(run)) = (weak.upgrade(), run.upgrade()) else {
        return;
    };
    if run.borrow().live.is_some() {
        live_run::pump(&app, &run);
    } else {
        offline::tick(&app, &run);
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

fn prepare_resume(
    app: &AppWindow,
    choices: &Rc<RefCell<Choices>>,
    run: &Shared,
    appx: &VecModel<Appx>,
    explicit: bool,
) {
    let wizard = app.global::<Wizard>();
    if run.borrow().host.is_some() {
        if let Err(text) = live_run::resume(app, choices, run) {
            note(app, &text);
            let host = run.borrow().host.clone();
            if text == live::ABSENT
                && let Some(host) = host
                && let Err(err) = host.resume_at_logon(false)
            {
                note(
                    app,
                    &format!("{text}\nNo se pudo quitar la entrada de inicio de sesión: {err}"),
                );
            }
            if explicit {
                wizard.set_resume_failed(true);
                wizard.set_screen(RESUME);
            } else {
                wizard.set_screen(1);
            }
            return;
        }
        wizard.set_screen(RESUME);
        wizard.set_countdown(RESUME_WAIT);
        start_countdown(app, &Rc::downgrade(run));
    } else {
        offline::resume(app, &choices.borrow(), run, appx);
    }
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
    let wizard = app.global::<Wizard>();
    if wizard.get_screen() != RESUME {
        return;
    }
    if run.borrow().live.is_some() {
        live_run::resume_now(app, run);
    } else {
        offline::resume_now(app, run);
    }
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
        if app.global::<Wizard>().get_screen() != PREVIEW {
            return;
        }
        if picks.borrow().searching() {
            note(&app, SEARCHING);
            return;
        }
        preview(&app, &picks.borrow(), &shared, &packages);
        if shared.borrow().host.is_some() {
            app.global::<Wizard>().set_note(SharedString::new());
            if let Err(text) = live_run::install(&app, &picks, &shared) {
                note(&app, &text);
            }
        } else {
            offline::install(&app, &picks.borrow(), &shared);
        }
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_retry(move |item| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if shared.borrow().live.is_some() {
            if let Err(text) = live_run::retry(&app, &shared, &item) {
                note(&app, &text);
            }
        } else {
            offline::retry(&app, &shared, &item);
        }
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_resume_now(move || {
        if let Some(app) = weak.upgrade() {
            resume_now(&app, &shared);
        }
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_live_tick(move || {
        if let Some(app) = weak.upgrade() {
            live_run::pump(&app, &shared);
        }
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_start_over(move || {
        if let Some(app) = weak.upgrade() {
            shared.borrow().clock.stop();
            let wizard = app.global::<Wizard>();
            wizard.set_resume_failed(false);
            wizard.set_scroll(0.0);
            wizard.set_screen(1);
        }
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_cancel_wait(move || {
        if let Some(app) = weak.upgrade() {
            live_run::cancel(&app, &shared);
        }
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_open_log(move || {
        if let Some(app) = weak.upgrade() {
            live_run::open_log(&app, &shared);
        }
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_export_log(move || {
        if let Some(app) = weak.upgrade() {
            live_run::export_log(&app, &shared);
        }
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_reboot_now(move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let host = shared.borrow().host.clone();
        if let Some(host) = host
            && let Err(text) = host.reboot()
        {
            note(&app, &format!("No se pudo reiniciar: {text}"));
        }
    });
    wizard.on_reboot_later(|| {
        let _ = slint::quit_event_loop();
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_prepare_undo(move || {
        if let Some(app) = weak.upgrade() {
            undoing::prepare(&app, &shared);
        }
    });
    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_undo(move || {
        if let Some(app) = weak.upgrade() {
            undoing::start(&app, &shared);
        }
    });
    wizard.on_export_profile(later(app));
    wizard.on_import_profile(later(app));
}

fn later(app: &AppWindow) -> impl Fn() + 'static {
    let weak = app.as_weak();
    move || {
        if let Some(app) = weak.upgrade() {
            note(&app, LATER);
        }
    }
}
