use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use slint::{Color, ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};
use winosrust_core::catalog::{
    App, Catalog, Flag, Hardware, RoleMode, Savings, Screen, Source, Status as Waiting, Theme,
};

use crate::sys::fake::{self, Avail, Reason};
use crate::{
    AppWindow, Card, CardState, ChipData, ChipKind, LogoKind, Logos, PromptTheme, Question,
    Section, SectionLive, TabInfo, Wizard,
};

const INK: [&str; 1] = ["norbanner.png"];
const SUMMARY: [&str; 6] = ["browser", "pdf", "mail", "music", "archive", "notes"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Role,
    Block,
    Plain,
}

struct Slot {
    ids: Vec<String>,
    role: Option<String>,
    radio: bool,
    look: Look,
    search: bool,
    model: Rc<VecModel<Card>>,
}

pub struct Choices {
    cat: Catalog,
    icons: HashMap<String, Image>,
    vendors: Vec<Hardware>,
    picked: BTreeSet<String>,
    answers: BTreeMap<String, String>,
    drivers: BTreeSet<String>,
    query: String,
    avail: BTreeMap<String, Avail>,
    slots: Vec<Slot>,
    personal: Vec<usize>,
    personal_live: Rc<VecModel<SectionLive>>,
    optional: Vec<(usize, usize)>,
    tabs: Rc<VecModel<TabInfo>>,
    updates: Rc<VecModel<Card>>,
    asked: Vec<fake::Ask>,
    questions: Rc<VecModel<Question>>,
    question_cards: Vec<Rc<VecModel<Card>>>,
}

pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

fn chip(text: &str, kind: ChipKind) -> ChipData {
    ChipData {
        text: text.into(),
        kind,
    }
}

fn names(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} y {last}", rest.join(", ")),
    }
}

fn hex(text: &str) -> Color {
    let value = u32::from_str_radix(text.trim_start_matches('#'), 16).unwrap_or(0x808080);
    let [_, r, g, b] = value.to_be_bytes();
    Color::from_rgb_u8(r, g, b)
}

fn ink(color: Color) -> Color {
    let light = 0.299 * f32::from(color.red())
        + 0.587 * f32::from(color.green())
        + 0.114 * f32::from(color.blue());
    if light > 150.0 {
        Color::from_rgb_u8(0x1d, 0x1a, 0x18)
    } else {
        Color::from_rgb_u8(0xff, 0xff, 0xff)
    }
}

fn themes(list: &[Theme]) -> (ModelRc<PromptTheme>, ModelRc<SharedString>) {
    let themes: Vec<PromptTheme> = list
        .iter()
        .map(|t| {
            let colors: Vec<Color> = t.preview.iter().map(|c| hex(c)).collect();
            let inks: Vec<Color> = colors.iter().map(|c| ink(*c)).collect();
            PromptTheme {
                name: t.id.as_str().into(),
                colors: ModelRc::new(VecModel::from(colors)),
                inks: ModelRc::new(VecModel::from(inks)),
            }
        })
        .collect();
    let labels: Vec<SharedString> = list.iter().map(|t| t.id.as_str().into()).collect();
    (
        ModelRc::new(VecModel::from(themes)),
        ModelRc::new(VecModel::from(labels)),
    )
}

fn same(a: &Card, b: &Card) -> bool {
    a.checked == b.checked
        && a.state == b.state
        && a.reason == b.reason
        && a.name == b.name
        && a.desc == b.desc
        && a.chips.iter().eq(b.chips.iter())
}

fn update(model: &VecModel<Card>, cards: Vec<Card>) {
    let kept =
        model.row_count() == cards.len() && model.iter().zip(&cards).all(|(a, b)| a.id == b.id);
    if !kept {
        model.set_vec(cards);
        return;
    }
    for (i, card) in cards.into_iter().enumerate() {
        if model.row_data(i).is_some_and(|old| !same(&old, &card)) {
            model.set_row_data(i, card);
        }
    }
}

