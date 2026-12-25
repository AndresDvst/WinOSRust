use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::catalog::{App, Catalog, Hardware, Role, RoleMode, Status};
use crate::plan::{self, Plan, RoleOwner};

const INTERFACE: &str = "interface";

pub type ItemId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TweakLevel {
    Basico,
    Medio,
    Extremo,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    #[serde(default)]
    pub picked: BTreeSet<ItemId>,
    #[serde(default)]
    pub answers: BTreeMap<String, ItemId>,
    pub tweak_level: Option<TweakLevel>,
    #[serde(default)]
    pub drivers: Vec<String>,
    #[serde(default)]
    pub appx_remove: BTreeSet<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Env {
    pub vendors: BTreeSet<Hardware>,
    pub appx: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Avail {
    On,
    Off(Reason),
    Forced(Reason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    Waiting(ItemId),
    NoHardware(Hardware),
    OnlyWith { item: ItemId, role: String },
    Conflict { item: ItemId, with: ItemId },
    Needs(ItemId),
    Max(u8),
    Always,
    RequiredBy(Vec<ItemId>),
    Replaces(ItemId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleError {
    UnknownItem(ItemId),
    Unavailable {
        item: ItemId,
        reason: Reason,
    },
    Exclusive {
        role: String,
        items: Vec<ItemId>,
    },
    Max {
        role: String,
        max: u8,
        items: Vec<ItemId>,
    },
    Conflict {
        a: ItemId,
        b: ItemId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub role: String,
    pub candidates: Vec<ItemId>,
    pub default: ItemId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Questions(Vec<Question>),
    Plan(Plan),
}

impl Reason {
    pub fn text(&self, cat: &Catalog) -> String {
        let name = |id: &str| {
            cat.apps
                .iter()
                .find(|a| a.id == id)
                .map_or(id, |a| a.name.as_str())
                .to_owned()
        };
        match self {
            Reason::Waiting(id) => cat
                .apps
                .iter()
                .find(|a| &a.id == id)
                .and_then(|a| a.why_off.clone())
                .unwrap_or_else(|| "En espera.".to_owned()),
            Reason::NoHardware(hw) => {
                let vendor = match hw {
                    Hardware::Nvidia => "NVIDIA",
                    Hardware::Amd => "AMD",
                    Hardware::Intel => "Intel",
                };
                format!("No hay hardware {vendor}.")
            }
            Reason::OnlyWith { item, role } => {
                let role = cat
                    .roles
                    .iter()
                    .find(|r| &r.id == role)
                    .map_or_else(|| role.clone(), |r| r.name.to_lowercase());
                format!("Solo con {} como {role}.", name(item))
            }
            Reason::Conflict { item, with } => {
                let bar = [item, with].into_iter().any(|id| {
                    cat.apps
                        .iter()
                        .any(|a| &a.id == id && a.roles.iter().any(|r| r == INTERFACE))
                });
                if bar {
                    format!(
                        "No se puede con {}: las dos quieren la barra y la tecla Win.",
                        name(with)
                    )
                } else {
                    format!("No se puede con {}.", name(with))
                }
            }
            Reason::Needs(id) => format!("Necesita {}.", name(id)),
            Reason::Max(max) => format!("Ya tienes {max}. Desmarca una."),
            Reason::Always => "Se instala siempre: lo necesitan otras herramientas.".to_owned(),
            Reason::RequiredBy(ids) => {
                let names: Vec<String> = ids.iter().map(|id| name(id)).collect();
                let verb = if names.len() > 1 {
                    "necesitan"
                } else {
                    "necesita"
                };
                format!("Lo {verb} {}.", join(&names))
            }
            Reason::Replaces(id) => format!("Va en lugar de {}.", name(id)),
        }
    }
}

fn join(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} y {last}", rest.join(", ")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Origin {
    Picked,
    Always,
    Builtin,
    Replaces(ItemId),
    Required,
}

struct Ctx<'c> {
    cat: &'c Catalog,
    by_id: BTreeMap<&'c str, &'c App>,
    env: &'c Env,
    chosen: BTreeSet<&'c str>,
    sources: Vec<&'c App>,
}

impl<'c> Ctx<'c> {
    fn app(&self, id: &str) -> Option<&'c App> {
        self.by_id.get(id).copied()
    }

    fn exclusive_role(&self, id: &str) -> Option<&'c Role> {
        let app = self.app(id)?;
        self.cat
            .roles
            .iter()
            .find(|r| r.mode == RoleMode::Exclusive && app.roles.contains(&r.id))
    }

    fn fixed_off(&self, a: &App) -> Option<Reason> {
        if let Some(hw) = a.requires_hw
            && !self.env.vendors.contains(&hw)
        {
            return Some(Reason::NoHardware(hw));
        }
        if a.status == Status::EnEspera {
            return Some(Reason::Waiting(a.id.clone()));
        }
        a.requires.iter().find_map(|r| {
            let role = self.exclusive_role(r)?;
            (!self.chosen.contains(r.as_str())).then(|| Reason::OnlyWith {
                item: r.clone(),
                role: role.id.clone(),
            })
        })
    }

    fn conflict_off(&self, a: &App) -> Option<Reason> {
        if self.sources.iter().any(|s| s.id == a.id) {
            return None;
        }
        self.sources
            .iter()
            .find(|s| conflicts(a, s))
            .map(|s| Reason::Conflict {
                item: a.id.clone(),
                with: s.id.clone(),
            })
    }

    fn block(&self, a: &App) -> Option<Reason> {
        self.fixed_off(a)
            .or_else(|| self.conflict_off(a))
            .or_else(|| {
                a.requires
                    .iter()
                    .filter(|r| self.exclusive_role(r).is_none())
                    .find_map(|r| self.block(self.app(r)?).map(|_| Reason::Needs(r.clone())))
            })
    }
}

fn conflicts(a: &App, b: &App) -> bool {
    a.conflicts.contains(&b.id) || b.conflicts.contains(&a.id)
}

fn members<'c>(apps: &[&'c App], role: &Role) -> Vec<&'c App> {
    apps.iter()
        .filter(|a| a.roles.contains(&role.id))
        .copied()
        .collect()
}

