use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use winosrust_core::args::{Cmd, SystemRoot, WinPath, plugin_rollback, powershell};
use winosrust_core::atomic::write_atomic;
use winosrust_core::catalog::{Hive, RegType};
use winosrust_core::plan::Process;
use winosrust_core::state::{Recorded, State, UndoEntry, UndoRecord};
use winosrust_core::tweaks::{Pass, TWEAKS_SCRIPT, WINUTIL_FUNCTIONS};
use winosrust_core::undo::{
    ASSOC_POLICY_KEY, ASSOC_POLICY_VALUE, UndoResult, accepted, forget, undo_plan, user_file,
    valid, why,
};

use crate::WorkerError;
use crate::files::{
    FILE_CAP, ensure_dir, lock_path, plain, read_optional, record_path, state_path,
};
use crate::lock::Lock;
use crate::process::Runner;
use crate::system::{
    INSTALL_TIMEOUT, SCRIPTS, TWEAKS_JOB, TWEAKS_RESULT, WINUTIL_USED, place, read_result,
    text_path,
};

pub const LAUNCHER: &str = "plugin-launcher.exe";
pub const UNDO_RESULT: &str = "undo-result.json";
pub const USER_RESULT: &str = "result.json";
const RESULT_CAP: u64 = 4 << 20;

pub trait Values {
    fn read(&self, hive: Hive, key: &str, name: &str) -> io::Result<Option<String>>;
    fn write(
        &mut self,
        hive: Hive,
        key: &str,
        name: &str,
        kind: RegType,
        value: &str,
    ) -> io::Result<()>;
    fn delete(&mut self, hive: Hive, key: &str, name: &str) -> io::Result<()>;
}

pub trait Revert {
    fn revert(&mut self, entries: &[UndoEntry]) -> Vec<UndoResult>;
}

pub struct Undoer<R: Runner, V: Values> {
    pub runner: R,
    pub values: V,
    pub root: SystemRoot,
    pub winget: Option<WinPath>,
    pub machine: PathBuf,
    pub work: PathBuf,
    pub pass: Process,
    pub roots: Vec<(&'static str, PathBuf)>,
}

type Done = Result<Vec<String>, String>;

fn io_text(what: &str, err: &io::Error) -> String {
    format!("{what}: {err}")
}

impl<R: Runner, V: Values> Undoer<R, V> {
    fn command(&mut self, cmd: &Cmd) -> Done {
        let result = self
            .runner
            .run(cmd, INSTALL_TIMEOUT)
            .map_err(|err| format!("No se pudo ejecutar {}: {err}", cmd.program))?;
        if result.code == Some(0) && !result.timed_out {
            Ok(result.tail)
        } else {
            let mut lines = result.tail;
            lines.push(format!(
                "{} terminó con el código {}.",
                cmd.program,
                result.code.map_or("ninguno".to_owned(), |c| c.to_string())
            ));
            Err(lines.join("\n"))
        }
    }

