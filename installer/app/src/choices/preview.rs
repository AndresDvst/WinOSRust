use std::collections::BTreeSet;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use winosrust_core::catalog::{Flag, Theme};
use winosrust_core::drivers::card_name;
use winosrust_core::plan::{Plan, Step, StepAction, key_label};
use winosrust_core::rules::{
    self, Prompt, Resolution, RuleError, Selection, Themes, TweakLevel, join,
};

use super::Choices;
use crate::{
    AppWindow, DriverScan, LogoKind, MapRow, PlanPhase, StepRow, StepState, WarnRow, Wizard,
};

fn flag_code(flag: Flag) -> &'static str {
    match flag {
        Flag::SinFirmar => "sin-firmar",
        Flag::Joven => "joven",
        Flag::Privacidad => "privacidad",
        Flag::DePago => "de-pago",
        Flag::Recomendado => "recomendado",
        Flag::Opcional => "opcional",
    }
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

impl Choices {
    pub(super) fn settle(&self, mut open: Selection) -> (Option<Resolution>, Vec<RuleError>) {
        let mut first = Vec::new();
        loop {
            match rules::resolve(&self.cat, &open, &self.env) {
                Ok(resolution) => return (Some(resolution), first),
                Err(errors) => {
                    let off: Vec<String> = errors
                        .iter()
                        .filter_map(|e| match e {
                            RuleError::Unavailable { item, .. } => Some(item.clone()),
                            _ => None,
                        })
                        .collect();
                    if first.is_empty() {
                        first = errors;
                    }
                    if off.is_empty() {
                        return (None, first);
                    }
                    for id in &off {
                        open.picked.remove(id);
                    }
                }
            }
        }
    }

    fn map_row(&self, key: &str, label: String, owner: &str, other: String) -> MapRow {
        let (logo, icon, name, mono) = match self.app(owner) {
            Some(app) => {
                let (logo, icon) = self.logo(app);
                (logo, icon, app.name.clone(), app.mono.clone())
            }
            None => (
                LogoKind::Mono,
                Default::default(),
                owner.to_owned(),
                String::new(),
            ),
        };
        MapRow {
            key: key.into(),
            label: label.into(),
            owner: name.into(),
            logo,
            icon,
            mono: mono.into(),
            other: other.into(),
        }
    }

    fn step_row(&self, step: &Step) -> StepRow {
        let (kind, item, name) = match &step.action {
            StepAction::SelfInstall => ("self-install", "", String::new()),
            StepAction::RestorePoint => ("restore", "", String::new()),
            StepAction::Tweaks(_) => ("tweaks", "", String::new()),
            StepAction::TweaksUser(_) => ("tweaks-user", "", String::new()),
            StepAction::AppxRemove(names) => ("appx", "", names.len().to_string()),
            StepAction::Drivers(ids) => {
                let names: Vec<String> = self
                    .found
                    .iter()
                    .filter(|u| ids.contains(&u.id))
                    .map(card_name)
                    .collect();
                ("drivers", "", join(&names))
            }
            StepAction::DriversAll => ("drivers", "", "los que ofrezca Windows Update".to_owned()),
            StepAction::Scoop => ("scoop", "", String::new()),
            StepAction::Install(id) => ("install", id.as_str(), self.name(id)),
            StepAction::Uninstall(id) => ("uninstall", id.as_str(), self.name(id)),
            StepAction::Config { item, .. } => ("config", item.as_str(), self.name(item)),
            StepAction::Assoc(_) => ("assoc", "", String::new()),
            StepAction::Summary => ("summary", "", String::new()),
        };
        let (logo, icon, mono) = match self.app(item) {
            Some(app) => {
                let (logo, icon) = self.logo(app);
                (logo, icon, app.mono.clone())
            }
            None => (LogoKind::Mono, Default::default(), String::new()),
        };
        StepRow {
            id: step.id.as_str().into(),
            item: item.into(),
            kind: kind.into(),
            name: name.into(),
            phase: i32::from(step.phase),
            first: false,
            state: StepState::Pending,
            detail: SharedString::new(),
            because: SharedString::new(),
            because_kind: SharedString::new(),
            logo,
            icon,
            mono: mono.into(),
        }
    }