struct Eval<'c> {
    avail: BTreeMap<ItemId, Avail>,
    selected: Vec<&'c App>,
    errors: Vec<RuleError>,
}

fn evaluate<'c>(cat: &'c Catalog, sel: &Selection, env: &'c Env) -> Eval<'c> {
    let by_id: BTreeMap<&str, &App> = cat.apps.iter().map(|a| (a.id.as_str(), a)).collect();
    let mut errors: Vec<RuleError> = sel
        .picked
        .iter()
        .filter(|id| !by_id.contains_key(id.as_str()))
        .map(|id| RuleError::UnknownItem(id.clone()))
        .collect();
    let picked = |a: &App| sel.picked.contains(&a.id);

    let mut chosen = BTreeSet::new();
    for role in cat.roles.iter().filter(|r| r.mode == RoleMode::Exclusive) {
        let mut any = false;
        for a in cat
            .apps
            .iter()
            .filter(|a| picked(a) && a.roles.contains(&role.id))
        {
            chosen.insert(a.id.as_str());
            any = true;
        }
        if !any && let Some(builtin) = &role.builtin {
            chosen.insert(builtin.as_str());
        }
    }

    let mut ctx = Ctx {
        cat,
        by_id,
        env,
        chosen,
        sources: Vec::new(),
    };
    ctx.sources = cat
        .apps
        .iter()
        .filter(|a| picked(a) && ctx.fixed_off(a).is_none())
        .collect();
    while let Some(i) = ctx.sources.iter().position(|a| ctx.block(a).is_some()) {
        ctx.sources.remove(i);
    }

    let mut origin: BTreeMap<&str, Origin> = BTreeMap::new();
    for a in cat.apps.iter().filter(|a| picked(a) || a.always) {
        match ctx.block(a) {
            None => {
                let o = if a.always {
                    Origin::Always
                } else {
                    Origin::Picked
                };
                origin.insert(a.id.as_str(), o);
            }
            Some(reason) => {
                let swap = a
                    .otherwise
                    .as_deref()
                    .filter(|_| picked(a))
                    .and_then(|e| ctx.app(e))
                    .filter(|e| ctx.block(e).is_none());
                match swap {
                    Some(e) => {
                        origin
                            .entry(e.id.as_str())
                            .or_insert_with(|| Origin::Replaces(a.id.clone()));
                    }
                    None if picked(a) => errors.push(RuleError::Unavailable {
                        item: a.id.clone(),
                        reason,
                    }),
                    None => {}
                }
            }
        }
    }

    let mut stack: Vec<&App> = origin.keys().filter_map(|id| ctx.app(id)).collect();
    while let Some(a) = stack.pop() {
        for r in a
            .requires
            .iter()
            .filter(|r| ctx.exclusive_role(r).is_none())
        {
            if let Some(t) = ctx.app(r)
                && !origin.contains_key(t.id.as_str())
            {
                origin.insert(t.id.as_str(), Origin::Required);
                stack.push(t);
            }
        }
    }

    for role in cat.roles.iter().filter(|r| r.mode == RoleMode::Exclusive) {
        let empty = !cat
            .apps
            .iter()
            .any(|a| origin.contains_key(a.id.as_str()) && a.roles.contains(&role.id));
        if empty && let Some(b) = role.builtin.as_deref().and_then(|b| ctx.app(b)) {
            origin.insert(b.id.as_str(), Origin::Builtin);
        }
    }

    let selected: Vec<&App> = cat
        .apps
        .iter()
        .filter(|a| origin.contains_key(a.id.as_str()))
        .collect();
    let ids = |apps: &[&App]| apps.iter().map(|a| a.id.clone()).collect::<Vec<_>>();

    let mut over_max: BTreeMap<&str, u8> = BTreeMap::new();
    let mut full: Vec<(&Role, u8)> = Vec::new();
    for role in &cat.roles {
        let inside = members(&selected, role);
        match (role.mode, role.max) {
            (RoleMode::Exclusive, _) if inside.len() > 1 => errors.push(RuleError::Exclusive {
                role: role.id.clone(),
                items: ids(&inside),
            }),
            (RoleMode::UpTo, Some(max)) => {
                if inside.len() > usize::from(max) {
                    errors.push(RuleError::Max {
                        role: role.id.clone(),
                        max,
                        items: ids(&inside),
                    });
                    for a in &inside[usize::from(max)..] {
                        over_max.insert(a.id.as_str(), max);
                    }
                }
                if inside.len() >= usize::from(max) {
                    full.push((role, max));
                }
            }
            _ => {}
        }
    }
    for (i, a) in selected.iter().enumerate() {
        for b in &selected[i + 1..] {
            if conflicts(a, b) {
                errors.push(RuleError::Conflict {
                    a: a.id.clone(),
                    b: b.id.clone(),
                });
            }
        }
    }

    let avail = cat
        .apps
        .iter()
        .map(|a| {
            let v = match origin.get(a.id.as_str()) {
                Some(_) if over_max.contains_key(a.id.as_str()) => {
                    Avail::Off(Reason::Max(over_max[a.id.as_str()]))
                }
                Some(Origin::Picked | Origin::Builtin) => Avail::On,
                Some(Origin::Always) => Avail::Forced(Reason::Always),
                Some(Origin::Replaces(x)) => Avail::Forced(Reason::Replaces(x.clone())),
                Some(Origin::Required) => Avail::Forced(Reason::RequiredBy(
                    selected
                        .iter()
                        .filter(|s| s.requires.contains(&a.id))
                        .map(|s| s.id.clone())
                        .collect(),
                )),
                None => match ctx.block(a) {
                    Some(reason) => Avail::Off(reason),
                    None => full
                        .iter()
                        .find(|(role, _)| a.roles.contains(&role.id))
                        .map_or(Avail::On, |(_, max)| Avail::Off(Reason::Max(*max))),
                },
            };
            (a.id.clone(), v)
        })
        .collect();

    Eval {
        avail,
        selected,
        errors,
    }
}

