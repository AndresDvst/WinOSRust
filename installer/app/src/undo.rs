use std::fs;
use std::path::Path;
use std::thread;
use std::time::SystemTime;

use winosrust_core::appx;
use winosrust_core::catalog::Hive;
use winosrust_core::state::UndoEntry;
use winosrust_core::undo::{UndoPlan, UndoResult};
use winosrust_worker::undo::{UNDO_RESULT, planned, undo_user, worker_results};

use crate::live::{Host, Launched, machine_root};

pub const NONE: &str = "No hay un registro de deshacer de confianza en este equipo.";
pub const NOTHING: &str = "No queda nada que deshacer.";
pub const DENIED: &str =
    "Sin permiso de administrador no se deshace lo del equipo; lo de tu cuenta ya se deshizo.";
pub use winosrust_worker::undo::LEFT;

pub const INSTALLING: &str = "Espera a que termine la instalación antes de deshacer.";
pub const UNDOING_NOW: &str = "Espera a que termine Deshacer antes de seguir con la instalación.";
pub const CRASHED: &str =
    "Deshacer se detuvo por un fallo inesperado. Revisa el registro y vuelve a intentarlo.";
pub const NO_RESULT: &str =
    "El proceso de administrador no dejó el resultado de Deshacer. Revisa el registro.";

pub const NO_SID: &str =
    "No se pudo saber qué cuenta de Windows eres, así que lo de tu cuenta no se deshace";

pub fn preview(host: &dyn Host) -> Result<UndoPlan, String> {
    let machine = machine_root(host).ok_or(NONE)?;
    planned(&machine, host.user_sid().ok().as_deref()).map_err(|err| err.to_string())
}

pub fn describe(entry: &UndoEntry) -> String {
    match entry {
        UndoEntry::Tweaks { ids, .. } => format!("Ajustes de WinUtil: {}", ids.join(", ")),
        UndoEntry::Winrust { component, .. } => format!("Pieza de WinRust: {}", component.id()),
        UndoEntry::Registry {
            hive, key, name, ..
        } => {
            let hive = match hive {
                Hive::Hklm => "HKLM",
                Hive::Hkcu => "HKCU",
            };
            format!("Registro: {hive}\\{key}\\{name}")
        }
        UndoEntry::File { path, .. } => format!("Archivo: {path}"),
        UndoEntry::Assoc { .. } => "Las asociaciones de archivos de antes".to_owned(),
        UndoEntry::SelfInstall { exe, .. } => format!("WinOSRust instalado en {exe}"),
        UndoEntry::Appx { names, .. } => {
            let names: Vec<&str> = names.iter().map(|n| appx::display(n)).collect();
            format!("Apps preinstaladas quitadas: {}", names.join(", "))
        }
        UndoEntry::App { step, .. } | UndoEntry::Uninstall { step, .. } => {
            format!("App instalada por WinOSRust: {}", app_id(step))
        }
        UndoEntry::Scoop { app, .. } => format!("App de scoop: {app}"),
    }
}

fn app_id(step: &str) -> &str {
    step.split_once(':').map_or(step, |(_, id)| id)
}

pub fn cannot((entry, why): &(UndoEntry, &str)) -> String {
    format!("{}. {why}", describe(entry))
}

fn report(results: &[UndoResult], lines: &mut Vec<String>) {
    for result in results {
        let what = describe(&result.entry.entry);
        let tail = result.tail.join(" ");
        if !result.ok {
            lines.push(format!("No se pudo deshacer «{what}»: {tail}"));
        } else if tail.contains(LEFT) {
            lines.push(format!("Se dejó «{what}» como estaba: {tail}"));
        }
    }
}

fn written(machine: &Path) -> Option<SystemTime> {
    fs::metadata(machine.join(UNDO_RESULT))
        .and_then(|meta| meta.modified())
        .ok()
}

pub fn run(host: &dyn Host) -> Vec<String> {
    let plan = match preview(host) {
        Ok(plan) => plan,
        Err(text) => return vec![text],
    };
    if plan.steps.is_empty() {
        return vec![NOTHING.to_owned()];
    }
    let machine = host.machine();
    let mut lines = Vec::new();
    let mut results = match host.user_sid() {
        Ok(sid) => match undo_user(&machine, &host.user_root(), &mut *host.undoer(), &sid) {
            Ok(results) => results,
            Err(err) => {
                lines.push(err.to_string());
                Vec::new()
            }
        },
        Err(err) => {
            lines.push(format!("{NO_SID} ({err})."));
            Vec::new()
        }
    };
    let before = written(&machine);
    match host.launch_undo() {
        Launched::Running(alive) => {
            while alive() {
                thread::sleep(host.poll());
            }
            match worker_results(&machine) {
                Ok(Some(worker)) if written(&machine) != before => results.extend(worker),
                Ok(_) => lines.push(NO_RESULT.to_owned()),
                Err(err) => lines.push(format!("{NO_RESULT} ({err})")),
            }
        }
        Launched::Denied => lines.push(DENIED.to_owned()),
        Launched::Failed(text) => lines.push(format!(
            "No se pudo abrir el proceso de administrador: {text}"
        )),
    }
    report(&results, &mut lines);
    let ok = results.iter().filter(|r| r.ok).count();
    lines.push(format!(
        "Deshacer terminó: {ok} de {} cambios vuelven a como estaban.",
        plan.steps.len()
    ));
    lines
}
