use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use slint::{CloseRequestResponse, ComponentHandle, SharedString};
use winosrust_core::plan::{Plan, Process};
use winosrust_core::run::Event;
use winosrust_worker::files::{WORKER_EVENTS, new_run_id, user_run};
use winosrust_worker::gui::{self, UserConfig, UserExit};

use super::{Run, SUMMARY, Shared, note, show, start_ticking, strings};
use crate::choices::Choices;
use crate::live::{self, CRASHED, Host, Job, MISMATCH, Msg, UNTRUSTED};
use crate::progress::Board;
use crate::undo;
use crate::{AppWindow, Wizard};

pub const BUSY: &str =
    "Un paso sigue en marcha en segundo plano. Espera a que termine y vuelve a intentarlo.";
pub const CLOSING: &str = "La instalación sigue en marcha. Si cierras otra vez, la ventana se oculta y la instalación sigue en segundo plano hasta terminar.";
pub const DETACHED: &str = "Dejaste de esperar. El proceso de administrador puede seguir con los pasos que quedan en segundo plano: revisa el registro antes de reintentar.";
const UNREADABLE: &str = "No se pudo leer el registro";

pub struct Live {
    host: Arc<dyn Host>,
    pub run: String,
    boot: String,
    plan: Plan,
    expected: Plan,
    choices: Rc<RefCell<Choices>>,
    user: Vec<Event>,
    worker: Vec<Event>,
    memory: Vec<Event>,
    notes: Vec<String>,
    inbox: Option<Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    mark: u64,
    asked: bool,
}

impl Live {
    fn new(
        host: Arc<dyn Host>,
        run: String,
        boot: String,
        plan: Plan,
        expected: Plan,
        choices: &Rc<RefCell<Choices>>,
    ) -> Live {
        Live {
            host,
            run,
            boot,
            plan,
            expected,
            choices: choices.clone(),
            user: Vec::new(),
            worker: Vec::new(),
            memory: Vec::new(),
            notes: Vec::new(),
            inbox: None,
            cancel: Arc::new(AtomicBool::new(false)),
            busy: Arc::new(AtomicBool::new(false)),
            mark: 0,
            asked: false,
        }
    }

    fn note(&mut self, text: String) {
        let text = live::clean(&text);
        if !self.notes.contains(&text) {
            self.notes.push(text);
        }
    }

    fn reload(&mut self) {
        match live::user_events(&*self.host, &self.run) {
            Ok(user) => self.user = user,
            Err(err) => self.note(format!("{UNREADABLE}: {err}")),
        }
        match live::worker_events(&*self.host, &self.run) {
            Ok(worker) => self.worker = worker,
            Err(err) => self.note(format!("{UNREADABLE}: {err}")),
        }
    }

    fn worker_step(&self, step: &str) -> bool {
        self.plan
            .steps
            .iter()
            .any(|s| s.id == step && s.process == Process::Worker)
    }

    pub fn show(&self, app: &AppWindow, board: &Board) {
        let worker: Vec<Event> = self.worker.iter().chain(&self.memory).cloned().collect();
        board.show(app, &self.user, &worker, &self.boot);
    }

    pub fn running(&self) -> bool {
        self.inbox.is_some()
    }

    pub fn active(&self) -> bool {
        self.running() || self.busy.load(Ordering::SeqCst)
    }
}

fn undoing(app: &AppWindow) -> Result<(), String> {
    if app.global::<Wizard>().get_undo_busy() {
        return Err(undo::UNDOING_NOW.into());
    }
    Ok(())
}

fn attach(app: &AppWindow, run: &mut Run, live: Live) {
    let board = Board::new(&live.plan, live.choices.borrow().step_rows(&live.plan));
    let wizard = app.global::<Wizard>();
    wizard.set_steps(board.model());
    let folder = winosrust_worker::files::machine_run(&live.host.machine(), &live.run);
    wizard.set_log_folder(folder.display().to_string().into());
    wizard.set_worker_notes(strings(&[]));
    run.board = Some(board);
    run.live = Some(live);
}

