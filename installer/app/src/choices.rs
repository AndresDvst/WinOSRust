use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use slint::{Color, ComponentHandle, Image, Model, ModelRc, SharedString, Timer, VecModel};
use winosrust_core::catalog::{
    App, Catalog, Flag, RoleMode, Savings, Screen, Source, Status as Waiting, Theme,
};
use winosrust_core::drivers::{
    DriverUpdate, Entry, Group, Search, chosen_found, entries, firmware, mono, offered,
};
use winosrust_core::hw::{Detected, Device, DeviceKind, PnpDevice, vendors_of};
use winosrust_core::rules::{self, Avail, Env, Reason, Resolution, RuleError, Selection};
use winosrust_core::text::fold;

pub mod icons;
mod preview;

use crate::live::{ELEVATED, Host};
use crate::sys::fake;
use crate::{
    AppWindow, Card, CardState, ChipData, ChipKind, DriverScan, LogoKind, Logos, PromptTheme,
    Question, Section, SectionLive, StepRow, Wizard,
};

pub const SEARCH_CRASHED: &str = "La búsqueda se detuvo por un fallo interno.";
pub const ALL_DRIVERS: &str = "all";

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
    env: Env,
    sel: Selection,
    drivers: BTreeSet<String>,
    query: String,
    avail: BTreeMap<String, Avail>,
    replaced: BTreeSet<String>,
    errors: Vec<RuleError>,
    slots: Vec<Slot>,
    personal: Vec<usize>,
    personal_live: Rc<VecModel<SectionLive>>,
    optional: Vec<usize>,
    updates: Rc<VecModel<Card>>,
    asked: Vec<rules::Question>,
    questions: Rc<VecModel<Question>>,
    question_cards: Vec<Rc<VecModel<Card>>>,
    host: Option<Arc<dyn Host>>,
    found: Vec<DriverUpdate>,
    pnp: Vec<PnpDevice>,
    driver_groups: Rc<VecModel<Section>>,
    group_models: Vec<(Group, Rc<VecModel<Card>>)>,
    searched: bool,
    scan: DriverScan,
    all_drivers: bool,
    inbox: Option<Receiver<Search>>,
    pub poll: Timer,
    fetched: HashMap<String, Image>,
    icon_inbox: Option<Receiver<(String, icons::Found)>>,
    icons_asked: bool,
    pub icon_poll: Timer,
}

fn is_winrust(app: &App) -> bool {
    matches!(app.source, Some(Source::Winrust { .. }))
}

