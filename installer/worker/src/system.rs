use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};
use winosrust_core::args::{
    Cmd, SystemRoot, WinPath, msiexec, powershell, winget_install, winget_install_machine,
    winget_list, winget_source_update,
};
use winosrust_core::atomic::write_atomic;
use winosrust_core::catalog::{Catalog, Scope, Source};
use winosrust_core::plan::{Step, StepAction};
use winosrust_core::rules::TweakLevel;
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;
use winosrust_core::tweaks::{
    Pass, RESTORE_SCRIPT, TWEAKS_SCRIPT, TweakLevels, Undo, WINUTIL_FUNCTIONS, WINUTIL_TWEAKS,
    definitions,
};
use winosrust_core::winget_codes::{WingetClass, classify, user_scope_refused};

use crate::config::{Settings, UserDirs};
use crate::exec::{Attempt, Executor, Outcome};
use crate::files::{FILE_CAP, ensure_dir, machine_run, read_optional};
use crate::install::{Install, self_install};
use crate::installers::Dirs;
use crate::process::{CmdResult, Runner};

pub mod appx;
pub mod drivers;

pub const TAIL: usize = 3;
pub const LIST_TIMEOUT: Duration = Duration::from_secs(2 * 60);
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(30 * 60);
pub const SCRIPTS: &str = "scripts";
pub const TWEAKS_JOB: &str = "tweaks-job.json";
pub const TWEAKS_RESULT: &str = "tweaks-result.txt";
pub const WINUTIL_USED: &str = "winutil-used.json";
const RESULT_CAP: u64 = 64 << 10;
const SCOPE_RETRY: &str = "Winget no deja instalarlo solo para tu usuario desde administrador; se reintentó para todo el equipo.";

pub const FAMILY: &str = "Microsoft.DesktopAppInstaller_8wekyb3d8bbwe";
const PACKAGE: &str = "Microsoft.DesktopAppInstaller_";
const PUBLISHER: &str = "__8wekyb3d8bbwe";

pub fn winget_in(package_dir: &str, program_files: &str) -> Option<WinPath> {
    let prefix = format!(r"{}\WindowsApps\", program_files.trim_end_matches('\\'));
    let head = package_dir.get(..prefix.len())?;
    let name = package_dir.get(prefix.len()..)?;
    let starts = name
        .get(..PACKAGE.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(PACKAGE));
    let ends = name
        .len()
        .checked_sub(PUBLISHER.len())
        .and_then(|at| name.get(at..))
        .is_some_and(|p| p.eq_ignore_ascii_case(PUBLISHER));
    if !head.eq_ignore_ascii_case(&prefix) || name.contains('\\') || !starts || !ends {
        return None;
    }
    WinPath::new(&format!(r"{package_dir}\winget.exe")).ok()
}

fn version(full_name: &str) -> Option<Vec<u32>> {
    let rest = full_name.strip_prefix(PACKAGE)?;
    if !rest.ends_with(PUBLISHER) {
        return None;
    }
    let version = rest.split('_').next()?;
    version.split('.').map(|n| n.parse().ok()).collect()
}

pub fn pick_winget(packages: &[(String, String)], program_files: &str) -> Option<WinPath> {
    packages
        .iter()
        .filter_map(|(name, dir)| Some((version(name)?, winget_in(dir, program_files)?)))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, path)| path)
}

pub struct System<R: Runner> {
    pub catalog: Catalog,
    pub winget: Option<WinPath>,
    pub root: SystemRoot,
    pub runner: R,
    pub work: PathBuf,
    pub install: Option<Install>,
    pub dirs: Option<Dirs>,
    pub user: Option<UserDirs>,
    pub settings: Option<Box<dyn Settings + Send>>,
    pub machine: Option<PathBuf>,
    refreshed: bool,
}

pub(crate) fn launch_failed(cmd: &Cmd, err: &std::io::Error) -> Outcome {
    Outcome::failed(&format!("No se pudo ejecutar {}: {err}", cmd.program))
}

pub(crate) fn timed_out(result: CmdResult, limit: Duration) -> Outcome {
    let mut tail = result.tail;
    tail.push(format!(
        "Se pasó el tiempo máximo ({} min) y se detuvo.",
        limit.as_secs() / 60
    ));
    Outcome {
        tail,
        ..Outcome::new(StepStatus::Failed)
    }
}