impl Choices {
    pub fn new(app: &AppWindow) -> Self {
        let cat = Catalog::embedded();
        let logos = app.global::<Logos>();
        let icons = logos
            .get_names()
            .iter()
            .zip(logos.get_images().iter())
            .map(|(name, image)| (name.to_string(), image))
            .collect();
        let mut this = Self {
            cat,
            icons,
            vendors: fake::vendors(),
            picked: fake::picked(),
            answers: BTreeMap::new(),
            drivers: fake::updates().iter().map(|u| u.id.to_owned()).collect(),
            query: String::new(),
            avail: BTreeMap::new(),
            slots: Vec::new(),
            personal: Vec::new(),
            personal_live: Rc::new(VecModel::default()),
            optional: Vec::new(),
            tabs: Rc::new(VecModel::default()),
            updates: Rc::new(VecModel::default()),
            asked: Vec::new(),
            questions: Rc::new(VecModel::default()),
            question_cards: Vec::new(),
        };
        this.build(app);
        this.refresh(app);
        this
    }

    fn app(&self, id: &str) -> Option<&App> {
        self.cat.apps.iter().find(|a| a.id == id)
    }

    fn ids(&self, keep: impl Fn(&App) -> bool) -> Vec<String> {
        self.cat
            .apps
            .iter()
            .filter(|a| keep(a))
            .map(|a| a.id.clone())
            .collect()
    }

    fn slot(&mut self, ids: Vec<String>, role: Option<&str>, look: Look) -> usize {
        let radio = role
            .and_then(|r| self.cat.roles.iter().find(|x| x.id == r))
            .is_some_and(|r| r.mode == RoleMode::Exclusive);
        self.slots.push(Slot {
            ids,
            role: role.map(str::to_owned),
            radio,
            look,
            search: false,
            model: Rc::new(VecModel::default()),
        });
        self.slots.len() - 1
    }

    fn role_ids(&self, role: &str) -> Vec<String> {
        let mut apps: Vec<&App> = self
            .cat
            .apps
            .iter()
            .filter(|a| a.roles.iter().any(|r| r == role))
            .collect();
        apps.sort_by_key(|a| fake::is_winrust(a));
        apps.into_iter().map(|a| a.id.clone()).collect()
    }

    fn model(&self, slot: usize) -> ModelRc<Card> {
        ModelRc::from(self.slots[slot].model.clone())
    }