fn chip(text: &str, kind: ChipKind) -> ChipData {
    ChipData {
        text: text.into(),
        kind,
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
        && a.lead == b.lead
        && a.state == b.state
        && a.reason == b.reason
        && a.name == b.name
        && a.desc == b.desc
        && a.logo == b.logo
        && a.icon == b.icon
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

fn hardware_card(device: &Device) -> crate::Hardware {
    crate::Hardware {
        kind: match device.kind {
            DeviceKind::Gpu => "gpu".into(),
            DeviceKind::Cpu => "cpu".into(),
        },
        name: device.name.as_str().into(),
        mono: mono(&device.name).into(),
    }
}

impl Choices {
    pub fn new(app: &AppWindow) -> Self {
        Self::with_host(app, None)
    }

    pub fn with_host(app: &AppWindow, host: Option<Arc<dyn Host>>) -> Self {
        let cat = host
            .as_deref()
            .map_or_else(Catalog::embedded, |h| h.catalog());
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
            env: Env::default(),
            sel: Selection {
                picked: fake::picked(),
                ..Selection::default()
            },
            drivers: BTreeSet::new(),
            query: String::new(),
            avail: BTreeMap::new(),
            replaced: BTreeSet::new(),
            errors: Vec::new(),
            slots: Vec::new(),
            personal: Vec::new(),
            personal_live: Rc::new(VecModel::default()),
            optional: Vec::new(),
            updates: Rc::new(VecModel::default()),
            asked: Vec::new(),
            questions: Rc::new(VecModel::default()),
            question_cards: Vec::new(),
            host,
            found: Vec::new(),
            pnp: Vec::new(),
            driver_groups: Rc::new(VecModel::default()),
            group_models: Vec::new(),
            searched: false,
            scan: DriverScan::Searching,
            all_drivers: true,
            inbox: None,
            poll: Timer::default(),
            fetched: HashMap::new(),
            icon_inbox: None,
            icons_asked: false,
            icon_poll: Timer::default(),
        };
        this.detect(app);
        this.build(app);
        this.scan_drivers(app);
        this.refresh(app);
        this
    }

    fn detect(&mut self, app: &AppWindow) {
        let found = match &self.host {
            Some(host) => host.hardware(&self.cat),
            None => {
                let (devices, pnp) = (fake::devices(), fake::pnp());
                Detected {
                    env: Env {
                        vendors: vendors_of(&devices, &pnp),
                        appx: BTreeSet::new(),
                    },
                    devices,
                    pnp,
                    error: None,
                }
            }
        };
        self.env = found.env;
        self.pnp = found.pnp;
        let cards: Vec<crate::Hardware> = found.devices.iter().map(hardware_card).collect();
        let wizard = app.global::<Wizard>();
        wizard.set_hardware(ModelRc::new(VecModel::from(cards)));
        wizard.set_hardware_error(found.error.unwrap_or_default().into());
    }

    fn scan_drivers(&mut self, app: &AppWindow) {
        let Some(host) = self.host.clone() else {
            self.drivers_found(app, Search::Found(fake::updates()));
            return;
        };
        if host.elevated() {
            app.global::<Wizard>().set_can_rescan(false);
            self.drivers_found(app, Search::Failed(ELEVATED.into()));
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.inbox = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(host.search_drivers());
        });
        self.scan = DriverScan::Searching;
        app.global::<Wizard>()
            .set_driver_scan(DriverScan::Searching);
        self.poll.restart();
    }

    pub fn fetch_icons(&mut self) {
        let Some(host) = self
            .host
            .clone()
            .filter(|h| !self.icons_asked && !h.elevated())
        else {
            return;
        };
        self.icons_asked = true;
        let apps: Vec<App> = self
            .cat
            .apps
            .iter()
            .filter(|a| {
                a.screen != Screen::Drivers
                    && !matches!(a.source, Some(Source::Builtin {}))
                    && !a.icon.as_ref().is_some_and(|f| self.icons.contains_key(f))
            })
            .cloned()
            .collect();
        let (tx, rx) = mpsc::channel();
        self.icon_inbox = Some(rx);
        thread::spawn(move || icons::look_up(&*host, &apps, &tx));
        self.icon_poll.restart();
    }

    pub fn poll_icons(&mut self, app: &AppWindow) -> bool {
        let mut got = false;
        loop {
            let next = match &self.icon_inbox {
                Some(rx) => rx.try_recv(),
                None => Err(TryRecvError::Disconnected),
            };
            match next {
                Ok((id, found)) => {
                    if let Some(image) = icons::image(&found) {
                        self.fetched.insert(id, image);
                        got = true;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.icon_inbox = None;
                    self.icon_poll.stop();
                    break;
                }
            }
        }
        if got {
            self.refresh(app);
            self.relogo_steps(app);
        }
        got
    }

    fn relogo(&self, row: &mut StepRow) -> bool {
        match self.fetched.get(row.item.as_str()) {
            Some(image) if row.logo == LogoKind::Mono => {
                row.logo = LogoKind::Image;
                row.icon = image.clone();
                true
            }
            _ => false,
        }
    }

    fn relogo_steps(&self, app: &AppWindow) {
        let wizard = app.global::<Wizard>();
        let steps = wizard.get_steps();
        for i in 0..steps.row_count() {
            if let Some(mut row) = steps.row_data(i)
                && self.relogo(&mut row)
            {
                steps.set_row_data(i, row);
            }
        }
        let mut current = wizard.get_current();
        if self.relogo(&mut current) {
            wizard.set_current(current);
        }
    }

    pub fn searching(&self) -> bool {
        self.scan == DriverScan::Searching
    }

    pub fn poll_drivers(&mut self, app: &AppWindow) -> bool {
        let got = match &self.inbox {
            Some(rx) => rx.try_recv(),
            None => Err(TryRecvError::Disconnected),
        };
        let search = match got {
            Err(TryRecvError::Empty) => return false,
            Ok(search) => search,
            Err(TryRecvError::Disconnected) if self.inbox.is_some() => {
                Search::Failed(SEARCH_CRASHED.into())
            }
            Err(TryRecvError::Disconnected) => {
                self.poll.stop();
                return false;
            }
        };
        self.inbox = None;
        self.poll.stop();
        self.drivers_found(app, search);
        true
    }

    fn drivers_found(&mut self, app: &AppWindow, search: Search) {
        let wizard = app.global::<Wizard>();
        let (scan, error) = match search {
            Search::Found(list) => {
                let list = offered(list, &self.pnp);
                let ids: Vec<String> = list
                    .iter()
                    .filter(|u| u.manual.is_empty())
                    .map(|u| u.id.clone())
                    .collect();
                let kept: Vec<String> = self.drivers.iter().cloned().collect();
                let mut drivers: BTreeSet<String> = chosen_found(&kept, &ids).into_iter().collect();
                drivers.extend(
                    list.iter()
                        .filter(|u| !self.found.iter().any(|f| f.id == u.id))
                        .filter(|u| u.manual.is_empty() && !firmware(u, &self.pnp))
                        .map(|u| u.id.clone()),
                );
                self.drivers = drivers;
                self.found = list;
                self.searched = true;
                (DriverScan::Found, String::new())
            }
            Search::NeedsAdmin => (DriverScan::Later, String::new()),
            Search::Failed(error) => (DriverScan::Failed, error),
        };
        self.scan = scan;
        wizard.set_driver_scan(scan);
        wizard.set_driver_error(error.into());
        self.drivers_refresh();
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
        apps.sort_by_key(|a| is_winrust(a));
        apps.into_iter().map(|a| a.id.clone()).collect()
    }

    fn model(&self, slot: usize) -> ModelRc<Card> {
        ModelRc::from(self.slots[slot].model.clone())
    }

    fn build(&mut self, app: &AppWindow) {
        let wizard = app.global::<Wizard>();

        wizard.set_updates(ModelRc::from(self.updates.clone()));
        wizard.set_driver_groups(ModelRc::from(self.driver_groups.clone()));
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
                    heading: SharedString::new(),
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
                        columns: 2,
                        heading: SharedString::new(),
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

        let groups: Vec<_> = self
            .cat
            .groups
            .iter()
            .filter(|g| g.screen == Screen::Opcionales)
            .cloned()
            .collect();
        let mut optional = Vec::new();
        let mut section: Option<String> = None;
        for group in groups {
            let ids = self
                .ids(|a| a.screen == Screen::Opcionales && a.group.as_deref() == Some(&group.id));
            let count = ids.len();
            let heading = if group.section != section {
                section.clone_from(&group.section);
                group.section.clone().unwrap_or_default()
            } else {
                String::new()
            };
            let slot = self.slot(ids, None, Look::Plain);
            self.slots[slot].search = true;
            self.optional.push(slot);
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
                heading: heading.into(),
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
            None => match self.fetched.get(&app.id) {
                Some(image) => (LogoKind::Image, image.clone()),
                None => (LogoKind::Mono, Image::default()),
            },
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
        let winrust = is_winrust(app);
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

    fn card(&self, app: &App, slot: &Slot) -> Card {
        let label = slot.role.as_ref().and_then(|r| app.labels.get(r));
        let name = label
            .and_then(|l| l.name.clone())
            .unwrap_or_else(|| app.name.clone());
        let desc = label
            .and_then(|l| l.desc.clone())
            .unwrap_or_else(|| app.desc.clone());
        let (state, reason) = match self.avail.get(&app.id) {
            Some(Avail::Off(r)) => (CardState::Off, r.text(&self.cat)),
            Some(Avail::Forced(r @ Reason::Replaces(_))) => {
                (CardState::Replacing, r.text(&self.cat))
            }
            Some(Avail::Forced(r)) => (CardState::Forced, r.text(&self.cat)),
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
            checked: self.chosen(&app.id),
            lead: false,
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
            desc: if is_winrust(app) { "WinRust" } else { "" }.into(),
            mono: app.mono.as_str().into(),
            logo,
            icon,
            checked: app.id == answer,
            lead: app.id == answer,
            ..Default::default()
        }
    }

    fn visible(&self, slot: &Slot, query: &str) -> Vec<Card> {
        let mut cards: Vec<Card> = slot
            .ids
            .iter()
            .filter(|id| !self.replaced.contains(*id))
            .filter(|id| !matches!(self.avail.get(*id), Some(Avail::Off(Reason::NoHardware(_)))))
            .filter_map(|id| self.app(id))
            .filter(|a| {
                !slot.search
                    || query.is_empty()
                    || fold(&a.name).contains(query)
                    || fold(&a.desc).contains(query)
            })
            .map(|a| self.card(a, slot))
            .collect();
        if slot.radio {
            let lead = cards
                .iter()
                .position(|c| c.checked)
                .or_else(|| cards.iter().position(|c| c.state == CardState::On));
            if let Some(i) = lead {
                cards[i].lead = true;
            }
        }
        cards
    }

    fn builtin_of_empty_role(&self, id: &str, counts: impl Fn(&str) -> bool) -> bool {
        self.cat.roles.iter().any(|r| {
            r.mode == RoleMode::Exclusive
                && r.builtin.as_deref() == Some(id)
                && !self
                    .cat
                    .apps
                    .iter()
                    .any(|a| a.id != id && a.roles.contains(&r.id) && counts(&a.id))
        })
    }

    fn chosen(&self, id: &str) -> bool {
        matches!(self.avail.get(id), Some(Avail::Forced(_)))
            || self.sel.picked.contains(id)
            || self.builtin_of_empty_role(id, |a| self.sel.picked.contains(a))
    }

    fn installs(&self, id: &str) -> bool {
        if self.replaced.contains(id) {
            return false;
        }
        match self.avail.get(id) {
            Some(Avail::Forced(_)) => true,
            Some(Avail::On) => {
                self.sel.picked.contains(id)
                    || self.builtin_of_empty_role(id, |a| {
                        self.sel.picked.contains(a) && self.avail.get(a) == Some(&Avail::On)
                    })
            }
            _ => false,
        }
    }

    pub fn errors(&self) -> &[RuleError] {
        &self.errors
    }

    fn role_pick(&self, role: &str) -> Option<&App> {
        self.cat
            .apps
            .iter()
            .find(|a| a.roles.iter().any(|r| r == role) && self.installs(&a.id))
    }

    pub fn refresh(&mut self, app: &AppWindow) {
        self.avail = rules::availability(&self.cat, &self.sel, &self.env);
        self.replaced = self
            .avail
            .values()
            .filter_map(|a| match a {
                Avail::Forced(Reason::Replaces(id)) => Some(id.clone()),
                _ => None,
            })
            .collect();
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
            let installed = self.slots[*slot]
                .ids
                .iter()
                .filter(|id| self.installs(id))
                .count();
            if installed > 1 && !self.slots[*slot].radio && self.slots[*slot].role.is_some() {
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
                .filter(|id| self.installs(id))
                .count() as i32,
        );

        let summary: Vec<String> = SUMMARY
            .iter()
            .filter_map(|r| self.cat.roles.iter().find(|x| x.id == *r))
            .map(|role| {
                let picked: Vec<String> = self
                    .role_ids(&role.id)
                    .iter()
                    .filter(|id| self.installs(id))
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

        let total = self
            .optional
            .iter()
            .flat_map(|slot| &self.slots[*slot].ids)
            .filter(|id| self.installs(id))
            .count() as i32;
        wizard.set_optional_picked(total);
        if wizard.get_query() != self.query.as_str() {
            wizard.set_query(self.query.as_str().into());
        }
        wizard.set_matches(
            self.optional
                .iter()
                .map(|slot| self.slots[*slot].model.row_count() as i32)
                .sum(),
        );

        self.drivers_refresh();
        self.ask();
    }

    fn driver_card(&self, e: &Entry) -> Card {
        Card {
            id: e.id.as_str().into(),
            name: e.name.as_str().into(),
            desc: if e.info { "" } else { e.detail.as_str() }.into(),
            reason: if e.info { e.detail.as_str() } else { "" }.into(),
            mono: mono(&e.maker).into(),
            logo: LogoKind::Mono,
            chips: ModelRc::new(VecModel::from(
                e.flag
                    .map(|text| chip(text, ChipKind::Warn))
                    .into_iter()
                    .collect::<Vec<_>>(),
            )),
            checked: !e.info && self.drivers.contains(&e.id),
            state: if e.info {
                CardState::Off
            } else {
                CardState::On
            },
            warn: e.firmware,
            ..Default::default()
        }
    }

    fn drivers_refresh(&mut self) {
        let later = self.scan == DriverScan::Later;
        let listed = entries(
            (self.searched && !later).then_some(self.found.as_slice()),
            &self.pnp,
        );
        let cards: Vec<Card> = if later {
            vec![Card {
                id: ALL_DRIVERS.into(),
                name: "Instalar los drivers que ofrezca Windows Update".into(),
                desc: "Se buscan con permiso de administrador. Sin firmware ni BIOS.".into(),
                mono: "WU".into(),
                logo: LogoKind::Mono,
                checked: self.all_drivers,
                ..Default::default()
            }]
        } else {
            listed
                .iter()
                .filter(|e| !e.info)
                .map(|e| self.driver_card(e))
                .collect()
        };
        update(&self.updates, cards);
        let mut groups: Vec<(Group, Vec<Card>)> = Vec::new();
        for e in &listed {
            let card = self.driver_card(e);
            match groups.last_mut() {
                Some((group, cards)) if *group == e.group => cards.push(card),
                _ => groups.push((e.group, vec![card])),
            }
        }
        let same_groups = groups.len() == self.group_models.len()
            && groups
                .iter()
                .zip(&self.group_models)
                .all(|((a, _), (b, _))| a == b);
        if same_groups {
            for ((_, cards), (_, model)) in groups.into_iter().zip(&self.group_models) {
                update(model, cards);
            }
            return;
        }
        self.group_models = groups
            .into_iter()
            .map(|(group, cards)| (group, Rc::new(VecModel::from(cards))))
            .collect();
        let sections: Vec<Section> = self
            .group_models
            .iter()
            .map(|(group, model)| Section {
                key: group.key().into(),
                title: group.title().into(),
                columns: 3,
                cards: ModelRc::from(model.clone()),
                ..Default::default()
            })
            .collect();
        self.driver_groups.set_vec(sections);
    }

    fn ask(&mut self) {
        let open = Selection {
            answers: BTreeMap::new(),
            ..self.sel.clone()
        };
        let (resolved, errors) = self.settle(open);
        self.errors = errors;
        let resolved = resolved.map(|r| match r {
            Resolution::Questions(asked) => asked,
            Resolution::Plan(_) => Vec::new(),
        });
        let settled = resolved.is_some();
        let mut asked = resolved.unwrap_or_default();
        for q in &mut asked {
            q.candidates
                .sort_by_key(|id| self.app(id).is_some_and(is_winrust));
        }
        if settled {
            self.sel
                .answers
                .retain(|role, _| asked.iter().any(|q| &q.role == role));
        }
        for q in &asked {
            let current = self.sel.answers.get(&q.role);
            if !current.is_some_and(|a| q.candidates.contains(a)) {
                self.sel.answers.insert(q.role.clone(), q.default.clone());
            }
        }
        let cards: Vec<Vec<Card>> = asked
            .iter()
            .map(|q| {
                let answer = self.sel.answers.get(&q.role).map_or("", String::as_str);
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
        if let Some(Avail::Forced(Reason::Replaces(other))) = self.avail.get(id) {
            let other = other.clone();
            return self.sel.picked.remove(&other);
        }
        if self.sel.picked.remove(id) {
            return true;
        }
        if self.avail.get(id) != Some(&Avail::On) {
            return false;
        }
        self.sel.picked.insert(id.to_owned());
        true
    }

    pub fn pick(&mut self, role: &str, id: &str) -> bool {
        let members = self.role_ids(role);
        if !members.iter().any(|m| m == id) || self.avail.get(id) != Some(&Avail::On) {
            return false;
        }
        for m in &members {
            self.sel.picked.remove(m);
        }
        let builtin = self
            .cat
            .roles
            .iter()
            .any(|r| r.id == role && r.builtin.as_deref() == Some(id));
        if !builtin {
            self.sel.picked.insert(id.to_owned());
        }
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
        let Some(current) = cards.iter().position(|c| c.checked) else {
            return cards
                .iter()
                .find(|c| c.lead && c.state == CardState::On)
                .map(|c| c.id.to_string());
        };
        if delta == 0 {
            return None;
        }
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
            self.sel.answers.insert(role.to_owned(), id.to_owned());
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

    pub fn rescan(&mut self, app: &AppWindow) {
        if self.host.as_ref().is_some_and(|h| h.elevated()) {
            return;
        }
        self.detect(app);
        self.refresh(app);
        if self.inbox.is_none() {
            self.scan_drivers(app);
        }
    }

    pub fn toggle_driver(&mut self, id: &str) {
        if id == ALL_DRIVERS {
            self.all_drivers = !self.all_drivers;
        } else if !self.found.iter().any(|u| u.id == id && u.manual.is_empty()) {
            return;
        } else if !self.drivers.remove(id) {
            self.drivers.insert(id.to_owned());
        }
        self.drivers_refresh();
    }

    pub fn search(&mut self, text: &str) {
        self.query = text.to_owned();
    }
}