fn begin(
    app: &AppWindow,
    shared: &Shared,
    ready: Option<Option<String>>,
    relaunch: bool,
) -> Result<(), String> {
    undoing(app)?;
    {
        let mut run = shared.borrow_mut();
        let live = run.live.as_mut().ok_or(live::ABSENT)?;
        if live.busy.load(Ordering::SeqCst) {
            return Err(BUSY.into());
        }
        live::attach(&*live.host, &live.run)?;
        let (tx, rx) = mpsc::channel();
        live.inbox = Some(rx);
        live.memory.clear();
        live.notes.clear();
        live.asked = false;
        if let Err(text) = live.host.resume_at_logon(true) {
            live.note(format!("{} ({text}).", live::MANUAL));
        }
        live.cancel = Arc::new(AtomicBool::new(false));
        live.mark = live::error_mark(&*live.host, &live.run);
        let weak = app.as_weak();
        let wake = Box::new(move || {
            let _ = weak.upgrade_in_event_loop(|app| app.global::<Wizard>().invoke_live_tick());
        });
        live.busy = live::spawn(
            Job {
                host: live.host.clone(),
                run: live.run.clone(),
                boot: live.boot.clone(),
                expected: live.expected.clone(),
                ready,
                relaunch,
                cancel: live.cancel.clone(),
            },
            tx,
            wake,
        );
        let wizard = app.global::<Wizard>();
        wizard.set_note(SharedString::new());
        wizard.set_can_cancel(true);
        wizard.set_worker_notes(strings(&[]));
        show(app, &run);
    }
    start_ticking(app, shared);
    Ok(())
}

