use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use slint::{
    ComponentHandle, Model, ModelRc, PlatformError, SharedString, Timer, TimerMode, VecModel,
};
use winosrust_core::cli::{self, Command};
use winosrust_core::plan::{Plan, Process};
use winosrust_core::rules::{Selection, TweakLevel, join};
use winosrust_core::run::Event;
use winosrust_worker::files::{WORKER_EVENTS, machine_run, new_run_id, user_run};
use winosrust_worker::gui::{self, UserConfig};
use winosrust_worker::worker::load_plan;

use crate::choices::Choices;
use crate::live::{self, Host, Job, Msg};
use crate::progress::Board;
use crate::sys::fake;
#[cfg(not(windows))]
use crate::sys::fake::Executor;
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

pub const LATER: &str = "Llega en una versión posterior.";

struct Live {
    host: Arc<dyn Host>,
    run: String,
    boot: String,
    plan: Plan,
    user: Vec<Event>,
    worker: Vec<Event>,
    memory: Vec<Event>,
    notes: Vec<String>,
    inbox: Option<Receiver<Msg>>,
}

impl Live {
    fn new(host: Arc<dyn Host>, run: String, boot: String, plan: Plan) -> Live {
        Live {
            host,
            run,
            boot,
            plan,
            user: Vec::new(),
            worker: Vec::new(),
            memory: Vec::new(),
            notes: Vec::new(),
            inbox: None,
        }
    }

    fn reload(&mut self) {
        if let Ok(user) = live::user_events(&*self.host, &self.run) {
            self.user = user;
        }
        if let Ok(worker) = live::worker_events(&*self.host, &self.run) {
            self.worker = worker;
        }
    }

    fn worker_step(&self, step: &str) -> bool {
        self.plan
            .steps
            .iter()
            .any(|s| s.id == step && s.process == Process::Worker)
    }
}

#[derive(Default)]
struct Run {
    plan: Option<Plan>,
    selection: Option<Selection>,
    board: Option<Board>,
    #[cfg(not(windows))]
    executor: Option<Executor>,
    host: Option<Arc<dyn Host>>,
    live: Option<Live>,
    ticker: Timer,
    clock: Timer,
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