    fn build(&mut self, app: &AppWindow) {
        let wizard = app.global::<Wizard>();

        wizard.set_hardware(ModelRc::new(VecModel::from(fake::detected())));
        wizard.set_updates(ModelRc::from(self.updates.clone()));
        let vendor = self.ids(|a| a.screen == Screen::Drivers);
        let vendor = self.slot(vendor, None, Look::Plain);
        wizard.set_vendor_apps(self.model(vendor));

        let mut personal = Vec::new();
        let roles: Vec<_> = self
            .cat
            .roles
            .iter()
            .filter(|r| r.screen == Screen::Personalizacion)
            .cloned()
            .collect();
        for role in roles {
            let ids = self.role_ids(&role.id);
            let count = ids.len();
            let slot = self.slot(ids, Some(&role.id), Look::Role);
            personal.push((
                slot,
                Section {
                    key: role.id.as_str().into(),
                    title: role.name.as_str().into(),
                    meta: role.hint.clone().unwrap_or_default().into(),
                    radio: role.mode == RoleMode::Exclusive,
                    columns: if count.is_multiple_of(3) { 3 } else { 2 },
                    tiles: false,
                    tab: -1,
                    fallback: role
                        .fallback
                        .as_ref()
                        .map(|f| f.name.as_str())
                        .unwrap_or_default()
                        .into(),
                    cards: self.model(slot),
                },
            ));
            if role.id == "interface" {
                let ids = self.ids(|a| {
                    a.screen == Screen::Personalizacion && a.group.as_deref() == Some("winrust")
                });
                let title = self
                    .cat
                    .groups
                    .iter()
                    .find(|g| g.id == "winrust")
                    .map(|g| g.title.clone())
                    .unwrap_or_default();
                let slot = self.slot(ids, None, Look::Block);
                personal.push((
                    slot,
                    Section {
                        key: "winrust".into(),
                        title: title.into(),
                        meta: "Opcionales · se quitan todas juntas con «Deshacer»".into(),
                        columns: 2,
                        tab: -1,
                        cards: self.model(slot),
                        ..Default::default()
                    },
                ));
            }
        }
        self.personal = personal.iter().map(|(slot, _)| *slot).collect();
        self.personal_live
            .set_vec(vec![SectionLive::default(); personal.len()]);
        wizard.set_personal(ModelRc::new(VecModel::from(
            personal.into_iter().map(|(_, s)| s).collect::<Vec<_>>(),
        )));
        wizard.set_personal_live(ModelRc::from(self.personal_live.clone()));

        let always = self.ids(|a| a.always);
        let always = self.slot(always, None, Look::Plain);
        wizard.set_always(self.model(always));
        let terminals = self.role_ids("terminal");
        let terminals = self.slot(terminals, Some("terminal"), Look::Role);
        wizard.set_terminals(self.model(terminals));
        let prompts = self.role_ids("prompt");
        let prompts = self.slot(prompts, Some("prompt"), Look::Role);
        wizard.set_prompts(self.model(prompts));
        let [fastfetch, shells, cli] = ["fastfetch", "shell", "cli"].map(|group| {
            let ids = self.ids(|a| a.group.as_deref() == Some(group));
            self.slot(ids, None, Look::Plain)
        });
        wizard.set_fastfetch(self.model(fastfetch));
        wizard.set_shells(self.model(shells));
        wizard.set_cli(self.model(cli));
        if let Some(max) = self
            .cat
            .roles
            .iter()
            .find(|r| r.id == "terminal")
            .and_then(|r| r.max)
        {
            wizard.set_terminals_max(i32::from(max));
        }
        let (models, labels) = themes(&self.cat.themes.omp);
        wizard.set_omp_themes(models);
        wizard.set_omp_names(labels);
        let (models, labels) = themes(&self.cat.themes.starship);
        wizard.set_starship_themes(models);
        wizard.set_starship_names(labels);
        let (models, labels) = themes(&self.cat.themes.fastfetch);
        wizard.set_fastfetch_themes(models);
        wizard.set_fastfetch_names(labels);

        let tabs: Vec<_> = self
            .cat
            .tabs
            .iter()
            .filter(|t| t.screen == Screen::Opcionales)
            .cloned()
            .collect();
        self.tabs.set_vec(
            tabs.iter()
                .map(|t| TabInfo {
                    key: t.id.as_str().into(),
                    title: t.title.as_str().into(),
                    picked: 0,
                })
                .collect::<Vec<_>>(),
        );
        wizard.set_tabs(ModelRc::from(self.tabs.clone()));
        let groups: Vec<_> = self
            .cat
            .groups
            .iter()
            .filter(|g| g.screen == Screen::Opcionales)
            .cloned()
            .collect();
        let mut optional = Vec::new();
        for group in groups {
            let ids = self
                .ids(|a| a.screen == Screen::Opcionales && a.group.as_deref() == Some(&group.id));
            let count = ids.len();
            let tab = tabs
                .iter()
                .position(|t| Some(&t.id) == group.tab.as_ref())
                .unwrap_or(0);
            let slot = self.slot(ids, None, Look::Plain);
            self.slots[slot].search = true;
            self.optional.push((slot, tab));
            let tiles = group.id.starts_with("craft-");
            let lone = group.id == "craft";
            optional.push(Section {
                key: group.id.as_str().into(),
                title: if lone { "" } else { group.title.as_str() }.into(),
                columns: if tiles {
                    4
                } else if lone {
                    1
                } else if count == 2 {
                    2
                } else {
                    3
                },
                tiles,
                tab: tab as i32,
                cards: self.model(slot),
                ..Default::default()
            });
        }
        wizard.set_optional(ModelRc::new(VecModel::from(optional)));
        wizard.set_questions(ModelRc::from(self.questions.clone()));
    }

    fn logo(&self, app: &App) -> (LogoKind, Image) {
        if matches!(app.source, Some(Source::Builtin {})) {
            return (LogoKind::Windows, Image::default());
        }
        match app.icon.as_ref().and_then(|f| self.icons.get_key_value(f)) {
            Some((file, image)) if INK.contains(&file.as_str()) => (LogoKind::Ink, image.clone()),
            Some((_, image)) => (LogoKind::Image, image.clone()),
            None => (LogoKind::Mono, Image::default()),
        }
    }