pub fn install(
    app: &AppWindow,
    choices: &Rc<RefCell<Choices>>,
    shared: &Shared,
) -> Result<(), String> {
    let (host, plan, selection) = {
        let run = shared.borrow();
        if let Some(reason) = run.blocked {
            return Err(reason.into());
        }
        let host = run.host.clone().ok_or(live::ABSENT)?;
        live::check_claim(&*host)?;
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
    let live = Live::new(host, id, boot, plan.clone(), plan, choices);
    attach(app, &mut shared.borrow_mut(), live);
    begin(app, shared, None, false)
}

pub fn retry(app: &AppWindow, shared: &Shared, item: &str) -> Result<(), String> {
    undoing(app)?;
    let (host, id, boot, plan) = {
        let run = shared.borrow();
        let live = run
            .live
            .as_ref()
            .ok_or("No hay ninguna instalación que reintentar.")?;
        if live.busy.load(Ordering::SeqCst) {
            return Err(BUSY.into());
        }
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
    let machine = live::machine_dir(&*host, &id);
    let before = machine.as_deref().and_then(gui::ready_token);
    let run_dir = user_run(&host.user_root(), &id);
    let worker_events = machine.map(|d| d.join(WORKER_EVENTS));
    let cfg = UserConfig {
        run_dir: &run_dir,
        worker_events: worker_events.as_deref(),
        plan: &plan,
        boot: &boot,
        poll: host.poll(),
        stop: &|| false,
    };
    gui::retry(&cfg, &items).map_err(|err| err.to_string())?;
    begin(app, shared, Some(before), false)
}

pub fn resume(
    app: &AppWindow,
    choices: &Rc<RefCell<Choices>>,
    shared: &Shared,
) -> Result<(), String> {
    undoing(app)?;
    if let Some(reason) = shared.borrow().blocked {
        return Err(reason.into());
    }
    let host = shared.borrow().host.clone().ok_or(live::ABSENT)?;
    live::check_claim(&*host)?;
    let id = live::pending_run(&*host)?;
    let plan = live::worker_plan(&*host, &id)?;
    let selection = live::selection(&*host, &id)?;
    let expected = choices
        .borrow()
        .resolve(&selection)
        .ok_or("Tu selección guardada ya no se puede preparar en este equipo.")?;
    if !live::same_user_steps(&plan, &expected) {
        return Err(MISMATCH.into());
    }
    let boot = host.boot()?;
    let mut live = Live::new(host, id, boot, plan, expected, choices);
    live.reload();
    let mut run = shared.borrow_mut();
    attach(app, &mut run, live);
    show(app, &run);
    Ok(())
}

pub fn resume_now(app: &AppWindow, shared: &Shared) {
    if shared.borrow().live.as_ref().is_some_and(Live::running) {
        return;
    }
    shared.borrow().clock.stop();
    let before = shared.borrow().live.as_ref().map(|live| {
        live::machine_dir(&*live.host, &live.run)
            .as_deref()
            .and_then(gui::ready_token)
    });
    if let Err(text) = begin(app, shared, before, true) {
        note(app, &text);
    }
}

fn adopt(app: &AppWindow, run: &mut Run, plan: Plan) {
    let Some(live) = run.live.as_mut() else {
        return;
    };
    if live.plan == plan {
        return;
    }
    let board = Board::new(&plan, live.choices.borrow().step_rows(&plan));
    app.global::<Wizard>().set_steps(board.model());
    live.plan = plan;
    run.board = Some(board);
}

pub fn pump(app: &AppWindow, shared: &Shared) {
    let mut guard = shared.borrow_mut();
    let run = &mut *guard;
    let mut exit = None;
    while let Some(inbox) = run.live.as_ref().and_then(|l| l.inbox.as_ref()) {
        let msg = match inbox.try_recv() {
            Ok(msg) => msg,
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                exit.get_or_insert(Err(CRASHED.to_owned()));
                break;
            }
        };
        let Some(live) = run.live.as_mut() else {
            break;
        };
        match msg {
            Msg::Event(e) if live.worker_step(&e.step) => live.memory.push(e),
            Msg::Event(_) => {}
            Msg::Plan(plan) => adopt(app, run, plan),
            Msg::Note(text) => live.note(text),
            Msg::Exit(result) => {
                exit = Some(result);
                break;
            }
        }
    }
    let Some(live) = run.live.as_mut() else {
        return;
    };
    live.reload();
    match exit {
        Some(result) => conclude(app, run, result),
        None => show(app, run),
    }
}

fn conclude(app: &AppWindow, run: &mut Run, result: Result<UserExit, String>) {
    let Some(live) = run.live.as_mut() else {
        return;
    };
    live.inbox = None;
    match result {
        Err(text) => live.note(text),
        Ok(UserExit::Done) => {
            if let Err(text) = live.host.resume_at_logon(false) {
                live.note(format!(
                    "No se pudo quitar la entrada de inicio de sesión: {text}"
                ));
            }
        }
        Ok(UserExit::NeedReboot | UserExit::Stopped) => {}
    }
    let mut lines = live.notes.clone();
    for line in live::notes(&*live.host, &live.run, live.mark) {
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    let wizard = app.global::<Wizard>();
    wizard.set_worker_notes(strings(&lines));
    wizard.set_can_cancel(false);
    show(app, run);
    run.ticker.stop();
    wizard.set_scroll(0.0);
    wizard.set_screen(SUMMARY);
}

pub fn cancel(app: &AppWindow, shared: &Shared) {
    let mut guard = shared.borrow_mut();
    let run = &mut *guard;
    let Some(live) = run.live.as_mut().filter(|l| l.running()) else {
        return;
    };
    live.cancel.store(true, Ordering::SeqCst);
    if let Err(text) = live::detach(&*live.host, &live.run) {
        live.note(text);
    }
    live.reload();
    live.note(DETACHED.into());
    conclude(app, run, Ok(UserExit::Stopped));
}

pub fn close(app: &AppWindow, shared: &Shared) -> CloseRequestResponse {
    let mut run = shared.borrow_mut();
    match run.live.as_mut().filter(|l| l.active()) {
        Some(live) if !live.asked => {
            live.asked = true;
            note(app, CLOSING);
            CloseRequestResponse::KeepWindowShown
        }
        _ => CloseRequestResponse::HideWindow,
    }
}

pub fn open_log(app: &AppWindow, shared: &Shared) {
    let (host, id) = {
        let run = shared.borrow();
        let Some(host) = run.host.clone() else {
            return;
        };
        (host, run.live.as_ref().map(|l| l.run.clone()))
    };
    let dir = match &id {
        Some(id) => live::machine_dir(&*host, id),
        None => live::machine_root(&*host),
    };
    let opened = dir
        .ok_or_else(|| UNTRUSTED.to_owned())
        .and_then(|dir| host.open_folder(&dir));
    if let Err(text) = opened {
        note(app, &format!("No se pudo abrir el registro: {text}."));
    }
}

pub fn export_log(app: &AppWindow, shared: &Shared) {
    let (host, id) = {
        let run = shared.borrow();
        let Some(live) = &run.live else {
            note(app, "Todavía no hay registro que exportar.");
            return;
        };
        (live.host.clone(), live.run.clone())
    };
    match live::export(&*host, &id) {
        Ok(path) => note(app, &format!("Registro exportado a {}.", path.display())),
        Err(text) => note(app, &format!("No se pudo exportar el registro: {text}")),
    }
}