    let choices = Rc::new(RefCell::new(Choices::new(&app)));
    wire(&app, &choices);
    let pending = options.startup
        && host
            .as_ref()
            .is_some_and(|h| live::pending_run(&**h).is_ok());
    let run: Shared = Rc::new(RefCell::new(Run {
        host,
        ..Run::default()
    }));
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
    let weak = app.as_weak();
    let resume = options.resume || pending;
    let later = run.clone();
    let picks = choices.clone();
    let packages = appx.clone();
    Timer::single_shot(SPLASH, move || {
        if let Some(app) = weak.upgrade() {
            let wizard = app.global::<Wizard>();
            if wizard.get_screen() != 0 {
                return;
            }
            if resume {
                prepare_resume(&app, &picks.borrow(), &later, &packages);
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
    wizard.set_scroll(0.0);
    wizard.set_screen(target);
}

fn show(app: &AppWindow, run: &Run) {
    if let (Some(board), Some(live)) = (&run.board, &run.live) {
        let worker: Vec<Event> = live.worker.iter().chain(&live.memory).cloned().collect();
        board.show(app, &live.user, &worker, &live.boot);
    } else {
        offline::show(app, run);
    }
}

fn note(app: &AppWindow, text: &str) {
    app.global::<Wizard>().set_note(live::clean(text).into());
}

fn strings(lines: &[String]) -> ModelRc<SharedString> {
    let lines: Vec<SharedString> = lines.iter().map(|l| l.as_str().into()).collect();
    ModelRc::new(VecModel::from(lines))
}

fn attach(app: &AppWindow, choices: &Choices, run: &mut Run, live: Live) {
    let board = Board::new(&live.plan, choices.step_rows(&live.plan));
    let wizard = app.global::<Wizard>();
    wizard.set_steps(board.model());
    let folder = machine_run(&live.host.machine(), &live.run);
    wizard.set_log_folder(folder.display().to_string().into());
    wizard.set_worker_notes(strings(&[]));
    run.board = Some(board);
    run.live = Some(live);
}

fn begin(app: &AppWindow, shared: &Shared, plan: Plan, fresh: bool, ready: Option<Option<String>>) {
    {
        let mut run = shared.borrow_mut();
        let Some(live) = run.live.as_mut() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        live.inbox = Some(rx);
        live.memory.clear();
        live.notes.clear();
        let weak = app.as_weak();
        let wake = Box::new(move || {
            let _ = weak.upgrade_in_event_loop(|app| app.global::<Wizard>().invoke_live_tick());
        });
        live::spawn(
            Job {
                host: live.host.clone(),
                run: live.run.clone(),
                boot: live.boot.clone(),
                plan,
                fresh,
                ready,
            },
            tx,
            wake,
        );
        show(app, &run);
    }
    start_ticking(app, shared);
}

fn install_live(app: &AppWindow, choices: &Choices, shared: &Shared) -> Result<(), String> {
    let (host, plan, selection) = {
        let run = shared.borrow();
        let host = run.host.clone().ok_or("no host")?;
        let plan = run.plan.clone().ok_or("No hay plan que instalar.")?;
        let selection = run
            .selection
            .clone()
            .ok_or("No hay selección que instalar.")?;
        (host, plan, selection)
    };
    let boot = host.boot()?;
    let id = new_run_id();
    gui::write_selection(&host.user_root(), &id, &selection).map_err(|err| err.to_string())?;
    attach(
        app,
        choices,
        &mut shared.borrow_mut(),
        Live::new(host, id, boot, plan.clone()),
    );
    begin(app, shared, plan, true, None);
    Ok(())
}

fn retry_live(app: &AppWindow, shared: &Shared, item: &str) -> Result<(), String> {
    let (host, id, boot, plan) = {
        let run = shared.borrow();
        let live = run
            .live
            .as_ref()
            .ok_or("No hay ninguna instalación que reintentar.")?;
        (
            live.host.clone(),
            live.run.clone(),
            live.boot.clone(),
            live.plan.clone(),
        )
    };
    let items: Vec<String> = if item.is_empty() {
        Vec::new()
    } else {
        vec![item.to_owned()]
    };
    let mut selection = live::selection(&*host, &id)?;
    selection.retry = items.clone();
    gui::write_selection(&host.user_root(), &id, &selection).map_err(|err| err.to_string())?;
    let machine = machine_run(&host.machine(), &id);
    let before = gui::ready_token(&machine);
    let run_dir = user_run(&host.user_root(), &id);
    let worker_events = machine.join(WORKER_EVENTS);
    let cfg = UserConfig {
        run_dir: &run_dir,
        worker_events: &worker_events,
        plan: &plan,
        boot: &boot,
        poll: host.poll(),
    };
    gui::retry(&cfg, &items).map_err(|err| err.to_string())?;
    begin(app, shared, plan, false, Some(before));
    Ok(())
}

fn resume_live(app: &AppWindow, choices: &Choices, shared: &Shared) -> Result<(), String> {
    let host = shared.borrow().host.clone().ok_or("no host")?;
    let id = live::pending_run(&*host)?;
    let plan = load_plan(&machine_run(&host.machine(), &id)).map_err(|err| err.to_string())?;
    let boot = host.boot()?;
    let mut live = Live::new(host, id, boot, plan);
    live.reload();
    let mut run = shared.borrow_mut();
    attach(app, choices, &mut run, live);
    show(app, &run);
    Ok(())
}

fn pump(app: &AppWindow, shared: &Shared) {
    let mut run = shared.borrow_mut();
    let Some(live) = run.live.as_mut() else {
        return;
    };
    let mut exit = None;
    if let Some(inbox) = &live.inbox {
        while let Ok(msg) = inbox.try_recv() {
            match msg {
                Msg::Event(e) if live.worker_step(&e.step) => live.memory.push(e),
                Msg::Event(_) => {}
                Msg::Note(text) => live.notes.push(text),
                Msg::Exit(result) => exit = Some(result),
            }
        }
    }
    live.reload();
    let Some(result) = exit else {
        show(app, &run);
        return;
    };
    live.inbox = None;
    if let Err(text) = result {
        live.notes.push(text);
    }
    let mut lines: Vec<String> = live.notes.iter().map(|n| live::clean(n)).collect();
    lines.extend(live::notes(&*live.host, &live.run));
    let wizard = app.global::<Wizard>();
    wizard.set_worker_notes(strings(&lines));
    show(app, &run);
    run.ticker.stop();
    wizard.set_scroll(0.0);
    wizard.set_screen(SUMMARY);
}

fn tick(weak: &slint::Weak<AppWindow>, run: &Weak<RefCell<Run>>) {
    let (Some(app), Some(run)) = (weak.upgrade(), run.upgrade()) else {
        return;
    };
    if run.borrow().live.is_some() {
        pump(&app, &run);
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

fn prepare_resume(app: &AppWindow, choices: &Choices, run: &Shared, appx: &VecModel<Appx>) {
    let wizard = app.global::<Wizard>();
    if run.borrow().host.is_some() {
        wizard.set_screen(RESUME);
        if let Err(text) = resume_live(app, choices, run) {
            note(app, &text);
            wizard.set_resume_failed(true);
            return;
        }
        wizard.set_countdown(RESUME_WAIT);
        start_countdown(app, &Rc::downgrade(run));
    } else {
        offline::resume(app, choices, run, appx);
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
    let plan = run.borrow().live.as_ref().map(|live| live.plan.clone());
    if let Some(plan) = plan {
        if run
            .borrow()
            .live
            .as_ref()
            .is_some_and(|l| l.inbox.is_some())
        {
            return;
        }
        run.borrow().clock.stop();
        begin(app, run, plan, false, None);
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
        preview(&app, &picks.borrow(), &shared, &packages);
        if shared.borrow().host.is_some() {
            app.global::<Wizard>().set_note(SharedString::new());
            if let Err(text) = install_live(&app, &picks.borrow(), &shared) {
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
            if let Err(text) = retry_live(&app, &shared, &item) {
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
            pump(&app, &shared);
        }
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_open_log(move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let run = shared.borrow();
        let Some(host) = &run.host else {
            return;
        };
        let dir = match &run.live {
            Some(live) => machine_run(&host.machine(), &live.run),
            None => host.machine(),
        };
        if let Err(text) = host.open_folder(&dir) {
            note(&app, &format!("No se pudo abrir el registro: {text}"));
        }
    });

    let weak = app.as_weak();
    let shared = run.clone();
    wizard.on_export_log(move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let run = shared.borrow();
        let Some(live) = &run.live else {
            note(&app, "Todavía no hay registro que exportar.");
            return;
        };
        match live::export(&*live.host, &live.run) {
            Ok(path) => note(&app, &format!("Registro exportado a {}.", path.display())),
            Err(text) => note(&app, &format!("No se pudo exportar el registro: {text}")),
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

    wizard.on_undo(later(app));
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

#[cfg(not(windows))]
mod offline {
    use super::*;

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

    pub fn show(app: &AppWindow, run: &Run) {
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
mod offline {
    use super::*;

    pub fn show(_: &AppWindow, _: &Run) {}

    pub fn tick(_: &AppWindow, _: &Shared) {}

    pub fn resume(_: &AppWindow, _: &Choices, _: &Shared, _: &VecModel<Appx>) {}

    pub fn resume_now(_: &AppWindow, _: &Shared) {}

    pub fn install(_: &AppWindow, _: &Choices, _: &Shared) {}

    pub fn retry(_: &AppWindow, _: &Shared, _: &str) {}
}