    fn chips(&self, app: &App, look: Look) -> Vec<ChipData> {
        let mut out = Vec::new();
        let savings = app.savings.map(|s| match s {
            Savings::Ahorra => "@ahorra",
            Savings::Poco => "@poco",
            Savings::Extra => "@extra",
        });
        if look == Look::Block {
            for role in app
                .roles
                .iter()
                .filter_map(|r| self.cat.roles.iter().find(|x| &x.id == r))
            {
                out.push(chip(&role.name, ChipKind::Plain));
            }
            out.extend(savings.map(|s| chip(s, ChipKind::Plain)));
            return out;
        }
        let winrust = fake::is_winrust(app);
        let builtin = matches!(app.source, Some(Source::Builtin {}));
        if app.flags.contains(&Flag::Recomendado) {
            out.push(chip("@recomendado", ChipKind::Rec));
        }
        if winrust || app.id == "winrust" {
            out.push(chip("WinRust", ChipKind::Wr));
        } else {
            let source = match &app.source {
                Some(Source::Winget { .. }) => Some(("winget", ChipKind::Src)),
                Some(Source::Msstore { .. }) => Some(("Store", ChipKind::Src)),
                Some(Source::Github { .. }) => Some(("GitHub", ChipKind::Src)),
                Some(Source::Scoop { .. }) => Some(("scoop", ChipKind::Src)),
                Some(Source::Vendor { .. }) => Some(("@fabricante", ChipKind::Src)),
                Some(Source::Builtin {}) => Some(("@de-windows", ChipKind::Plain)),
                _ => None,
            };
            out.extend(source.map(|(text, kind)| chip(text, kind)));
        }
        if !builtin {
            out.push(chip(
                if app.rust { "@rust" } else { "@no-rust" },
                ChipKind::Plain,
            ));
        }
        out.extend(savings.map(|s| chip(s, ChipKind::Plain)));
        if !winrust {
            if app.flags.contains(&Flag::SinFirmar) {
                out.push(chip("@sin-firmar", ChipKind::Warn));
            }
            if app.flags.contains(&Flag::Joven) {
                out.push(chip("@joven", ChipKind::Warn));
            }
        }
        if app.flags.contains(&Flag::Opcional) {
            out.push(chip("@opcional", ChipKind::Plain));
        }
        out
    }

    fn name(&self, id: &str) -> String {
        self.app(id)
            .map_or_else(|| id.to_owned(), |a| a.name.clone())
    }

    fn reason(&self, app: &App, reason: &Reason) -> String {
        match reason {
            Reason::Waiting(_) => app.why_off.clone().unwrap_or_default(),
            Reason::NoHardware(hw) => format!(
                "No hay hardware {}.",
                match hw {
                    Hardware::Nvidia => "NVIDIA",
                    Hardware::Amd => "AMD",
                    Hardware::Intel => "Intel",
                }
            ),
            Reason::OnlyWith { item, role } => {
                let role = self
                    .cat
                    .roles
                    .iter()
                    .find(|r| &r.id == role)
                    .map_or_else(|| role.clone(), |r| r.name.to_lowercase());
                format!("Solo con {} como {role}.", self.name(item))
            }
            Reason::Conflict { with, .. } => format!("No se puede con {}.", self.name(with)),
            Reason::Needs(id) => format!("Necesita {}.", self.name(id)),
            Reason::Max(max) => format!("Ya tienes {max}. Desmarca una."),
            Reason::Always => "Se instala siempre: lo necesitan otras herramientas.".to_owned(),
            Reason::RequiredBy(by) => {
                let by: Vec<String> = by.iter().map(|id| self.name(id)).collect();
                let verb = if by.len() > 1 {
                    "Lo necesitan"
                } else {
                    "Lo necesita"
                };
                format!("{verb} {}.", names(&by))
            }
            Reason::Replaces(alt) => format!("Se usa {} en su lugar.", self.name(alt)),
        }
    }

    fn card(&self, app: &App, slot: &Slot) -> Card {
        let label = slot.role.as_ref().and_then(|r| app.labels.get(r));
        let name = label
            .and_then(|l| l.name.clone())
            .unwrap_or_else(|| app.name.clone());
        let desc = label
            .and_then(|l| l.desc.clone())
            .unwrap_or_else(|| app.desc.clone());
        let (state, reason) = match self.avail.get(&app.id) {
            Some(Avail::Off(r)) => (CardState::Off, self.reason(app, r)),
            Some(Avail::Forced(r)) => (CardState::Forced, self.reason(app, r)),
            _ => (CardState::On, String::new()),
        };
        let chips = match state {
            CardState::Off if app.status == Waiting::EnEspera => {
                vec![chip("@en-espera", ChipKind::Warn)]
            }
            CardState::Off => Vec::new(),
            _ => self.chips(app, slot.look),
        };
        let (logo, icon) = self.logo(app);
        Card {
            id: app.id.as_str().into(),
            name: name.into(),
            desc: desc.into(),
            mono: app.mono.as_str().into(),
            logo,
            icon,
            chips: ModelRc::new(VecModel::from(chips)),
            checked: fake::chosen(&self.avail, &self.picked, &app.id),
            state,
            reason: reason.into(),
            warn: app.screen == Screen::Opcionales && app.risk.is_some(),
        }
    }