pub fn availability(cat: &Catalog, sel: &Selection, env: &Env) -> BTreeMap<ItemId, Avail> {
    evaluate(cat, sel, env).avail
}

pub fn resolve(cat: &Catalog, sel: &Selection, env: &Env) -> Result<Resolution, Vec<RuleError>> {
    let eval = evaluate(cat, sel, env);
    if !eval.errors.is_empty() {
        return Err(eval.errors);
    }
    let mut questions = Vec::new();
    let mut owners = Vec::new();
    for role in cat.roles.iter().filter(|r| !r.owns.is_empty()) {
        let candidates = members(&eval.selected, role);
        let Some(first) = candidates.first() else {
            continue;
        };
        let answer = sel
            .answers
            .get(&role.id)
            .and_then(|id| candidates.iter().find(|a| &a.id == id));
        let owner = match (candidates.len(), answer) {
            (1, _) => *first,
            (_, Some(a)) => *a,
            _ => {
                questions.push(Question {
                    role: role.id.clone(),
                    candidates: candidates.iter().map(|a| a.id.clone()).collect(),
                    default: first.id.clone(),
                });
                continue;
            }
        };
        let others = candidates
            .iter()
            .filter(|a| a.id != owner.id)
            .copied()
            .collect();
        owners.push(RoleOwner {
            role,
            owner,
            others,
        });
    }
    if !questions.is_empty() {
        return Ok(Resolution::Questions(questions));
    }
    Ok(Resolution::Plan(plan::build(sel, &eval.selected, &owners)))
}

pub fn fallback_text(
    role: &Role,
    env: &Env,
    planned_removals: &BTreeSet<String>,
) -> Option<String> {
    let fallback = role.fallback.as_ref()?;
    let gone = fallback.appx.as_deref().is_some_and(|appx| {
        let same = |n: &String| n.eq_ignore_ascii_case(appx);
        !env.appx.iter().any(same) || planned_removals.iter().any(same)
    });
    Some(if gone {
        "No se instala nada.".to_owned()
    } else {
        format!("Si no eliges nada: {}.", fallback.name)
    })
}

pub fn next_screen(screen: u8, res: &Resolution) -> u8 {
    match (screen, res) {
        (7, Resolution::Plan(_)) => 9,
        (11.., _) => 11,
        (s, _) => s + 1,
    }
}
