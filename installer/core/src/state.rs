use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::catalog::{Action, Catalog, Hive, RegType, Source, WinrustComponent};
use crate::plan::{Plan, Process, Step, StepAction};
use crate::rules::{ItemId, Selection, TweakLevel};
use crate::run::{Event, Log, StepStatus};
use crate::tweaks::TweakLevels;
use crate::undo::sha256_hex;
pub use crate::undo::{UndoPlan, undo_plan};

pub const SCHEMA: u32 = 1;

pub fn backup_name(sha256: &str) -> String {
    format!(r"backups\{sha256}.bak")
}

pub const VALUE_CAP: usize = 1024;
pub const ENV_KEY: &str = "Environment";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Installed,
    Once,
    Iso,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Winget,
    Msstore,
    Github,
    Scoop,
    Vendor,
    Winrust,
    Script,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installed {
    pub source: SourceKind,
    pub run: String,
    #[serde(default)]
    pub preexisting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pending {
    pub run: String,
    pub reboot: bool,
    pub boot: String,
    pub temp_exe: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub schema: u32,
    pub mode: Mode,
    pub catalog_version: String,
    pub selection: Selection,
    #[serde(default)]
    pub installed: BTreeMap<ItemId, Installed>,
    #[serde(default)]
    pub owners: BTreeMap<String, ItemId>,
    #[serde(default)]
    pub assoc: BTreeMap<String, ItemId>,
    #[serde(default)]
    pub tweaks: Vec<String>,
    #[serde(default)]
    pub appx_removed: BTreeSet<String>,
    #[serde(default)]
    pub winrust: BTreeSet<ItemId>,
    #[serde(default)]
    pub applied: Applied,
    pub pending: Option<Pending>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Applied {
    #[serde(default)]
    pub tweak_level: Option<TweakLevel>,
    #[serde(default)]
    pub drivers: BTreeSet<ItemId>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum UndoEntry {
    Tweaks {
        run: String,
        step: String,
        ids: Vec<String>,
        winutil: String,
        #[serde(default = "yes")]
        undoable: bool,
    },
    Winrust {
        run: String,
        step: String,
        component: WinrustComponent,
    },
    Registry {
        run: String,
        step: String,
        hive: Hive,
        key: String,
        name: String,
        #[serde(rename = "type")]
        value_type: RegType,
        before: Option<String>,
        after: Option<String>,
        owner: ItemId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<ItemId>,
    },
    File {
        run: String,
        step: String,
        path: String,
        before: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        written: Option<String>,
        owner: ItemId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<ItemId>,
    },
    Assoc {
        run: String,
        step: String,
        before: String,
    },
    Appx {
        run: String,
        step: String,
        names: Vec<String>,
        undoable: bool,
    },
    SelfInstall {
        run: String,
        step: String,
        exe: String,
        shortcut: String,
        key: String,
    },
    App {
        run: String,
        step: String,
        #[serde(default)]
        paths: Vec<String>,
        product: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
    },
    Scoop {
        run: String,
        step: String,
        app: String,
    },
    Uninstall {
        run: String,
        step: String,
        key: String,
        command: String,
        quiet: bool,
    },
}

impl UndoEntry {
    pub fn run(&self) -> &str {
        match self {
            UndoEntry::Tweaks { run, .. }
            | UndoEntry::Winrust { run, .. }
            | UndoEntry::Registry { run, .. }
            | UndoEntry::File { run, .. }
            | UndoEntry::Assoc { run, .. }
            | UndoEntry::Appx { run, .. }
            | UndoEntry::SelfInstall { run, .. }
            | UndoEntry::App { run, .. }
            | UndoEntry::Scoop { run, .. }
            | UndoEntry::Uninstall { run, .. } => run,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            UndoEntry::Tweaks { .. } => "tweaks",
            UndoEntry::Winrust { .. } => "winrust",
            UndoEntry::Registry { .. } => "registry",
            UndoEntry::File { .. } => "file",
            UndoEntry::Assoc { .. } => "assoc",
            UndoEntry::Appx { .. } => "appx",
            UndoEntry::SelfInstall { .. } => "selfinstall",
            UndoEntry::App { .. } => "app",
            UndoEntry::Scoop { .. } => "scoop",
            UndoEntry::Uninstall { .. } => "uninstall",
        }
    }

    pub fn step(&self) -> &str {
        match self {
            UndoEntry::Tweaks { step, .. }
            | UndoEntry::Winrust { step, .. }
            | UndoEntry::Registry { step, .. }
            | UndoEntry::File { step, .. }
            | UndoEntry::Assoc { step, .. }
            | UndoEntry::Appx { step, .. }
            | UndoEntry::SelfInstall { step, .. }
            | UndoEntry::App { step, .. }
            | UndoEntry::Scoop { step, .. }
            | UndoEntry::Uninstall { step, .. } => step,
        }
    }

    pub fn undoable(&self) -> bool {
        match self {
            UndoEntry::Tweaks { undoable, .. } | UndoEntry::Appx { undoable, .. } => *undoable,
            _ => true,
        }
    }

    pub fn why_not(&self) -> &'static str {
        match self {
            UndoEntry::App { .. } | UndoEntry::Uninstall { .. } => {
                "Las apps instaladas se quedan. Si quieres quitarla, desinstálala desde Configuración › Aplicaciones."
            }
            UndoEntry::Appx { .. } => {
                "Las apps de Windows quitadas no vuelven desde aquí. Reinstálala desde la Microsoft Store."
            }
            UndoEntry::Scoop { .. } => {
                "Las apps de scoop se quedan. Si quieres quitarla, ejecuta «scoop uninstall» con su nombre en una terminal."
            }
            UndoEntry::Tweaks { .. } => "WinUtil no trae forma de deshacer este ajuste del todo.",
            _ => "",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UndoRecord {
    schema: u32,
    #[serde(default)]
    entries: Vec<Recorded>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    undone: Vec<Recorded>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recorded {
    pub from: Process,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sid: Option<String>,
    #[serde(flatten)]
    pub entry: UndoEntry,
}

impl Default for UndoRecord {
    fn default() -> Self {
        UndoRecord::new()
    }
}

impl UndoRecord {
    pub fn new() -> UndoRecord {
        UndoRecord {
            schema: SCHEMA,
            entries: Vec::new(),
            undone: Vec::new(),
        }
    }

    pub fn schema(&self) -> u32 {
        self.schema
    }

    pub fn entries(&self) -> Vec<UndoEntry> {
        self.entries.iter().map(|r| r.entry.clone()).collect()
    }

    pub fn recorded(&self) -> &[Recorded] {
        &self.entries
    }

    pub fn undone(&self) -> &[Recorded] {
        &self.undone
    }

    pub fn park(&mut self, pieces: Vec<Recorded>, mut keep: impl FnMut(&Recorded) -> bool) {
        self.undone.retain(&mut keep);
        for piece in pieces {
            if !self.undone.contains(&piece) {
                self.undone.push(piece);
            }
        }
    }

    pub fn retain(&mut self, keep: impl FnMut(&Recorded) -> bool) {
        self.entries.retain(keep);
    }

    pub fn push(&mut self, from: Process, entry: UndoEntry) {
        if !self
            .entries
            .iter()
            .any(|r| r.sid.is_none() && r.entry == entry)
        {
            self.entries.push(Recorded {
                from,
                sid: None,
                entry,
            });
        }
    }

    pub fn sign(&mut self, start: usize, sid: &str) {
        for recorded in self.entries.iter_mut().skip(start) {
            if recorded.from == Process::User && recorded.sid.is_none() {
                recorded.sid = Some(sid.to_owned());
            }
        }
        let mut at = start;
        while at < self.entries.len() {
            let (seen, rest) = self.entries.split_at(at);
            if seen
                .iter()
                .any(|r| r.sid == rest[0].sid && r.entry == rest[0].entry)
            {
                self.entries.remove(at);
            } else {
                at += 1;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    NoSchema,
    TooNew(u32),
    WrongStep { step: String, entry: String },
    UnknownStep(String),
    Forbidden { step: String, entry: String },
    WrongProcess(String),
    Invalid(String),
}

impl StateError {
    pub fn text(&self) -> String {
        match self {
            StateError::NoSchema => {
                "Estos datos no dicen su versión de esquema: no se pueden leer.".to_owned()
            }
            StateError::TooNew(found) => format!(
                "Estos datos son de una versión más nueva de WinOSRust (esquema {found}). Descarga la última versión."
            ),
            StateError::WrongStep { step, .. } => {
                format!("El paso «{step}» devolvió un registro de deshacer que no es suyo.")
            }
            StateError::UnknownStep(step) => {
                format!("El registro habla de un paso «{step}» que no está en el plan.")
            }
            StateError::Forbidden { step, .. } | StateError::WrongProcess(step) => {
                format!("El paso «{step}» intentó un cambio que no le corresponde: se descartó.")
            }
            StateError::Invalid(_) => {
                "Los datos guardados están dañados y no se pueden leer.".to_owned()
            }
        }
    }
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::NoSchema => write!(f, "no schema version"),
            StateError::TooNew(found) => write!(f, "schema {found} is newer than {SCHEMA}"),
            StateError::WrongStep { step, entry } => {
                write!(f, "step {step} returned an undo entry for {entry}")
            }
            StateError::UnknownStep(step) => write!(f, "step {step} is not in the plan"),
            StateError::Forbidden { step, entry } => {
                write!(f, "user step {step} cannot record a {entry} undo entry")
            }
            StateError::WrongProcess(step) => {
                write!(f, "step {step} does not run in the process that owns it")
            }
            StateError::Invalid(message) => write!(f, "invalid JSON: {message}"),
        }
    }
}

impl std::error::Error for StateError {}

impl SourceKind {
    pub fn of(source: &Source) -> Option<SourceKind> {
        match source {
            Source::Winget { .. } => Some(SourceKind::Winget),
            Source::Msstore { .. } => Some(SourceKind::Msstore),
            Source::Github { .. } => Some(SourceKind::Github),
            Source::Scoop { .. } => Some(SourceKind::Scoop),
            Source::Vendor { .. } => Some(SourceKind::Vendor),
            Source::Winrust { .. } => Some(SourceKind::Winrust),
            Source::Script { .. } => Some(SourceKind::Script),
            Source::Builtin {} | Source::Feature {} => None,
        }
    }

    pub fn uninstallable(self) -> bool {
        matches!(
            self,
            SourceKind::Winget | SourceKind::Msstore | SourceKind::Scoop
        )
    }
}

impl State {
    pub fn new(mode: Mode, catalog_version: &str, selection: Selection) -> State {
        State {
            schema: SCHEMA,
            mode,
            catalog_version: catalog_version.to_owned(),
            selection,
            installed: BTreeMap::new(),
            owners: BTreeMap::new(),
            assoc: BTreeMap::new(),
            tweaks: Vec::new(),
            appx_removed: BTreeSet::new(),
            winrust: BTreeSet::new(),
            applied: Applied::default(),
            pending: None,
        }
    }
}

pub fn check_schema(schema: u32) -> Result<(), StateError> {
    match schema {
        0 => Err(StateError::NoSchema),
        s if s > SCHEMA => Err(StateError::TooNew(s)),
        _ => Ok(()),
    }
}

fn checked<'p>(plan: &'p Plan, from: Process, event: &Event) -> Result<&'p Step, StateError> {
    let step = plan
        .steps
        .iter()
        .find(|s| s.id == event.step)
        .ok_or_else(|| StateError::UnknownStep(event.step.clone()))?;
    if step.process != from {
        return Err(StateError::WrongProcess(event.step.clone()));
    }
    if let Some(foreign) = event.undo.iter().find(|e| e.step() != event.step) {
        return Err(StateError::WrongStep {
            step: event.step.clone(),
            entry: foreign.step().to_owned(),
        });
    }
    if step.process == Process::Worker
        && let Some(bad) = event
            .undo
            .iter()
            .find(|e| matches!(e, UndoEntry::Scoop { .. } | UndoEntry::Uninstall { .. }))
    {
        return Err(StateError::Forbidden {
            step: event.step.clone(),
            entry: bad.kind().to_owned(),
        });
    }
    if step.process == Process::User {
        let actions: &[Action] = match &step.action {
            StepAction::Config { actions, .. } => actions,
            _ => &[],
        };
        let levels = TweakLevels::embedded();
        let own: Vec<&str> = match &step.action {
            StepAction::TweaksUser(level) => levels
                .level(*level)
                .into_iter()
                .map(|t| t.id.as_str())
                .collect(),
            _ => Vec::new(),
        };
        let short = |v: &Option<String>| v.as_ref().is_none_or(|v| v.len() <= VALUE_CAP);
        let allowed = |e: &UndoEntry| match e {
            UndoEntry::Tweaks { ids, winutil, .. } => {
                !own.is_empty()
                    && *winutil == levels.winutil
                    && ids.iter().all(|id| own.contains(&id.as_str()))
            }
            UndoEntry::Registry {
                hive: Hive::Hkcu,
                key,
                name,
                before,
                after,
                ..
            } => {
                short(before)
                    && short(after)
                    && actions.iter().any(|a| match a {
                        Action::Registry {
                            hive: Hive::Hkcu,
                            key: k,
                            name: n,
                            ..
                        } => k.eq_ignore_ascii_case(key) && n.eq_ignore_ascii_case(name),
                        Action::Env { name: n, .. } => {
                            key.eq_ignore_ascii_case(ENV_KEY) && n.eq_ignore_ascii_case(name)
                        }
                        _ => false,
                    })
            }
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
                saved
                    && written.as_deref().is_some_and(sha256_hex)
                    && actions
                        .iter()
                        .any(|a| matches!(a, Action::File { path: p, .. } if p == path))
            }
            UndoEntry::Scoop { .. } => matches!(step.action, StepAction::Install(_)),
            UndoEntry::Uninstall { key, command, .. } => {
                matches!(step.action, StepAction::Install(_))
                    && key.len() <= VALUE_CAP
                    && command.len() <= VALUE_CAP
            }
            _ => false,
        };
        if let Some(bad) = event.undo.iter().find(|e| !allowed(e)) {
            return Err(StateError::Forbidden {
                step: event.step.clone(),
                entry: bad.kind().to_owned(),
            });
        }
    }
    Ok(step)
}

#[allow(clippy::too_many_arguments)]
pub fn apply_event(
    state: &mut State,
    record: &mut UndoRecord,
    cat: &Catalog,
    plan: &Plan,
    log: &Log,
    from: Process,
    run: &str,
    event: &Event,
) -> Result<(), StateError> {
    let failed = event.status == StepStatus::Failed;
    if !failed && !event.status.succeeded() {
        return Ok(());
    }
    let step = checked(plan, from, event)?;
    let preexisting = event.status == StepStatus::AlreadyDone;
    for entry in &event.undo {
        if preexisting && matches!(entry, UndoEntry::Winrust { .. }) {
            continue;
        }
        record.push(from, entry.clone());
        match entry {
            UndoEntry::Tweaks { ids, .. } => {
                for id in ids {
                    if !state.tweaks.contains(id) {
                        state.tweaks.push(id.clone());
                    }
                }
            }
            UndoEntry::Appx { names, .. } => state.appx_removed.extend(names.iter().cloned()),
            _ => {}
        }
    }
    if failed {
        return Ok(());
    }
    match &step.action {
        StepAction::Tweaks(level) | StepAction::TweaksUser(level) => {
            let both = plan
                .steps
                .iter()
                .filter(|s| matches!(s.action, StepAction::Tweaks(_) | StepAction::TweaksUser(_)))
                .all(|s| {
                    s.id == event.step || log.status(&s.id).is_some_and(StepStatus::succeeded)
                });
            if both {
                state.applied.tweak_level = Some(*level);
            }
        }
        StepAction::Drivers(ids) => state.applied.drivers.extend(ids.iter().cloned()),
        _ => {}
    }
    match event.step.split_once(':') {
        Some((kind @ ("install" | "winrust"), id)) => {
            let source = cat
                .apps
                .iter()
                .find(|a| a.id == id)
                .and_then(|a| a.source.as_ref())
                .and_then(SourceKind::of);
            if let Some(source) = source {
                let entry = Installed {
                    source,
                    run: run.to_owned(),
                    preexisting,
                };
                if preexisting {
                    state.installed.entry(id.to_owned()).or_insert(entry);
                } else {
                    state.installed.insert(id.to_owned(), entry);
                }
            }
            if kind == "winrust" && !preexisting {
                state.winrust.insert(id.to_owned());
            }
        }
        Some(("uninstall", id)) => {
            state.installed.remove(id);
            state.winrust.remove(id);
            state.owners.retain(|_, owner| owner != id);
            state.assoc.retain(|_, owner| owner != id);
        }
        _ => {}
    }
    match event.step.as_str() {
        "assoc" => state.assoc = plan.assoc.iter().cloned().collect(),
        "summary" => {
            let claimed = |owner: &str| {
                let claims: Vec<&str> = plan
                    .steps
                    .iter()
                    .filter(|s| s.item() == Some(owner) && s.id.starts_with("claim"))
                    .map(|s| s.id.as_str())
                    .collect();
                (!claims.is_empty()).then(|| {
                    claims
                        .iter()
                        .all(|id| log.status(id).is_some_and(StepStatus::succeeded))
                })
            };
            state.owners = plan
                .hotkeys
                .iter()
                .filter(|h| {
                    claimed(&h.owner).unwrap_or_else(|| {
                        state.installed.contains_key(&h.owner)
                            || cat.apps.iter().find(|a| a.id == h.owner).is_some_and(|a| {
                                a.source.as_ref().and_then(SourceKind::of).is_none()
                            })
                    })
                })
                .map(|h| (h.key.clone(), h.owner.clone()))
                .collect();
            state
                .assoc
                .retain(|key, owner| plan.assoc.iter().any(|(k, o)| k == key && o == owner));
            state.pending = match state.pending.take() {
                Some(p) if p.reboot && p.boot == event.boot => Some(p),
                Some(Pending {
                    run,
                    boot,
                    temp_exe: Some(exe),
                    ..
                }) => Some(Pending {
                    run,
                    reboot: false,
                    boot,
                    temp_exe: Some(exe),
                }),
                _ => None,
            };
        }
        _ => {}
    }
    if event.status == StepStatus::RebootNeeded {
        let temp_exe = state.pending.take().and_then(|p| p.temp_exe);
        state.pending = Some(Pending {
            run: run.to_owned(),
            reboot: true,
            boot: event.boot.clone(),
            temp_exe,
        });
    }
    Ok(())
}

pub fn reconcile(state: &State, present: &BTreeSet<ItemId>) -> State {
    let gone: BTreeSet<&ItemId> = state
        .installed
        .keys()
        .filter(|id| !present.contains(*id))
        .collect();
    let mut out = state.clone();
    out.installed.retain(|id, _| !gone.contains(id));
    out.winrust.retain(|id| !gone.contains(id));
    out.owners.retain(|_, owner| !gone.contains(owner));
    out.assoc.retain(|_, owner| !gone.contains(owner));
    out
}

#[derive(Deserialize)]
struct Head {
    schema: Option<u32>,
}

fn invalid(err: serde_json::Error) -> StateError {
    StateError::Invalid(err.to_string())
}

fn from_versioned<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, StateError> {
    let head: Head = serde_json::from_slice(bytes).map_err(invalid)?;
    check_schema(head.schema.unwrap_or(0))?;
    serde_json::from_slice(bytes).map_err(invalid)
}

fn to_json<T: Serialize>(value: &T) -> Result<Vec<u8>, StateError> {
    serde_json::to_vec_pretty(value).map_err(invalid)
}

impl State {
    pub fn to_bytes(&self) -> Result<Vec<u8>, StateError> {
        to_json(self)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<State, StateError> {
        from_versioned(bytes)
    }
}

impl UndoRecord {
    pub fn to_bytes(&self) -> Result<Vec<u8>, StateError> {
        to_json(self)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<UndoRecord, StateError> {
        from_versioned(bytes)
    }
}

impl Selection {
    pub fn to_bytes(&self) -> Result<Vec<u8>, StateError> {
        to_json(self)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Selection, StateError> {
        serde_json::from_slice(bytes).map_err(invalid)
    }
}