    fn answer_card(&self, app: &App, answer: &str) -> Card {
        let (logo, icon) = self.logo(app);
        Card {
            id: app.id.as_str().into(),
            name: app.name.as_str().into(),
            desc: if fake::is_winrust(app) { "WinRust" } else { "" }.into(),
            mono: app.mono.as_str().into(),
            logo,
            icon,
            checked: app.id == answer,
            ..Default::default()
        }
    }

    fn visible(&self, slot: &Slot, query: &str) -> Vec<Card> {
        slot.ids
            .iter()
            .filter_map(|id| self.app(id))
            .filter(|a| !matches!(self.avail.get(&a.id), Some(Avail::Off(Reason::Replaces(_)))))
            .filter(|a| {
                !slot.search
                    || query.is_empty()
                    || fold(&a.name).contains(query)
                    || fold(&a.desc).contains(query)
            })
            .map(|a| self.card(a, slot))
            .collect()
    }

    fn chosen(&self, id: &str) -> bool {
        fake::chosen(&self.avail, &self.picked, id)
    }

    fn role_pick(&self, role: &str) -> Option<&App> {
        self.cat
            .apps
            .iter()
            .find(|a| a.roles.iter().any(|r| r == role) && self.chosen(&a.id))
    }

    pub fn refresh(&mut self, app: &AppWindow) {
        self.avail = fake::settle(&self.cat, &mut self.picked, &self.vendors);
        let query = fold(self.query.trim());
        for slot in &self.slots {
            update(&slot.model, self.visible(slot, &query));
        }
        let wizard = app.global::<Wizard>();

        let mut shared = 0;
        for (i, slot) in self.personal.iter().enumerate() {
            let model = &self.slots[*slot].model;
            let picked = model.iter().filter(|c| c.checked).count() as i32;
            let nothing_left =
                model.row_count() > 0 && model.iter().all(|c| c.state == CardState::Off);
            if picked > 1 && !self.slots[*slot].radio && self.slots[*slot].role.is_some() {
                shared += 1;
            }
            let live = SectionLive {
                picked,
                nothing_left,
            };
            if self.personal_live.row_data(i).as_ref() != Some(&live) {
                self.personal_live.set_row_data(i, live);
            }
        }
        wizard.set_shared_roles(shared);
        let interface = self.role_pick("interface");
        wizard.set_interface_id(interface.map(|a| a.id.as_str()).unwrap_or_default().into());
        wizard.set_interface_name(
            interface
                .map(|a| a.name.as_str())
                .unwrap_or_default()
                .into(),
        );
        wizard.set_prompt_id(
            self.role_pick("prompt")
                .map(|a| a.id.as_str())
                .unwrap_or_default()
                .into(),
        );
        wizard.set_terminals_picked(
            self.role_ids("terminal")
                .iter()
                .filter(|id| self.chosen(id))
                .count() as i32,
        );

        let summary: Vec<String> = SUMMARY
            .iter()
            .filter_map(|r| self.cat.roles.iter().find(|x| x.id == *r))
            .map(|role| {
                let picked: Vec<String> = self
                    .role_ids(&role.id)
                    .iter()
                    .filter(|id| self.chosen(id))
                    .map(|id| self.name(id))
                    .collect();
                let who = if picked.is_empty() {
                    role.fallback
                        .as_ref()
                        .map(|f| f.name.clone())
                        .unwrap_or_default()
                } else {
                    picked.join(", ")
                };
                format!("{}: {who}", role.name)
            })
            .collect();
        wizard.set_personal_summary(summary.join(" · ").into());

        let mut total = 0;
        for (i, mut tab) in self.tabs.iter().enumerate() {
            let picked = self
                .optional
                .iter()
                .filter(|(_, t)| *t == i)
                .flat_map(|(slot, _)| &self.slots[*slot].ids)
                .filter(|id| self.chosen(id))
                .count() as i32;
            total += picked;
            if tab.picked != picked {
                tab.picked = picked;
                self.tabs.set_row_data(i, tab);
            }
        }
        wizard.set_optional_picked(total);
        wizard.set_query(self.query.as_str().into());
        wizard.set_matches(
            self.optional
                .iter()
                .map(|(slot, _)| self.slots[*slot].model.row_count() as i32)
                .sum(),
        );

        self.drivers_refresh();
        self.ask();
    }