fn assoc_by_hand(catalog: &Catalog, list: &[(String, String)]) -> Outcome {
    let mut pairs: Vec<String> = Vec::new();
    for (kind, id) in list {
        let kind = if matches!(kind.as_str(), "http" | "https") {
            "enlaces"
        } else {
            kind
        };
        let app = catalog
            .apps
            .iter()
            .find(|a| &a.id == id)
            .map_or(id.as_str(), |a| a.name.as_str());
        let pair = format!("{kind} → {app}");
        if !pairs.contains(&pair) {
            pairs.push(pair);
        }
    }
    Outcome {
        tail: vec![format!(
            "Por ahora se cambian a mano en Configuración › Aplicaciones › Aplicaciones predeterminadas: {}.",
            pairs.join(", ")
        )],
        ..Outcome::new(StepStatus::Skipped)
    }
}

pub(crate) fn text_path(path: &Path) -> io::Result<String> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not valid Unicode", path.display()),
        )
    })
}

pub(crate) fn place(dir: &Path, files: &[(&str, &str)]) -> io::Result<()> {
    ensure_dir(dir)?;
    for (name, text) in files {
        write_atomic(&dir.join(name), text.as_bytes())?;
    }
    Ok(())
}

fn remove_stale(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

fn damaged(file: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{} is damaged", file.display()),
    )
}

fn keep_for_undo(undo_dir: &Path, winutil: &str, parts: [(Pass, &Value); 2]) -> io::Result<()> {
    let file = undo_dir.join(WINUTIL_USED);
    let bad = |err: serde_json::Error| io::Error::new(io::ErrorKind::InvalidData, err);
    let mut used: Map<String, Value> = match read_optional(&file, FILE_CAP)? {
        Some(bytes) => serde_json::from_slice(&bytes).map_err(bad)?,
        None => Map::new(),
    };
    let Some(slot) = used
        .entry(winutil.to_owned())
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
    else {
        return Err(damaged(&file));
    };
    for (pass, job) in parts {
        let key = serde_json::to_value(pass)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let Some(kept) = slot
            .entry(key)
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
        else {
            return Err(damaged(&file));
        };
        kept.extend(job["tweaks"].as_object().cloned().unwrap_or_default());
    }
    write_atomic(&file, &serde_json::to_vec_pretty(&used).map_err(bad)?)
}

type Ran = (Vec<String>, Vec<String>, Vec<String>);

pub(crate) fn read_result(path: &Path, ids: &[String]) -> io::Result<Ran> {
    let bytes = read_optional(path, RESULT_CAP)?.unwrap_or_default();
    let mut started = Vec::new();
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    let mut no_defender = Vec::new();
    for line in String::from_utf8_lossy(&bytes).lines() {
        let (into, id) = match line.trim().split_once(' ') {
            Some(("start", id)) => (&mut started, id),
            Some(("ok", id)) => (&mut ok, id),
            Some(("failed", id)) => (&mut failed, id),
            Some(("nodefender", id)) => (&mut no_defender, id),
            _ => continue,
        };
        if ids.iter().any(|i| i == id) && !into.iter().any(|i: &String| i == id) {
            into.push(id.to_owned());
        }
    }
    ok.retain(|id| started.contains(id) && !failed.contains(id));
    Ok((started, ok, no_defender))
}

fn saved_for_user(machine: Option<&Path>, run: &str, winutil: &str, ids: &[String]) -> bool {
    let ran = machine.is_some_and(|m| {
        machine_run(m, run)
            .join(SCRIPTS)
            .join(TWEAKS_RESULT)
            .is_file()
    });
    let used = machine
        .and_then(|m| read_optional(&m.join("undo").join(WINUTIL_USED), FILE_CAP).ok()?)
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    ids.is_empty()
        || ran
            && used.is_some_and(|used| ids.iter().all(|id| used[winutil]["user"].get(id).is_some()))
}

impl<R: Runner> System<R> {
    pub fn new(
        catalog: Catalog,
        winget: Option<WinPath>,
        root: SystemRoot,
        runner: R,
        work: PathBuf,
    ) -> Self {
        System {
            catalog,
            winget,
            root,
            runner,
            work,
            install: None,
            dirs: None,
            user: None,
            settings: None,
            machine: None,
            refreshed: false,
        }
    }

