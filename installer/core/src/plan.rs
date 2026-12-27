use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::catalog::{Action, App, Flag, Format, Hive, Role, Scope, Screen, Source};
use crate::config::profile_actions;
use crate::drivers::update_id;
use crate::rules::{ItemId, Selection, TweakLevel, join};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub items: Vec<ItemId>,
    pub steps: Vec<Step>,
    pub hotkeys: Vec<HotkeyOwner>,
    pub assoc: Vec<(String, ItemId)>,
    pub manual: Vec<String>,
    pub warnings: Vec<Warning>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    pub phase: u8,
    pub process: Process,
    pub action: StepAction,
    pub deps: Vec<String>,
}

impl Step {
    pub fn item(&self) -> Option<&str> {
        match &self.action {
            StepAction::Install(id) | StepAction::Uninstall(id) => Some(id),
            StepAction::Config { item, .. } => Some(item),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Process {
    Worker,
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StepAction {
    SelfInstall,
    RestorePoint,
    Tweaks(TweakLevel),
    TweaksUser(TweakLevel),
    AppxRemove(Vec<String>),
    Drivers(Vec<String>),
    DriversAll,
    Scoop,
    Install(ItemId),
    Uninstall(ItemId),
    Config { item: ItemId, actions: Vec<Action> },
    Assoc(Vec<(String, ItemId)>),
    Summary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HotkeyOwner {
    pub key: String,
    pub role: String,
    pub owner: ItemId,
    pub released: Vec<ItemId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Warning {
    pub flag: Flag,
    pub items: Vec<ItemId>,
}

pub(crate) struct RoleOwner<'c> {
    pub role: &'c Role,
    pub owner: &'c App,
    pub others: Vec<&'c App>,
}

const WARN_FLAGS: [Flag; 4] = [Flag::SinFirmar, Flag::Joven, Flag::Privacidad, Flag::DePago];

pub(crate) fn is_assoc(key: &str) -> bool {
    key.starts_with('.') || matches!(key, "http" | "https" | "magnet" | "folders")
}

pub fn key_label(key: &str) -> String {
    match key {
        "alt-space" => "Alt+Espacio".to_owned(),
        "print-screen" => "ImpPant".to_owned(),
        "ctrl-shift-esc" => "Ctrl+Mayús+Esc".to_owned(),
        "record" => "de grabar".to_owned(),
        "media-keys" => "de las teclas multimedia".to_owned(),
        _ => key
            .split('-')
            .map(|part| {
                let mut chars = part.chars();
                chars
                    .next()
                    .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
            })
            .collect::<Vec<_>>()
            .join("+"),
    }
}

pub(crate) fn release_note(keys: &[String], loser: &str, owner: &str) -> String {
    let labels: Vec<String> = keys.iter().map(|k| key_label(k)).collect();
    let (what, it) = if labels.len() > 1 {
        ("los atajos", "los")
    } else {
        ("el atajo", "lo")
    };
    format!(
        "Desactiva {what} {} en {}: ahora {it} usa {}.",
        join(&labels),
        loser,
        owner
    )
}

pub fn assoc_note<'a>(list: &[(String, ItemId)], name: impl Fn(&str) -> Option<&'a str>) -> String {
    let mut pairs: Vec<String> = Vec::new();
    for (kind, id) in list {
        let kind = match kind.as_str() {
            "http" | "https" => "enlaces",
            "magnet" => "enlaces magnet",
            "folders" => "carpetas",
            other => other,
        };
        let pair = format!("{kind} → {}", name(id).unwrap_or(id));
        if !pairs.contains(&pair) {
            pairs.push(pair);
        }
    }
    format!(
        "Por ahora se cambian a mano en Configuración › Aplicaciones › Aplicaciones predeterminadas: {}.",
        pairs.join(", ")
    )
}

pub(crate) fn in_order(mut pending: Vec<Step>) -> Vec<Step> {
    pending.sort_by_key(|s| s.phase);
    let mut out = Vec::with_capacity(pending.len());
    while let Some(phase) = pending.first().map(|s| s.phase) {
        let next = pending
            .iter()
            .position(|s| s.phase == phase && !pending.iter().any(|p| s.deps.contains(&p.id)))
            .unwrap_or(0);
        out.push(pending.remove(next));
    }
    out
}

pub(crate) fn step(
    id: &str,
    phase: u8,
    process: Process,
    action: StepAction,
    deps: Vec<String>,
) -> Step {
    Step {
        id: id.to_owned(),
        phase,
        process,
        action,
        deps,
    }
}

pub(crate) fn installable(a: &App) -> bool {
    !matches!(
        a.source,
        None | Some(Source::Builtin {}) | Some(Source::Feature {})
    )
}

fn install_id(a: &App) -> String {
    match a.source {
        Some(Source::Winrust { .. }) => format!("winrust:{}", a.id),
        _ => format!("install:{}", a.id),
    }
}

fn install_phase(a: &App) -> u8 {
    match &a.source {
        _ if a.screen == Screen::Drivers => 4,
        Some(Source::Github {
            format: Format::Font,
            ..
        }) => 5,
        _ if a.always => 5,
        Some(Source::Winrust { .. }) => 7,
        _ if a.roles.iter().any(|r| r == "interface") => 7,
        _ => 6,
    }
}

fn install_deps(id: &str, by_id: &BTreeMap<&str, &App>, out: &mut Vec<String>) {
    let Some(a) = by_id.get(id) else {
        return;
    };
    for r in &a.requires {
        match by_id.get(r.as_str()) {
            Some(t) if installable(t) => out.push(install_id(t)),
            Some(_) => install_deps(r, by_id, out),
            None => {}
        }
    }
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

pub(crate) fn config_steps(
    kind: &str,
    item: &str,
    actions: Vec<Action>,
    deps: &[String],
    steps: &mut Vec<Step>,
    manual: &mut Vec<String>,
) {
    let (texts, actions): (Vec<Action>, Vec<Action>) = actions
        .into_iter()
        .partition(|x| matches!(x, Action::Manual { .. }));
    manual.extend(texts.into_iter().filter_map(|x| match x {
        Action::Manual { text } => Some(text),
        _ => None,
    }));
    let (machine, user): (Vec<Action>, Vec<Action>) = actions.into_iter().partition(|x| {
        matches!(
            x,
            Action::Registry {
                hive: Hive::Hklm,
                ..
            }
        )
    });
    for (id, process, actions) in [
        (format!("{kind}:{item}"), Process::User, user),
        (format!("{kind}-hklm:{item}"), Process::Worker, machine),
    ] {
        if actions.is_empty() {
            continue;
        }
        let action = StepAction::Config {
            item: item.to_owned(),
            actions,
        };
        steps.push(step(&id, 8, process, action, deps.to_vec()));
    }
}

pub(crate) fn build(sel: &Selection, selected: &[&App], owners: &[RoleOwner<'_>]) -> Plan {
    let by_id: BTreeMap<&str, &App> = selected.iter().map(|a| (a.id.as_str(), *a)).collect();
    let installed = |id: &str| {
        by_id
            .get(id)
            .filter(|a| installable(a))
            .map(|a| install_id(a))
    };
    let restore = || vec!["restore".to_owned()];
    let mut steps = vec![
        step(
            "self-install",
            1,
            Process::Worker,
            StepAction::SelfInstall,
            vec![],
        ),
        step(
            "restore",
            1,
            Process::Worker,
            StepAction::RestorePoint,
            vec![],
        ),
    ];
    if let Some(level) = sel.tweak_level {
        steps.push(step(
            "tweaks",
            2,
            Process::Worker,
            StepAction::Tweaks(level),
            restore(),
        ));
        steps.push(step(
            "tweaks-user",
            2,
            Process::User,
            StepAction::TweaksUser(level),
            vec!["tweaks".to_owned()],
        ));
    }
    if !sel.appx_remove.is_empty() {
        let names = sel.appx_remove.iter().cloned().collect();
        steps.push(step(
            "appx-remove",
            2,
            Process::Worker,
            StepAction::AppxRemove(names),
            restore(),
        ));
    }
    let mut ids: Vec<String> = Vec::new();
    for id in sel.drivers.iter().filter_map(|d| update_id(d)) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let drivers = match (sel.drivers_all, ids.is_empty()) {
        (true, _) => Some(StepAction::DriversAll),
        (false, false) => Some(StepAction::Drivers(ids)),
        (false, true) => None,
    };
    if let Some(action) = drivers {
        steps.push(step("drivers", 3, Process::Worker, action, restore()));
    }

    let mut scoop = false;
    for a in selected.iter().filter(|a| installable(a)) {
        let mut deps = Vec::new();
        install_deps(&a.id, &by_id, &mut deps);
        let process = match a.source {
            Some(Source::Scoop { .. }) => {
                scoop = true;
                deps.push("scoop".to_owned());
                Process::User
            }
            Some(Source::Script { .. })
            | Some(Source::Github {
                scope: Scope::User, ..
            }) => Process::User,
            _ => Process::Worker,
        };
        let action = StepAction::Install(a.id.clone());
        steps.push(step(
            &install_id(a),
            install_phase(a),
            process,
            action,
            deps,
        ));
    }
    if scoop {
        let git = selected
            .iter()
            .filter(|a| a.always && installable(a))
            .map(|a| install_id(a))
            .collect();
        steps.push(step("scoop", 5, Process::User, StepAction::Scoop, git));
    }

    let mut manual = Vec::new();
    for a in selected {
        let owns = owners.iter().any(|o| o.owner.id == a.id);
        let loses = owners.iter().any(|o| o.others.iter().any(|x| x.id == a.id));
        let mut post = a.post.clone();
        post.extend(profile_actions(&a.id, &sel.themes));
        let mut post_deps = Vec::new();
        for when in &a.post_when {
            if when.any.iter().any(|id| by_id.contains_key(id.as_str())) {
                post.extend(when.actions.iter().cloned());
                when.any
                    .iter()
                    .filter_map(|id| installed(id))
                    .for_each(|d| push_unique(&mut post_deps, d));
            }
        }
        let kinds = [
            ("claim", if owns { a.claim.clone() } else { vec![] }, vec![]),
            (
                "release",
                if loses { a.release.clone() } else { vec![] },
                vec![],
            ),
            ("post", post, post_deps),
        ];
        for (kind, actions, extra) in kinds {
            let mut deps: Vec<String> = installed(&a.id).into_iter().collect();
            extra.into_iter().for_each(|d| push_unique(&mut deps, d));
            config_steps(kind, &a.id, actions, &deps, &mut steps, &mut manual);
        }
    }

    let mut hotkeys = Vec::new();
    let mut assoc = Vec::new();
    let mut assoc_deps = Vec::new();
    for o in owners {
        let keys: Vec<String> = o
            .role
            .owns
            .iter()
            .filter(|k| !is_assoc(k))
            .cloned()
            .collect();
        if !keys.is_empty() {
            for loser in o.others.iter().filter(|x| x.release.is_empty()) {
                manual.push(release_note(&keys, &loser.name, &o.owner.name));
            }
        }
        for key in &o.role.owns {
            if is_assoc(key) {
                assoc.push((key.clone(), o.owner.id.clone()));
                if let Some(d) = installed(&o.owner.id) {
                    push_unique(&mut assoc_deps, d);
                }
            } else {
                hotkeys.push(HotkeyOwner {
                    key: key.clone(),
                    role: o.role.id.clone(),
                    owner: o.owner.id.clone(),
                    released: o.others.iter().map(|x| x.id.clone()).collect(),
                });
            }
        }
    }
    if !assoc.is_empty() {
        manual.push(assoc_note(&assoc, |id| {
            by_id.get(id).copied().map(|a| a.name.as_str())
        }));
        steps.push(step(
            "assoc",
            8,
            Process::Worker,
            StepAction::Assoc(assoc.clone()),
            assoc_deps,
        ));
    }
    steps.push(step(
        "summary",
        9,
        Process::User,
        StepAction::Summary,
        vec![],
    ));
    let steps = in_order(steps);

    let warnings = WARN_FLAGS
        .into_iter()
        .filter_map(|flag| {
            let items: Vec<ItemId> = selected
                .iter()
                .filter(|a| a.flags.contains(&flag))
                .map(|a| a.id.clone())
                .collect();
            (!items.is_empty()).then_some(Warning { flag, items })
        })
        .collect();

    Plan {
        items: selected.iter().map(|a| a.id.clone()).collect(),
        steps,
        hotkeys,
        assoc,
        manual,
        warnings,
    }
}