    fn drivers_refresh(&self) {
        let cards: Vec<Card> = fake::updates()
            .into_iter()
            .map(|u| Card {
                id: u.id.into(),
                name: u.name.into(),
                desc: u.detail.into(),
                mono: u.mono.into(),
                logo: LogoKind::Mono,
                checked: self.drivers.contains(u.id),
                ..Default::default()
            })
            .collect();
        update(&self.updates, cards);
    }

    fn ask(&mut self) {
        let asked = fake::questions(&self.cat, &self.avail, &self.picked);
        for q in &asked {
            let current = self.answers.get(&q.role);
            if !current.is_some_and(|a| q.candidates.contains(a)) {
                self.answers.insert(q.role.clone(), q.default.clone());
            }
        }
        let cards: Vec<Vec<Card>> = asked
            .iter()
            .map(|q| {
                let answer = self.answers.get(&q.role).map_or("", String::as_str);
                q.candidates
                    .iter()
                    .filter_map(|id| self.app(id))
                    .map(|a| self.answer_card(a, answer))
                    .collect()
            })
            .collect();
        if asked == self.asked {
            for (model, cards) in self.question_cards.iter().zip(cards) {
                update(model, cards);
            }
            return;
        }
        self.question_cards = cards
            .into_iter()
            .map(|c| Rc::new(VecModel::from(c)))
            .collect();
        let rows: Vec<Question> = asked
            .iter()
            .zip(&self.question_cards)
            .map(|(q, model)| Question {
                role: q.role.as_str().into(),
                title: self
                    .cat
                    .roles
                    .iter()
                    .find(|r| r.id == q.role)
                    .map(|r| r.name.as_str())
                    .unwrap_or_default()
                    .into(),
                cards: ModelRc::from(model.clone()),
            })
            .collect();
        self.questions.set_vec(rows);
        self.asked = asked;
    }

    pub fn toggle(&mut self, id: &str) -> bool {
        if self.avail.get(id) != Some(&Avail::On) {
            return false;
        }
        if !self.picked.remove(id) {
            self.picked.insert(id.to_owned());
        }
        true
    }

    pub fn pick(&mut self, role: &str, id: &str) -> bool {
        let members = self.role_ids(role);
        if !members.iter().any(|m| m == id) || self.avail.get(id) != Some(&Avail::On) {
            return false;
        }
        for m in &members {
            self.picked.remove(m);
        }
        self.picked.insert(id.to_owned());
        true
    }

    pub fn step(&mut self, role: &str, delta: i32) -> bool {
        let Some(slot) = self
            .slots
            .iter()
            .find(|s| s.radio && s.role.as_deref() == Some(role))
        else {
            return false;
        };
        let cards: Vec<Card> = slot.model.iter().collect();
        let next = Self::next(&cards, delta);
        next.is_some_and(|id| self.pick(role, &id))
    }

    fn next(cards: &[Card], delta: i32) -> Option<String> {
        let current = cards.iter().position(|c| c.checked)?;
        let mut i = current as i32 + delta.signum();
        while i >= 0 && (i as usize) < cards.len() {
            let card = &cards[i as usize];
            if card.state == CardState::On {
                return Some(card.id.to_string());
            }
            i += delta.signum();
        }
        None
    }

    pub fn answer(&mut self, role: &str, id: &str) -> bool {
        let valid = self
            .asked
            .iter()
            .any(|q| q.role == role && q.candidates.iter().any(|c| c == id));
        if valid {
            self.answers.insert(role.to_owned(), id.to_owned());
        }
        valid
    }

    pub fn answer_step(&mut self, role: &str, delta: i32) -> bool {
        let Some(i) = self.asked.iter().position(|q| q.role == role) else {
            return false;
        };
        let cards: Vec<Card> = self.question_cards[i].iter().collect();
        match Self::next(&cards, delta) {
            Some(id) => self.answer(role, &id),
            None => false,
        }
    }

    pub fn toggle_driver(&mut self, id: &str) {
        if !self.drivers.remove(id) {
            self.drivers.insert(id.to_owned());
        }
        self.drivers_refresh();
    }

    pub fn search(&mut self, text: &str) {
        self.query = text.to_owned();
    }
}