    fn scripts(&self, run: &str) -> io::Result<PathBuf> {
        let dir = machine_run(&self.work, run).join(SCRIPTS);
        place(
            &dir,
            &[
                ("restore.ps1", RESTORE_SCRIPT),
                ("tweaks.ps1", TWEAKS_SCRIPT),
            ],
        )?;
        place(&dir.join("winutil"), WINUTIL_FUNCTIONS)?;
        Ok(dir)
    }

    pub fn restore(&mut self, run: &str) -> Outcome {
        let script = match self
            .scripts(run)
            .and_then(|dir| text_path(&dir.join("restore.ps1")))
        {
            Ok(script) => script,
            Err(err) => {
                return Outcome::failed(&format!(
                    "No se pudo preparar el script del punto de restauración: {err}"
                ));
            }
        };
        let cmd = powershell(&self.root, &script, &[]);
        match self.runner.run(&cmd, INSTALL_TIMEOUT) {
            Err(err) => launch_failed(&cmd, &err),
            Ok(result) if result.timed_out => timed_out(result, INSTALL_TIMEOUT),
            Ok(result) if result.code == Some(0) => Outcome {
                code: Some(0),
                tail: result.tail,
                ..Outcome::new(StepStatus::Ok)
            },
            Ok(result) => {
                let mut tail = result.tail;
                tail.push(
                    "No se pudo crear el punto de restauración. Comprueba que la Protección del sistema esté activada en la unidad de Windows."
                        .to_owned(),
                );
                Outcome {
                    code: result.code.map(i64::from),
                    tail,
                    ..Outcome::new(StepStatus::Failed)
                }
            }
        }
    }