    fn tweaks(&mut self, ids: &[String], winutil: &str) -> Done {
        let pass = match self.pass {
            Process::Worker => Pass::Machine,
            Process::User => Pass::User,
        };
        let used_file = self.machine.join("undo").join(WINUTIL_USED);
        let used: Value = read_optional(&used_file, FILE_CAP)
            .map_err(|err| io_text("No se pudo leer lo que se usó de WinUtil", &err))?
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or("No está guardado qué ajustes de WinUtil se usaron.")?;
        let pass_key = serde_json::to_value(pass)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let kept = used[winutil][pass_key.as_str()].as_object();
        let mut defs = Map::new();
        for id in ids {
            let def = kept
                .and_then(|k| k.get(id))
                .ok_or_else(|| format!("El ajuste {id} no está guardado para esta pasada."))?;
            defs.insert(id.clone(), def.clone());
        }
        let dir = self.work.join(SCRIPTS);
        let prepared = (|| -> io::Result<(String, Vec<String>, PathBuf)> {
            ensure_dir(&self.work)?;
            place(&dir, &[("tweaks.ps1", TWEAKS_SCRIPT)])?;
            place(&dir.join("winutil"), WINUTIL_FUNCTIONS)?;
            let job_file = dir.join(TWEAKS_JOB);
            let result_file = dir.join(TWEAKS_RESULT);
            let job = json!({
                "winutil": winutil,
                "pass": pass,
                "ids": ids,
                "tweaks": defs,
                "winget": self.winget.as_ref().map(WinPath::as_str),
            });
            write_atomic(
                &job_file,
                &serde_json::to_vec(&job).map_err(io::Error::other)?,
            )?;
            match fs::remove_file(&result_file) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
            let args = vec![
                "-Job".to_owned(),
                text_path(&job_file)?,
                "-Result".to_owned(),
                text_path(&result_file)?,
                "-Logs".to_owned(),
                text_path(&self.work)?,
                "-Undo".to_owned(),
            ];
            Ok((text_path(&dir.join("tweaks.ps1"))?, args, result_file))
        })();
        let (script, args, result_file) = prepared
            .map_err(|err| io_text("No se pudo preparar el deshacer de los ajustes", &err))?;
        let ran = self.command(&powershell(&self.root, &script, &args));
        let (_, ok) = read_result(&result_file, ids)
            .map_err(|err| io_text("No se pudo leer el resultado de WinUtil", &err))?;
        let missed: Vec<&String> = ids.iter().filter(|id| !ok.contains(id)).collect();
        match (ran, missed.is_empty()) {
            (Ok(lines), true) => Ok(lines),
            (Ok(_), false) | (Err(_), false) => Err(format!(
                "No se deshicieron: {}.",
                missed
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            (Err(text), true) => Err(text),
        }
    }

    fn winrust(&mut self) -> Done {
        let launcher = self.machine.join("undo").join(LAUNCHER);
        plain(&launcher).map_err(|err| io_text("No está guardado el lanzador de WinRust", &err))?;
        let program = text_path(&launcher).map_err(|err| io_text("Ruta no válida", &err))?;
        self.command(&plugin_rollback(&program))
    }

    fn registry(&mut self, entry: &UndoEntry) -> Done {
        let UndoEntry::Registry {
            hive,
            key,
            name,
            value_type,
            before,
            after,
            ..
        } = entry
        else {
            return Err("No es un valor del registro.".to_owned());
        };
        let current = self
            .values
            .read(*hive, key, name)
            .map_err(|err| io_text(&format!("No se pudo leer {key}\\{name}"), &err))?;
        if current == *before {
            return Ok(vec![format!("{key}\\{name} ya estaba como antes.")]);
        }
        if current != *after {
            return Ok(vec![format!(
                "{key}\\{name} cambió después de WinOSRust: se deja como está."
            )]);
        }
        match before {
            Some(value) => self.values.write(*hive, key, name, *value_type, value),
            None => self.values.delete(*hive, key, name),
        }
        .map_err(|err| io_text(&format!("No se pudo restaurar {key}\\{name}"), &err))?;
        Ok(vec![format!("{key}\\{name} vuelve a como estaba.")])
    }

    fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        let invalid = || format!("La ruta {path} no es válida y no se toca.");
        let (root, parts) = user_file(path).ok_or_else(invalid)?;
        let (_, base) = self
            .roots
            .iter()
            .find(|(r, _)| *r == root)
            .ok_or_else(invalid)?;
        let mut full = base.clone();
        let last = parts.len().saturating_sub(1);
        for (n, part) in parts.iter().enumerate() {
            full.push(part);
            match fs::symlink_metadata(&full) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(format!("{path} pasa por un enlace: no se toca."));
                }
                Ok(meta) if n < last && !meta.is_dir() => return Err(invalid()),
                Ok(_) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(io_text(&format!("No se pudo comprobar {path}"), &err)),
            }
        }
        plain(base).map_err(|err| io_text(&format!("No se pudo comprobar {path}"), &err))?;
        Ok(full)
    }

    fn file(&mut self, path: &str, before: Option<&str>) -> Done {
        let full = self.resolve(path)?;
        match before {
            Some(text) => {
                if let Some(dir) = full.parent() {
                    fs::create_dir_all(dir).map_err(|err| {
                        io_text(&format!("No se pudo crear la carpeta de {path}"), &err)
                    })?;
                }
                write_atomic(&full, text.as_bytes())
                    .map_err(|err| io_text(&format!("No se pudo restaurar {path}"), &err))?;
                Ok(vec![format!("{path} vuelve a como estaba.")])
            }
            None => match fs::remove_file(&full) {
                Ok(()) => Ok(vec![format!("{path} se borró.")]),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    Ok(vec![format!("{path} ya no estaba.")])
                }
                Err(err) => Err(io_text(&format!("No se pudo borrar {path}"), &err)),
            },
        }
    }

    fn assoc(&mut self, before: &str) -> Done {
        let xml = self.machine.join("undo").join(before);
        plain(&xml).map_err(|err| io_text("No están guardadas las asociaciones de antes", &err))?;
        let value = text_path(&xml).map_err(|err| io_text("Ruta no válida", &err))?;
        self.values
            .write(
                Hive::Hklm,
                ASSOC_POLICY_KEY,
                ASSOC_POLICY_VALUE,
                RegType::Sz,
                &value,
            )
            .map_err(|err| io_text("No se pudo pedir que vuelvan las asociaciones", &err))?;
        Ok(vec![
            "Las asociaciones de antes vuelven al iniciar sesión otra vez.".to_owned(),
        ])
    }
}

