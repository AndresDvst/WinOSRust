use std::collections::{BTreeMap, BTreeSet};

use crate::catalog::{Action, App, Catalog, Source};
use crate::plan::{
    Plan, Process, Step, StepAction, Warning, assoc_note, config_steps, in_order, is_assoc,
    release_note, step,
};
use crate::rules::{Env, ItemId, Question, Resolution, RuleError, Selection, TweakLevel, resolve};
use crate::state::{SourceKind, State};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diff {
    Questions(Vec<Question>),
    Changes(Box<Changes>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub install: Vec<ItemId>,
    pub uninstall: Vec<ItemId>,
    pub blocked: Vec<Blocked>,
    pub owners: Vec<OwnerChange>,
    pub assoc: Vec<OwnerChange>,
    pub tweaks: Option<TweakChange>,
    pub plan: Plan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerChange {
    pub key: String,
    pub from: Option<ItemId>,
    pub to: Option<ItemId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockedKind {
    App,
    Appx,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    pub kind: BlockedKind,
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TweakChange {
    pub from: Option<TweakLevel>,
    pub to: Option<TweakLevel>,
}

fn owner_changes(
    old: &BTreeMap<String, ItemId>,
    new: &BTreeMap<String, ItemId>,
) -> Vec<OwnerChange> {
    let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    keys.into_iter()
        .filter(|k| old.get(*k) != new.get(*k))
        .map(|k| OwnerChange {
            key: k.clone(),
            from: old.get(k).cloned(),
            to: new.get(k).cloned(),
        })
        .collect()
}

fn manual_texts(a: &App, with_claim: bool) -> impl Iterator<Item = &String> {
    a.claim
        .iter()
        .filter(move |_| with_claim)
        .chain(&a.post)
        .chain(a.post_when.iter().flat_map(|w| &w.actions))
        .filter_map(|x| match x {
            Action::Manual { text } => Some(text),
            _ => None,
        })
}

pub fn diff(
    state: &State,
    sel: &Selection,
    cat: &Catalog,
    env: &Env,
) -> Result<Diff, Vec<RuleError>> {
    let full = match resolve(cat, sel, env)? {
        Resolution::Questions(q) => return Ok(Diff::Questions(q)),
        Resolution::Plan(p) => p,
    };
    let app = |id: &str| cat.apps.iter().find(|a| a.id == id);
    let kind = |id: &str| {
        app(id)
            .and_then(|a| a.source.as_ref())
            .and_then(SourceKind::of)
    };

    let install: Vec<ItemId> = full
        .items
        .iter()
        .filter(|id| kind(id).is_some() && !state.installed.contains_key(*id))
        .cloned()
        .collect();
    let triggered: Vec<ItemId> = full
        .items
        .iter()
        .filter(|id| !install.contains(id))
        .filter(|id| {
            app(id).is_some_and(|a| {
                a.post_when
                    .iter()
                    .any(|w| w.any.iter().any(|x| install.contains(x)))
            })
        })
        .cloned()
        .collect();
    let mut uninstall = Vec::new();
    let mut blocked = Vec::new();
    for (id, installed) in &state.installed {
        if full.items.contains(id) {
            continue;
        }
        let text = if installed.preexisting {
            "Ya la tenías antes de WinOSRust; desinstálala desde Configuración si quieres."
        } else if kind(id) == Some(installed.source) && installed.source.uninstallable() {
            uninstall.push(id.clone());
            continue;
        } else {
            "Instalada: quítala desde Configuración."
        };
        blocked.push(Blocked {
            kind: BlockedKind::App,
            id: id.clone(),
            text: text.to_owned(),
        });
    }
    blocked.extend(
        state
            .appx_removed
            .difference(&sel.appx_remove)
            .map(|name| Blocked {
                kind: BlockedKind::Appx,
                id: name.clone(),
                text: "Reinstálala desde la Microsoft Store.".to_owned(),
            }),
    );

    let hotkeys: BTreeMap<String, ItemId> = full
        .hotkeys
        .iter()
        .map(|h| (h.key.clone(), h.owner.clone()))
        .collect();
    let owners = owner_changes(&state.owners, &hotkeys);
    let assoc = owner_changes(&state.assoc, &full.assoc.iter().cloned().collect());
    let old_level = state.applied.tweak_level;
    let tweaks = (old_level != sel.tweak_level).then_some(TweakChange {
        from: old_level,
        to: sel.tweak_level,
    });
    let new_appx: Vec<String> = sel
        .appx_remove
        .difference(&state.appx_removed)
        .cloned()
        .collect();
    let new_drivers: Vec<String> = sel
        .drivers
        .iter()
        .filter(|d| !state.applied.drivers.contains(*d))
        .cloned()
        .collect();

    let claims: BTreeSet<&str> = owners.iter().filter_map(|o| o.to.as_deref()).collect();
    let losers: BTreeSet<&str> = owners
        .iter()
        .filter_map(|o| o.from.as_deref())
        .filter(|id| !uninstall.iter().any(|u| u == id))
        .filter(|id| app(id).is_some_and(|a| !matches!(a.source, Some(Source::Builtin {}))))
        .collect();
    let mut steps = Vec::new();
    for s in &full.steps {
        let kind_of = s.id.split(':').next().unwrap_or("");
        let keep = match &s.action {
            StepAction::Install(id) => install.contains(id),
            StepAction::Config { item, .. } => match kind_of {
                "claim" | "claim-hklm" => claims.contains(item.as_str()),
                "release" | "release-hklm" => losers.contains(item.as_str()),
                "post" | "post-hklm" => install.contains(item) || triggered.contains(item),
                _ => install.contains(item),
            },
            StepAction::Assoc(_) => !assoc.is_empty(),
            StepAction::Tweaks(_) | StepAction::TweaksUser(_) => sel.tweak_level > old_level,
            _ => false,
        };
        if keep {
            steps.push(s.clone());
        }
        let narrowed = match &s.action {
            StepAction::AppxRemove(_) if !new_appx.is_empty() => {
                Some(StepAction::AppxRemove(new_appx.clone()))
            }
            StepAction::Drivers(_) if !new_drivers.is_empty() => {
                Some(StepAction::Drivers(new_drivers.clone()))
            }
            _ => None,
        };
        if let Some(action) = narrowed {
            let mut s = s.clone();
            s.action = action;
            steps.push(s);
        }
    }

    let texts: BTreeSet<&String> = install
        .iter()
        .filter_map(|id| app(id))
        .flat_map(|a| manual_texts(a, true))
        .chain(
            triggered
                .iter()
                .filter_map(|id| app(id))
                .flat_map(|a| manual_texts(a, false)),
        )
        .collect();
    let mut manual: Vec<String> = full
        .manual
        .iter()
        .filter(|m| texts.contains(m))
        .cloned()
        .collect();
    if !assoc.is_empty() {
        manual.push(assoc_note(&full.assoc, |id| {
            app(id).map(|a| a.name.as_str())
        }));
    }
    let mut notes: BTreeMap<(&str, Option<&str>), Vec<String>> = BTreeMap::new();
    for o in owners.iter().filter(|o| !is_assoc(&o.key)) {
        if let Some(from) = o.from.as_deref().filter(|f| losers.contains(f)) {
            notes
                .entry((from, o.to.as_deref()))
                .or_default()
                .push(o.key.clone());
        }
    }
    let mut released = BTreeSet::new();
    for ((from, to), keys) in &notes {
        let Some(loser) = app(from) else {
            continue;
        };
        if loser.release.is_empty() {
            let owner = to.and_then(app).map_or("Windows", |a| a.name.as_str());
            manual.push(release_note(keys, &loser.name, owner));
        } else if released.insert(*from)
            && !steps
                .iter()
                .any(|s| s.item() == Some(from) && s.id.starts_with("release"))
        {
            config_steps(
                "release",
                from,
                loser.release.clone(),
                &[],
                &mut steps,
                &mut manual,
            );
        }
    }
    for id in &uninstall {
        let process = if state.installed[id].source == SourceKind::Scoop {
            Process::User
        } else {
            Process::Worker
        };
        steps.push(step(
            &format!("uninstall:{id}"),
            6,
            process,
            StepAction::Uninstall(id.clone()),
            vec![],
        ));
    }

    let wanted = |id: &str| steps.iter().any(|s| s.deps.iter().any(|d| d == id));
    let mut extra: Vec<Step> = full
        .steps
        .iter()
        .filter(|s| {
            matches!(s.action, StepAction::RestorePoint | StepAction::Scoop) && wanted(&s.id)
        })
        .cloned()
        .collect();
    if !steps.is_empty()
        || !owners.is_empty()
        || !assoc.is_empty()
        || !manual.is_empty()
        || tweaks.is_some()
    {
        extra.extend(
            full.steps
                .iter()
                .filter(|s| s.action == StepAction::Summary)
                .cloned(),
        );
    }
    steps.extend(extra);
    let ids: BTreeSet<String> = steps.iter().map(|s| s.id.clone()).collect();
    for s in &mut steps {
        s.deps.retain(|d| ids.contains(d));
    }

    let warnings = full
        .warnings
        .iter()
        .filter_map(|w| {
            let items: Vec<ItemId> = w
                .items
                .iter()
                .filter(|i| install.contains(i))
                .cloned()
                .collect();
            (!items.is_empty()).then_some(Warning {
                flag: w.flag,
                items,
            })
        })
        .collect();

    Ok(Diff::Changes(Box::new(Changes {
        install,
        uninstall,
        blocked,
        owners,
        assoc,
        tweaks,
        plan: Plan {
            items: full.items,
            steps: in_order(steps),
            hotkeys: full.hotkeys,
            assoc: full.assoc,
            manual,
            warnings,
        },
    })))
}