    pub fn tweaks(&mut self, run: &str, step: &str, level: TweakLevel, pass: Pass) -> Outcome {
        let levels = TweakLevels::embedded();
        let defs = match definitions(WINUTIL_TWEAKS) {
            Ok(defs) => defs,
            Err(err) => {
                return Outcome::failed(&format!("No se pudo leer tweaks.json de WinUtil: {err}"));
            }
        };
        if let Some(err) = levels.check(&defs, WINUTIL_FUNCTIONS).first() {
            return Outcome::failed(&format!("Los ajustes no pasan la revisión: {err}"));
        }
        let jobs = [Pass::Machine, Pass::User].map(|p| levels.job(&defs, level, p));
        let [Ok(machine), Ok(user)] = &jobs else {
            return Outcome::failed("No se pudo preparar los ajustes.");
        };
        let mut job = if pass == Pass::Machine {
            machine.clone()
        } else {
            user.clone()
        };
        job["winget"] = self
            .winget
            .as_ref()
            .map_or(Value::Null, |w| Value::from(w.as_str()));
        let ids: Vec<String> = job["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        if pass == Pass::User
            && !saved_for_user(self.machine.as_deref(), run, &levels.winutil, &ids)
        {
            return Outcome::failed(
                "No se aplicaron los ajustes de tu usuario: la parte de administrador no guardó cómo deshacerlos.",
            );
        }
        let run_dir = machine_run(&self.work, run);
        let prepared = self.scripts(run).and_then(|dir| {
            let job_file = dir.join(TWEAKS_JOB);
            let result_file = dir.join(TWEAKS_RESULT);
            let bytes = serde_json::to_vec(&job).map_err(io::Error::other)?;
            write_atomic(&job_file, &bytes)?;
            remove_stale(&result_file)?;
            if pass == Pass::Machine {
                keep_for_undo(
                    &self.work.join("undo"),
                    &levels.winutil,
                    [(Pass::Machine, machine), (Pass::User, user)],
                )?;
            }
            let args = vec![
                "-Job".to_owned(),
                text_path(&job_file)?,
                "-Result".to_owned(),
                text_path(&result_file)?,
                "-Logs".to_owned(),
                text_path(&run_dir)?,
            ];
            Ok((text_path(&dir.join("tweaks.ps1"))?, args, result_file))
        });
        let (script, args, result_file) = match prepared {
            Ok(prepared) => prepared,
            Err(err) => {
                return Outcome::failed(&format!("No se pudo preparar los ajustes: {err}"));
            }
        };
        let cmd = powershell(&self.root, &script, &args);
        let result = self.runner.run(&cmd, INSTALL_TIMEOUT);
        let (started, ok, no_defender, unread) = match read_result(&result_file, &ids) {
            Ok((started, ok, no_defender)) => (started, ok, no_defender, None),
            Err(err) => (
                ids.clone(),
                Vec::new(),
                Vec::new(),
                Some(format!(
                    "No se pudo leer el resultado de los ajustes: {err}. Se guardan todos para poder deshacerlos."
                )),
            ),
        };
        let ran: Vec<_> = levels
            .level(level)
            .into_iter()
            .filter(|t| started.contains(&t.id))
            .collect();
        let mut undo = Vec::new();
        for undoable in [true, false] {
            let ids: Vec<String> = ran
                .iter()
                .filter(|t| (t.undo != Undo::No) == undoable)
                .map(|t| t.id.clone())
                .collect();
            if !ids.is_empty() {
                undo.push(UndoEntry::Tweaks {
                    run: run.to_owned(),
                    step: step.to_owned(),
                    ids,
                    winutil: levels.winutil.clone(),
                    undoable,
                });
            }
        }
        let mut outcome = match result {
            Err(err) => launch_failed(&cmd, &err),
            Ok(result) if result.timed_out => timed_out(result, INSTALL_TIMEOUT),
            Ok(result) => Outcome {
                code: result.code.map(i64::from),
                tail: result.tail,
                ..Outcome::new(if result.code == Some(0) {
                    StepStatus::Ok
                } else {
                    StepStatus::Failed
                })
            },
        };
        let missed: Vec<&str> = levels
            .level(level)
            .into_iter()
            .filter(|t| ids.contains(&t.id) && !ok.contains(&t.id))
            .map(|t| t.name.as_str())
            .collect();
        outcome.tail.extend(unread);
        outcome.tail.extend(
            levels
                .level(level)
                .into_iter()
                .filter(|t| no_defender.contains(&t.id))
                .map(|t| {
                    format!(
                        "Defender no está en este PC: se saltó su parte de «{}».",
                        t.name
                    )
                }),
        );
        if !missed.is_empty() {
            outcome.status = StepStatus::Failed;
            outcome.tail.push(format!(
                "El registro de WinUtil está en {}.",
                run_dir.join("logs").display()
            ));
            outcome
                .tail
                .push(format!("No se aplicaron: {}.", missed.join(", ")));
        }
        outcome.undo = undo;
        outcome
    }

    pub fn msi(&mut self, msi: &str, log: &str) -> Outcome {
        let cmd = msiexec(&self.root, msi, log);
        match self.runner.run(&cmd, INSTALL_TIMEOUT) {
            Err(err) => launch_failed(&cmd, &err),
            Ok(result) if result.timed_out => timed_out(result, INSTALL_TIMEOUT),
            Ok(result) => {
                let status = match result.code {
                    Some(0) => StepStatus::Ok,
                    Some(3010 | 1641) => StepStatus::RebootNeeded,
                    Some(1638) => StepStatus::AlreadyDone,
                    _ => StepStatus::Failed,
                };
                Outcome {
                    status,
                    code: result.code.map(i64::from),
                    tail: result.tail,
                    undo: Vec::new(),
                }
            }
        }
    }

    fn winget(&mut self, src: &Source, attempt: &Attempt) -> Outcome {
        let earlier = match attempt.earlier() {
            Ok(earlier) => earlier,
            Err(err) => {
                return Outcome::failed(&format!("No se pudo leer el registro de intentos: {err}"));
            }
        };
        let done = if earlier {
            StepStatus::Ok
        } else {
            StepStatus::AlreadyDone
        };
        let Some(winget) = self.winget.clone() else {
            return Outcome::failed(
                r"No se encontró winget (Instalador de aplicaciones) en Program Files\WindowsApps.",
            );
        };
        let (Some(list), Some(install)) = (winget_list(&winget, src), winget_install(&winget, src))
        else {
            return Outcome::failed("Esta app no se instala con winget.");
        };
        if !self.refreshed {
            self.refreshed = true;
            let _ = self
                .runner
                .run(&winget_source_update(&winget), LIST_TIMEOUT);
        }
        if let Ok(found) = self.runner.run(&list, LIST_TIMEOUT)
            && found.code == Some(0)
        {
            return Outcome {
                code: Some(0),
                tail: found.tail,
                ..Outcome::new(done)
            };
        }
        if let Err(err) = attempt.mark() {
            return Outcome::failed(&format!(
                "No se pudo apuntar el intento de instalación: {err}"
            ));
        }
        let mut result = match self.runner.run(&install, INSTALL_TIMEOUT) {
            Err(err) => return launch_failed(&install, &err),
            Ok(result) if result.timed_out => return timed_out(result, INSTALL_TIMEOUT),
            Ok(result) => result,
        };
        if let Some(machine) = winget_install_machine(&winget, src)
            && result.code.is_some_and(user_scope_refused)
        {
            let mut tail = std::mem::take(&mut result.tail);
            tail.push(SCOPE_RETRY.to_owned());
            result = match self.runner.run(&machine, INSTALL_TIMEOUT) {
                Err(err) => {
                    tail.extend(launch_failed(&machine, &err).tail);
                    return Outcome {
                        tail,
                        ..Outcome::new(StepStatus::Failed)
                    };
                }
                Ok(retry) => CmdResult {
                    tail: [tail, retry.tail].concat(),
                    ..retry
                },
            };
            if result.timed_out {
                return timed_out(result, INSTALL_TIMEOUT);
            }
        }
        let Some(code) = result.code else {
            return Outcome {
                tail: result.tail,
                ..Outcome::failed("winget terminó sin código de salida.")
            };
        };
        let found = classify(code);
        let status = match found.class {
            WingetClass::Ok => StepStatus::Ok,
            WingetClass::Reboot => StepStatus::RebootNeeded,
            WingetClass::AlreadyInstalled => done,
            WingetClass::Failed => StepStatus::Failed,
        };
        let mut tail = result.tail;
        if status == StepStatus::Failed {
            tail.push(found.text.map_or_else(
                || format!("winget devolvió el código {code:#010x}."),
                str::to_owned,
            ));
        }
        Outcome {
            status,
            code: Some(i64::from(code)),
            tail,
            undo: Vec::new(),
        }
    }
}

impl<R: Runner> Executor for System<R> {
    fn run(&mut self, run: &str, step: &Step, attempt: &Attempt) -> Outcome {
        let id = match &step.action {
            StepAction::SelfInstall => {
                return self_install(
                    &mut self.runner,
                    &self.root,
                    self.install.as_ref(),
                    &self.work,
                    run,
                    &step.id,
                );
            }
            StepAction::RestorePoint => return self.restore(run),
            StepAction::Tweaks(level) => {
                return self.tweaks(run, &step.id, *level, Pass::Machine);
            }
            StepAction::TweaksUser(level) => return self.tweaks(run, &step.id, *level, Pass::User),
            StepAction::Scoop => return self.scoop_setup(run),
            StepAction::Config { item, actions } => return self.config(run, step, item, actions),
            StepAction::Summary => return Outcome::new(StepStatus::Ok),
            StepAction::Assoc(list) => return assoc_by_hand(&self.catalog, list),
            StepAction::Install(id) => id,
            StepAction::Drivers(ids) => return self.drivers(run, Some(ids)),
            StepAction::DriversAll => return self.drivers(run, None),
            StepAction::AppxRemove(names) => return self.appx(run, &step.id, names),
            _ => {
                return Outcome::failed("Este paso llega en una versión posterior de WinOSRust.");
            }
        };
        let Some((app, source)) = self
            .catalog
            .apps
            .iter()
            .find(|a| &a.id == id)
            .and_then(|a| Some((a.clone(), a.source.clone()?)))
        else {
            return Outcome::failed(&format!("La app «{id}» no está en el catálogo."));
        };
        match source {
            Source::Winget { .. } | Source::Msstore { .. } => self.winget(&source, attempt),
            Source::Github {
                scope: Scope::User, ..
            } => self.user_github(run, step, &app, &source, attempt),
            Source::Github { .. } | Source::Vendor { .. } => {
                self.fetched(run, &step.id, &app, &source, attempt)
            }
            Source::Scoop { bucket, name } => self.scoop_app(run, step, bucket, &name, attempt),
            Source::Script { .. } => self.script_source(run, &app, &source, attempt),
            Source::Winrust { component } => self.winrust(run, step, component, attempt),
            _ => Outcome::failed(
                "Este tipo de instalación llega en una versión posterior de WinOSRust.",
            ),
        }
    }
}