    pub fn themes(&self, app: &AppWindow) -> Themes {
        let wizard = app.global::<Wizard>();
        let pick = |list: &[Theme], index: i32| {
            usize::try_from(index)
                .ok()
                .and_then(|i| list.get(i))
                .map(|t| t.id.clone())
        };
        let themes = &self.cat.themes;
        let prompt = match self.role_pick("prompt").map(|a| a.id.as_str()) {
            Some("oh-my-posh") => pick(&themes.omp, wizard.get_omp_theme()).map(Prompt::Omp),
            Some("starship") => {
                pick(&themes.starship, wizard.get_starship_theme()).map(Prompt::Starship)
            }
            _ => None,
        };
        let fastfetch = self
            .installs("fastfetch")
            .then(|| pick(&themes.fastfetch, wizard.get_fastfetch_theme()))
            .flatten();
        Themes { prompt, fastfetch }
    }

    pub fn step_rows(&self, plan: &Plan) -> Vec<StepRow> {
        let mut last = 0;
        plan.steps
            .iter()
            .map(|step| {
                let mut row = self.step_row(step);
                row.first = row.phase != last;
                last = row.phase;
                row
            })
            .collect()
    }

    pub fn selection(
        &self,
        app: &AppWindow,
        level: Option<TweakLevel>,
        appx: BTreeSet<String>,
    ) -> Selection {
        Selection {
            tweak_level: level,
            drivers: if self.scan == DriverScan::Later {
                Vec::new()
            } else {
                self.drivers.iter().cloned().collect()
            },
            drivers_all: self.scan == DriverScan::Later && self.all_drivers,
            appx_remove: appx,
            themes: self.themes(app),
            ..self.sel.clone()
        }
    }

    pub fn resolve(&self, sel: &Selection) -> Option<Plan> {
        match rules::resolve(&self.cat, sel, &self.env) {
            Ok(Resolution::Plan(plan)) => Some(plan),
            _ => None,
        }
    }

    pub fn preview(
        &self,
        app: &AppWindow,
        level: Option<TweakLevel>,
        appx: BTreeSet<String>,
    ) -> Option<Plan> {
        let sel = self.selection(app, level, appx);
        let (resolved, errors) = self.settle(sel);
        let plan = match resolved {
            Some(Resolution::Plan(plan)) => plan,
            _ => Plan::default(),
        };
        let wizard = app.global::<Wizard>();

        let rows = self.step_rows(&plan);
        let phases: Vec<PlanPhase> = (1..=9)
            .map(|number| PlanPhase {
                number,
                rows: model(rows.iter().filter(|r| r.phase == number).cloned().collect()),
            })
            .collect();
        wizard.set_phases(model(phases));
        wizard.set_plan_total(plan.steps.len() as i32);

        let hotkeys: Vec<MapRow> = plan
            .hotkeys
            .iter()
            .map(|h| {
                let other: Vec<String> = h.released.iter().map(|id| self.name(id)).collect();
                self.map_row(&h.key, key_label(&h.key), &h.owner, join(&other))
            })
            .collect();
        wizard.set_hotkeys(model(hotkeys));

        let mut files: Vec<(String, Vec<String>, String)> = Vec::new();
        for (key, owner) in &plan.assoc {
            match files
                .iter_mut()
                .find(|(k, _, o)| o == owner && k != "folders")
            {
                Some((_, keys, _)) if key != "folders" => keys.push(key.clone()),
                _ => files.push((key.clone(), vec![key.clone()], owner.clone())),
            }
        }
        let files: Vec<MapRow> = files
            .into_iter()
            .map(|(key, keys, owner)| self.map_row(&key, keys.join(" "), &owner, String::new()))
            .collect();
        wizard.set_files(model(files));

        let warnings: Vec<WarnRow> = plan
            .warnings
            .iter()
            .map(|w| {
                let names: Vec<String> = w.items.iter().map(|id| self.name(id)).collect();
                WarnRow {
                    flag: flag_code(w.flag).into(),
                    items: join(&names).into(),
                }
            })
            .collect();
        wizard.set_warnings(model(warnings));
        wizard.set_reboot_ahead(plan.steps.iter().any(|s| {
            matches!(s.action, StepAction::Drivers(_) | StepAction::DriversAll) || s.phase == 7
        }));
        let manual: Vec<SharedString> = plan.manual.iter().map(|m| m.as_str().into()).collect();
        wizard.set_manual(model(manual));
        let errors_text: Vec<SharedString> =
            errors.iter().map(|e| e.text(&self.cat).into()).collect();
        wizard.set_errors(model(errors_text));

        errors.is_empty().then_some(plan)
    }
}