impl<R: Runner, V: Values> Revert for Undoer<R, V> {
    fn revert(&mut self, entries: &[UndoEntry]) -> Vec<UndoResult> {
        let mut rollback: Option<Done> = None;
        entries
            .iter()
            .map(|entry| {
                let done = if !valid(self.pass, entry) {
                    Err(
                        "Esta entrada del registro de deshacer no es válida: no se toca."
                            .to_owned(),
                    )
                } else if !entry.undoable() {
                    Err(why(entry).to_owned())
                } else {
                    match entry {
                        UndoEntry::Tweaks { ids, winutil, .. } => self.tweaks(ids, winutil),
                        UndoEntry::Winrust { .. } => {
                            rollback.get_or_insert_with(|| self.winrust()).clone()
                        }
                        UndoEntry::Registry { .. } => self.registry(entry),
                        UndoEntry::File { path, before, .. } => self.file(path, before.as_deref()),
                        UndoEntry::Assoc { before, .. } => self.assoc(before),
                        UndoEntry::Appx { .. } | UndoEntry::SelfInstall { .. } => {
                            Err(why(entry).to_owned())
                        }
                    }
                };
                let (ok, tail) = match done {
                    Ok(lines) => (true, lines),
                    Err(text) => (false, text.lines().map(str::to_owned).collect()),
                };
                UndoResult {
                    entry: Recorded {
                        from: self.pass,
                        entry: entry.clone(),
                    },
                    ok,
                    tail,
                }
            })
            .collect()
    }
}

fn read_record(machine: &Path) -> Result<UndoRecord, WorkerError> {
    match read_optional(&record_path(machine), FILE_CAP)? {
        Some(bytes) => Ok(UndoRecord::from_bytes(&bytes)?),
        None => Ok(UndoRecord::new()),
    }
}

fn read_results(path: &Path) -> Vec<UndoResult> {
    read_optional(path, RESULT_CAP)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_results(path: &Path, results: &[UndoResult]) -> Result<(), WorkerError> {
    let bytes = serde_json::to_vec_pretty(results).map_err(io::Error::other)?;
    write_atomic(path, &bytes)?;
    Ok(())
}

pub fn worker_results(machine: &Path) -> Result<Option<Vec<UndoResult>>, WorkerError> {
    match read_optional(&machine.join(UNDO_RESULT), RESULT_CAP)? {
        Some(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).map_err(io::Error::other)?,
        )),
        None => Ok(None),
    }
}

pub fn planned(machine: &Path) -> Result<winosrust_core::undo::UndoPlan, WorkerError> {
    Ok(undo_plan(&read_record(machine)?))
}

pub fn undo_user(
    machine: &Path,
    user_root: &Path,
    revert: &mut dyn Revert,
) -> Result<Vec<UndoResult>, WorkerError> {
    let plan = planned(machine)?;
    let results = revert.revert(&plan.user);
    let dir = user_root.join("undo");
    ensure_dir(&dir)?;
    write_results(&dir.join(USER_RESULT), &results)?;
    Ok(results)
}

pub fn undo_machine(
    machine: &Path,
    user_root: &Path,
    revert: &mut dyn Revert,
) -> Result<Vec<UndoResult>, WorkerError> {
    let _lock = Lock::acquire(&lock_path(machine))?;
    let mut record = read_record(machine)?;
    let mut state = match read_optional(&state_path(machine), FILE_CAP)? {
        Some(bytes) => Some(State::from_bytes(&bytes)?),
        None => None,
    };
    let plan = undo_plan(&record);
    let results = revert.revert(&plan.worker);
    let claims = read_results(&user_root.join("undo").join(USER_RESULT));
    let mut done: Vec<Recorded> = results
        .iter()
        .filter(|r| r.ok && r.entry.from == Process::Worker)
        .map(|r| r.entry.clone())
        .collect();
    done.extend(accepted(&record, &claims));
    if !done.is_empty() || plan.steps.is_empty() {
        let mut scratch = State::new(
            winosrust_core::state::Mode::Installed,
            "",
            winosrust_core::rules::Selection::default(),
        );
        let clear = forget(state.as_mut().unwrap_or(&mut scratch), &mut record, &done);
        let undo_dir = machine.join("undo");
        if clear && undo_dir.exists() {
            fs::remove_dir_all(&undo_dir)?;
        } else if undo_dir.exists() {
            write_atomic(&record_path(machine), &record.to_bytes()?)?;
        }
        if let Some(state) = &state {
            write_atomic(&state_path(machine), &state.to_bytes()?)?;
        }
    }
    write_results(&machine.join(UNDO_RESULT), &results)?;
    Ok(results)
}
