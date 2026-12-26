use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::catalog::{Hive, RegType};
use crate::plan::Process;
use crate::state::{Recorded, State, UndoEntry, UndoRecord};

pub const USER_ROOTS: &[&str] = &["%APPDATA%\\", "%LOCALAPPDATA%\\"];
pub const ASSOC_POLICY_KEY: &str = r"SOFTWARE\Policies\Microsoft\Windows\System";
pub const ASSOC_POLICY_VALUE: &str = "DefaultAssociationsConfiguration";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UndoPlan {
    pub steps: Vec<UndoEntry>,
    pub worker: Vec<UndoEntry>,
    pub user: Vec<UndoEntry>,
    pub cannot: Vec<UndoEntry>,
    pub invalid: Vec<UndoEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UndoResult {
    pub entry: Recorded,
    pub ok: bool,
    #[serde(default)]
    pub tail: Vec<String>,
}

fn clean_part(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && !part.chars().any(|c| {
            c.is_control() || matches!(c, '/' | ':' | '%' | '*' | '?' | '"' | '<' | '>' | '|')
        })
}

pub fn clean_key(key: &str) -> bool {
    key.split('\\').all(clean_part)
}

pub fn user_file(path: &str) -> Option<(&'static str, Vec<&str>)> {
    let (root, rest) = USER_ROOTS
        .iter()
        .find_map(|root| Some((*root, path.strip_prefix(root)?)))?;
    let parts: Vec<&str> = rest.split('\\').collect();
    parts.iter().all(|p| clean_part(p)).then_some((root, parts))
}

pub fn assoc_file(before: &str) -> bool {
    clean_part(before) && before.to_ascii_lowercase().ends_with(".xml")
}

fn value_ok(value_type: RegType, value: Option<&str>) -> bool {
    match (value_type, value) {
        (RegType::Dword, Some(v)) => v.parse::<u32>().is_ok(),
        _ => true,
    }
}

pub fn valid(from: Process, entry: &UndoEntry) -> bool {
    match entry {
        UndoEntry::Tweaks { ids, .. } => !ids.is_empty() && ids.iter().all(|id| clean_part(id)),
        UndoEntry::Winrust { .. } | UndoEntry::Appx { .. } | UndoEntry::SelfInstall { .. } => {
            from == Process::Worker
        }
        UndoEntry::Assoc { before, .. } => from == Process::Worker && assoc_file(before),
        UndoEntry::File { path, .. } => from == Process::User && user_file(path).is_some(),
        UndoEntry::Registry {
            hive,
            key,
            name,
            value_type,
            before,
            after,
            ..
        } => {
            let side = match hive {
                Hive::Hklm => Process::Worker,
                Hive::Hkcu => Process::User,
            };
            from == side
                && clean_key(key)
                && !name.trim().is_empty()
                && !name.chars().any(char::is_control)
                && value_ok(*value_type, before.as_deref())
                && value_ok(*value_type, after.as_deref())
        }
    }
}

pub fn why(entry: &UndoEntry) -> &'static str {
    match entry {
        UndoEntry::Appx { .. } => {
            "Las apps preinstaladas que se quitaron no vuelven con Deshacer. Se pueden volver a instalar desde la Microsoft Store."
        }
        UndoEntry::Tweaks { .. } => "WinUtil no trae cómo deshacer este ajuste del todo.",
        _ => "Este cambio no se puede deshacer.",
    }
}

fn pieces(record: &UndoRecord) -> BTreeSet<String> {
    record
        .recorded()
        .iter()
        .filter(|r| r.from == Process::Worker)
        .filter_map(|r| match &r.entry {
            UndoEntry::Winrust { step, .. } => step.strip_prefix("winrust:").map(str::to_owned),
            _ => None,
        })
        .collect()
}

fn ours(pieces: &BTreeSet<String>, entry: &UndoEntry) -> bool {
    match entry {
        UndoEntry::Registry { owner, target, .. } | UndoEntry::File { owner, target, .. } => {
            std::iter::once(owner)
                .chain(target)
                .any(|id| pieces.contains(id))
        }
        UndoEntry::Tweaks { .. }
        | UndoEntry::Winrust { .. }
        | UndoEntry::Assoc { .. }
        | UndoEntry::Appx { .. } => true,
        UndoEntry::SelfInstall { .. } => false,
    }
}

pub fn undo_plan(record: &UndoRecord) -> UndoPlan {
    let pieces = pieces(record);
    let mut plan = UndoPlan::default();
    for Recorded { from, entry } in record.recorded().iter().rev() {
        if !ours(&pieces, entry) {
            continue;
        }
        if !valid(*from, entry) {
            plan.invalid.push(entry.clone());
        } else if !entry.undoable() {
            plan.cannot.push(entry.clone());
        } else {
            plan.steps.push(entry.clone());
            match from {
                Process::Worker => plan.worker.push(entry.clone()),
                Process::User => plan.user.push(entry.clone()),
            }
        }
    }
    plan
}

pub fn accepted(record: &UndoRecord, results: &[UndoResult]) -> Vec<Recorded> {
    let mut out: Vec<Recorded> = Vec::new();
    for result in results {
        let entry = &result.entry;
        if result.ok
            && entry.from == Process::User
            && record.recorded().contains(entry)
            && !out.contains(entry)
        {
            out.push(entry.clone());
        }
    }
    out
}

pub fn forget(state: &mut State, record: &mut UndoRecord, done: &[Recorded]) -> bool {
    for Recorded { entry, .. } in done {
        match entry {
            UndoEntry::Tweaks { ids, .. } => {
                state.tweaks.retain(|id| !ids.contains(id));
                state.applied.tweak_level = None;
            }
            UndoEntry::Winrust { step, .. } => {
                if let Some(id) = step.strip_prefix("winrust:") {
                    state.winrust.remove(id);
                    state.installed.remove(id);
                    state.owners.retain(|_, owner| owner != id);
                    state.assoc.retain(|_, owner| owner != id);
                }
            }
            UndoEntry::Assoc { .. } => state.assoc.clear(),
            UndoEntry::Registry { .. }
            | UndoEntry::File { .. }
            | UndoEntry::Appx { .. }
            | UndoEntry::SelfInstall { .. } => {}
        }
    }
    record.retain(|r| !done.contains(r));
    let left = undo_plan(record);
    left.steps.is_empty() && left.invalid.is_empty()
}
