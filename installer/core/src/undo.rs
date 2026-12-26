use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::catalog::{Hive, RegType};
use crate::plan::Process;
use crate::state::{Recorded, State, UndoEntry, UndoRecord, VALUE_CAP, backup_name};

pub const USER_ROOTS: &[&str] = &[
    "%APPDATA%\\",
    "%LOCALAPPDATA%\\",
    "%USERPROFILE%\\",
    "%DOCUMENTS%\\",
];
pub const ASSOC_POLICY_KEY: &str = r"SOFTWARE\Policies\Microsoft\Windows\System";
pub const ASSOC_POLICY_VALUE: &str = "DefaultAssociationsConfiguration";
pub const FOREIGN: &str =
    "Lo ha hecho otra cuenta de Windows (hecho por otra cuenta): solo se deshace desde esa cuenta.";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UndoPlan {
    pub steps: Vec<UndoEntry>,
    pub worker: Vec<Recorded>,
    pub user: Vec<Recorded>,
    pub cannot: Vec<(UndoEntry, &'static str)>,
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

pub fn sha256_hex(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn product_code(code: &str) -> bool {
    let Some(inner) = code.strip_prefix('{').and_then(|c| c.strip_suffix('}')) else {
        return false;
    };
    let groups: Vec<&str> = inner.split('-').collect();
    groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12])
        && groups
            .iter()
            .all(|g| g.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn scoop_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    let drive =
        bytes.len() > 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    (drive || std::path::Path::new(path).is_absolute()) && short(path)
}

fn short(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= VALUE_CAP && !text.chars().any(char::is_control)
}

pub fn valid(from: Process, entry: &UndoEntry) -> bool {
    match entry {
        UndoEntry::Tweaks { ids, .. } => !ids.is_empty() && ids.iter().all(|id| clean_part(id)),
        UndoEntry::Winrust { .. } | UndoEntry::Appx { .. } | UndoEntry::SelfInstall { .. } => {
            from == Process::Worker
        }
        UndoEntry::Assoc { before, .. } => from == Process::Worker && assoc_file(before),
        UndoEntry::File {
            path,
            before,
            sha256,
            written,
            ..
        } => {
            let saved = match (before, sha256) {
                (None, None) => true,
                (Some(name), Some(hash)) => sha256_hex(hash) && *name == backup_name(hash),
                _ => false,
            };
            from == Process::User
                && saved
                && written.as_deref().is_none_or(sha256_hex)
                && user_file(path).is_some()
        }
        UndoEntry::App {
            paths,
            product,
            sha256,
            ..
        } => {
            from == Process::Worker
                && (!paths.is_empty() || product.is_some())
                && paths.iter().all(|p| absolute(p))
                && product.as_deref().is_none_or(product_code)
                && sha256.as_deref().is_none_or(sha256_hex)
        }
        UndoEntry::Scoop { app, .. } => from == Process::User && scoop_name(app),
        UndoEntry::Uninstall { key, command, .. } => {
            from == Process::User && clean_part(key) && key.len() <= VALUE_CAP && short(command)
        }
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
        UndoEntry::SelfInstall { .. } => {
            "WinOSRust se quita con su desinstalador, desde Configuración › Aplicaciones."
        }
        _ => "Este cambio no se puede deshacer.",
    }
}

fn owner_of(step: &str) -> Option<&str> {
    step.split_once(':').map(|(_, id)| id)
}

fn piece_of(recorded: &Recorded) -> Option<&str> {
    match (&recorded.entry, recorded.from) {
        (UndoEntry::Winrust { step, .. } | UndoEntry::App { step, .. }, Process::Worker)
        | (UndoEntry::Scoop { step, .. } | UndoEntry::Uninstall { step, .. }, Process::User) => {
            owner_of(step)
        }
        _ => None,
    }
}

fn pieces(record: &UndoRecord) -> BTreeSet<String> {
    record
        .recorded()
        .iter()
        .chain(record.undone())
        .filter_map(piece_of)
        .map(str::to_owned)
        .collect()
}

fn tied(entry: &UndoEntry) -> Vec<&str> {
    match entry {
        UndoEntry::Registry { owner, target, .. } | UndoEntry::File { owner, target, .. } => {
            std::iter::once(owner)
                .chain(target)
                .map(String::as_str)
                .collect()
        }
        _ => Vec::new(),
    }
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
        | UndoEntry::Appx { .. }
        | UndoEntry::App { .. }
        | UndoEntry::Scoop { .. }
        | UndoEntry::Uninstall { .. } => true,
        UndoEntry::SelfInstall { .. } => false,
    }
}

fn foreign(recorded: &Recorded, me: Option<&str>) -> bool {
    recorded.from == Process::User && (me.is_none() || recorded.sid.as_deref() != me)
}

pub fn undo_plan(record: &UndoRecord, me: Option<&str>) -> UndoPlan {
    let pieces = pieces(record);
    let mut plan = UndoPlan::default();
    for recorded in record.recorded().iter().rev() {
        let Recorded { from, entry, .. } = recorded;
        if !ours(&pieces, entry) {
            continue;
        }
        if !valid(*from, entry) {
            plan.invalid.push(entry.clone());
        } else if foreign(recorded, me) {
            plan.cannot.push((entry.clone(), FOREIGN));
        } else if !entry.undoable() {
            plan.cannot.push((entry.clone(), why(entry)));
        } else {
            plan.steps.push(entry.clone());
            match from {
                Process::Worker => plan.worker.push(recorded.clone()),
                Process::User => plan.user.push(recorded.clone()),
            }
        }
    }
    plan
}

pub fn accepted(record: &UndoRecord, results: &[UndoResult], me: Option<&str>) -> Vec<Recorded> {
    let mut out: Vec<Recorded> = Vec::new();
    for result in results {
        let entry = &result.entry;
        if result.ok
            && entry.from == Process::User
            && !foreign(entry, me)
            && record.recorded().contains(entry)
            && !out.contains(entry)
        {
            out.push(entry.clone());
        }
    }
    out
}

fn drop_app(state: &mut State, id: &str) {
    state.winrust.remove(id);
    state.installed.remove(id);
    state.owners.retain(|_, owner| owner != id);
    state.assoc.retain(|_, owner| owner != id);
}

pub fn forget(
    state: &mut State,
    record: &mut UndoRecord,
    done: &[Recorded],
    me: Option<&str>,
) -> bool {
    let before = undo_plan(record, me);
    let pending: BTreeSet<String> = record
        .recorded()
        .iter()
        .filter(|r| !done.contains(r))
        .flat_map(|r| tied(&r.entry))
        .map(str::to_owned)
        .collect();
    let tying = |r: &Recorded| piece_of(r).is_some_and(|id| pending.contains(id));
    let parked: Vec<Recorded> = record
        .recorded()
        .iter()
        .filter(|r| done.contains(r) && tying(r))
        .cloned()
        .collect();
    for Recorded { entry, .. } in done {
        match entry {
            UndoEntry::Tweaks { ids, .. } => {
                state.tweaks.retain(|id| !ids.contains(id));
                state.applied.tweak_level = None;
            }
            UndoEntry::Winrust { step, .. }
            | UndoEntry::App { step, .. }
            | UndoEntry::Scoop { step, .. }
            | UndoEntry::Uninstall { step, .. } => {
                if let Some(id) = owner_of(step) {
                    drop_app(state, id);
                }
            }
            UndoEntry::Assoc { .. } => state.assoc.clear(),
            UndoEntry::Registry { .. }
            | UndoEntry::File { .. }
            | UndoEntry::Appx { .. }
            | UndoEntry::SelfInstall { .. } => {}
        }
    }
    record.park(parked, tying);
    record.retain(|r| !done.contains(r));
    let left = undo_plan(record, me);
    before
        .worker
        .iter()
        .chain(&before.user)
        .all(|r| done.contains(r))
        && left.steps.is_empty()
        && left.invalid.is_empty()
        && !record.recorded().iter().any(|r| foreign(r, me))
}
