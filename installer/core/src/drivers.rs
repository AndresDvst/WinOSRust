use std::collections::BTreeSet;

use serde::Deserialize;

use crate::hw::PnpDevice;

pub const SEARCH_SCRIPT: &str = include_str!("../../../scripts/drivers-search.ps1");
pub const INSTALL_SCRIPT: &str = include_str!("../../../scripts/drivers-install.ps1");
pub const NEEDS_ADMIN: i32 = 5;

const TITLE_CAP: usize = 120;
const FIELD_CAP: usize = 60;
const LIST_CAP: usize = 200;
const HWID_CAP: usize = 200;
const IGNORED: [u32; 3] = [22, 24, 45];
const MISSING: [u32; 3] = [1, 18, 28];
pub const FIRMWARE: &str =
    "Firmware: instálalo solo si lo necesitas; si falla, el equipo puede no arrancar.";
pub const BY_HAND: &str = "Hay que instalarlo a mano desde Windows Update.";
pub const LICENSE: &str = "Hay que aceptar su licencia en Windows Update.";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct DriverUpdate {
    pub id: String,
    pub title: String,
    pub class: String,
    pub manufacturer: String,
    pub hwid: String,
    pub model: String,
    pub date: String,
    pub problem: i32,
    pub manual: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Display,
    Sound,
    Net,
    Usb,
    System,
    Storage,
    Input,
    Camera,
    Other,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Display => "Gráfica",
            Group::Sound => "Sonido",
            Group::Net => "Red",
            Group::Usb => "USB",
            Group::System => "Chipset y sistema",
            Group::Storage => "Almacenamiento",
            Group::Input => "Entrada",
            Group::Camera => "Cámara",
            Group::Other => "Otros",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Group::Display => "drivers-display",
            Group::Sound => "drivers-sound",
            Group::Net => "drivers-net",
            Group::Usb => "drivers-usb",
            Group::System => "drivers-system",
            Group::Storage => "drivers-storage",
            Group::Input => "drivers-input",
            Group::Camera => "drivers-camera",
            Group::Other => "drivers-other",
        }
    }
}

pub fn group(class: &str) -> Group {
    match class.to_ascii_lowercase().as_str() {
        "display" => Group::Display,
        "media" => Group::Sound,
        "net" | "bluetooth" => Group::Net,
        "usb" | "usbdevice" => Group::Usb,
        "system" => Group::System,
        "hdc" | "scsiadapter" | "diskdrive" => Group::Storage,
        "hidclass" | "keyboard" | "mouse" => Group::Input,
        "camera" | "image" => Group::Camera,
        _ => Group::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub group: Group,
    pub name: String,
    pub detail: String,
    pub maker: String,
    pub info: bool,
    pub firmware: bool,
    pub flag: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Search {
    Found(Vec<DriverUpdate>),
    NeedsAdmin,
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Installed {
    pub ok: Vec<String>,
    pub failed: Vec<(String, String)>,
    pub missing: Vec<String>,
    pub reboot: bool,
    pub titles: Vec<(String, String)>,
    pub skipped_firmware: bool,
    pub manual: Vec<(String, String)>,
}

pub fn update_id(text: &str) -> Option<String> {
    let id = text.trim().to_ascii_lowercase();
    let shape = id.len() == 36
        && id.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        });
    shape.then_some(id)
}

pub fn chosen_found(chosen: &[String], found: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in chosen.iter().filter_map(|c| update_id(c)) {
        if found.contains(&id) && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

fn shown(c: &char) -> bool {
    !c.is_control()
        && !matches!(
            c,
            '\u{00ad}'
                | '\u{061c}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
        )
}

pub(crate) fn cap(text: &str, max: usize) -> String {
    let text: String = text.chars().filter(shown).collect();
    text.trim().chars().take(max).collect()
}

pub fn parse_search(code: Option<i32>, bytes: &[u8], tail: &[String]) -> Search {
    match code {
        None => return Search::Failed("La búsqueda en Windows Update no terminó.".into()),
        Some(NEEDS_ADMIN) => return Search::NeedsAdmin,
        Some(0) => {}
        Some(code) => {
            let why = tail.join(" ");
            let why = if why.trim().is_empty() {
                format!("código {code}")
            } else {
                cap(&why, TITLE_CAP)
            };
            return Search::Failed(format!("Windows Update no respondió ({why})."));
        }
    }
    let bytes = bytes.strip_prefix("\u{feff}".as_bytes()).unwrap_or(bytes);
    let raw: Vec<DriverUpdate> = match serde_json::from_slice(bytes) {
        Ok(raw) => raw,
        Err(err) => {
            return Search::Failed(format!(
                "La respuesta de Windows Update no se entiende: {err}"
            ));
        }
    };
    let mut list: Vec<DriverUpdate> = Vec::new();
    for u in raw {
        let (Some(id), title) = (update_id(&u.id), cap(&u.title, TITLE_CAP)) else {
            continue;
        };
        if title.is_empty() || list.iter().any(|x| x.id == id) || list.len() == LIST_CAP {
            continue;
        }
        list.push(DriverUpdate {
            id,
            title,
            class: cap(&u.class, FIELD_CAP),
            manufacturer: cap(&u.manufacturer, FIELD_CAP),
            hwid: cap(&u.hwid, HWID_CAP),
            model: cap(&u.model, TITLE_CAP),
            date: if known(u.date.trim()) {
                u.date.trim().to_owned()
            } else {
                String::new()
            },
            problem: u.problem,
            manual: match u.manual.trim() {
                "" => String::new(),
                "eula" => "eula".to_owned(),
                _ => "input".to_owned(),
            },
        });
    }
    Search::Found(list)
}

pub fn why_failed(why: &str) -> String {
    match why {
        "input" => "necesita que lo instales a mano desde Windows Update".to_owned(),
        "eula" => "hay que aceptar su licencia".to_owned(),
        "download" => "no se pudo descargar".to_owned(),
        other => other.to_owned(),
    }
}

pub fn parse_install(text: &str, chosen: Option<&[String]>) -> Installed {
    let mut found = Vec::new();
    let mut ok = Vec::new();
    let mut failed: Vec<(String, String)> = Vec::new();
    let mut manual: Vec<(String, String)> = Vec::new();
    let mut titles: Vec<(String, String)> = Vec::new();
    let mut reboot = false;
    let mut skipped_firmware = false;
    for line in text.lines() {
        let mut words = line.trim_start_matches('\u{feff}').trim().splitn(3, ' ');
        let (word, id) = (words.next(), words.next().and_then(update_id));
        let rest = words.next().unwrap_or_default().trim();
        match (word, id) {
            (Some("reboot"), None) => reboot = true,
            (Some("firmware"), Some(_)) => skipped_firmware = true,
            (Some("found"), Some(id)) => found.push(id),
            (Some("ok"), Some(id)) => ok.push(id),
            (Some("failed"), Some(id)) => failed.push((id, rest.to_owned())),
            (Some("manual"), Some(id)) => manual.push((id, rest.to_owned())),
            (Some("title"), Some(id)) if !rest.is_empty() => {
                titles.push((id, cap(rest, TITLE_CAP)))
            }
            _ => {}
        }
    }
    let all = found.clone();
    let chosen = chosen.unwrap_or(&all);
    let target = chosen_found(chosen, &found);
    let mut result = Installed {
        reboot,
        skipped_firmware,
        ..Installed::default()
    };
    for id in &target {
        let by_hand = manual.iter().find(|(m, _)| m == id);
        match failed.iter().find(|(f, _)| f == id) {
            Some(hit) => result.failed.push(hit.clone()),
            None if by_hand.is_some() => result.manual.extend(by_hand.cloned()),
            None if ok.contains(id) => result.ok.push(id.clone()),
            None => result.failed.push((id.clone(), String::new())),
        }
        if let Some(t) = titles.iter().find(|(t, _)| t == id)
            && !result.titles.contains(t)
        {
            result.titles.push(t.clone());
        }
    }
    for id in chosen {
        let id = update_id(id).unwrap_or_else(|| id.clone());
        if !target.contains(&id) && !result.missing.contains(&id) {
            result.missing.push(id);
        }
    }
    result
}

fn parts(u: &DriverUpdate) -> Option<(&str, &str, &str)> {
    let mut it = u.title.split(" - ");
    let (a, b, c) = (it.next()?, it.next()?, it.next()?);
    it.next().is_none().then_some((a, b, c))
}

pub fn card_name(u: &DriverUpdate) -> String {
    parts(u).map_or_else(
        || u.title.clone(),
        |(who, what, _)| format!("{who} · {what}"),
    )
}

pub fn card_detail(u: &DriverUpdate) -> String {
    let what = parts(u)
        .map(|(_, _, version)| version.trim())
        .filter(|v| !v.is_empty())
        .or((!u.date.is_empty()).then_some(u.date.as_str()));
    match (what, u.manufacturer.as_str()) {
        (Some(what), "") => format!("Nuevo: {what}"),
        (Some(what), maker) => format!("Nuevo: {what} · {maker}"),
        (None, maker) => maker.to_owned(),
    }
}

fn is_date(text: &str) -> bool {
    text.len() == 10
        && text.char_indices().all(|(i, c)| match i {
            4 | 7 => c == '-',
            _ => c.is_ascii_digit(),
        })
}

fn known(text: &str) -> bool {
    is_date(text) && &text[..4] >= "1980"
}

fn numbers(version: &str) -> Option<Vec<u64>> {
    version.trim().split('.').map(|p| p.parse().ok()).collect()
}

fn missing(d: &PnpDevice) -> bool {
    match d.problem {
        Some(code) if IGNORED.contains(&code) => false,
        Some(code) if MISSING.contains(&code) => true,
        Some(_) => d.class.trim().is_empty() || d.class.trim().eq_ignore_ascii_case("Unknown"),
        None => d.class.trim().eq_ignore_ascii_case("Unknown"),
    }
}

fn faulty(d: &PnpDevice) -> bool {
    d.problem.is_some_and(|code| !IGNORED.contains(&code))
}

pub fn matched(u: &DriverUpdate, pnp: &[PnpDevice]) -> Vec<usize> {
    let hwid = u.hwid.trim();
    if hwid.is_empty() {
        return Vec::new();
    }
    let hit = |ids: fn(&PnpDevice) -> &[String]| -> Vec<usize> {
        (0..pnp.len())
            .filter(|&i| {
                ids(&pnp[i])
                    .iter()
                    .any(|id| id.trim().eq_ignore_ascii_case(hwid))
            })
            .collect()
    };
    let by_hardware = hit(|d| &d.hardware);
    if by_hardware.is_empty() {
        hit(|d| &d.compatible)
    } else {
        by_hardware
    }
}

pub fn newer(u: &DriverUpdate, d: &PnpDevice) -> bool {
    if missing(d) || faulty(d) || !known(&u.date) || !known(&d.date) {
        return true;
    }
    match u.date.cmp(&d.date) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => {
            let offered = parts(u).and_then(|(_, _, v)| numbers(v));
            match (offered, numbers(&d.version)) {
                (Some(a), Some(b)) => a > b,
                _ => true,
            }
        }
    }
}

pub fn offered(found: Vec<DriverUpdate>, pnp: &[PnpDevice]) -> Vec<DriverUpdate> {
    found
        .into_iter()
        .filter(|u| {
            let hits = matched(u, pnp);
            hits.is_empty() || hits.iter().any(|&i| newer(u, &pnp[i]))
        })
        .collect()
}

pub fn firmware(u: &DriverUpdate, pnp: &[PnpDevice]) -> bool {
    u.class.trim().eq_ignore_ascii_case("Firmware")
        || matched(u, pnp)
            .iter()
            .any(|&i| pnp[i].class.trim().eq_ignore_ascii_case("Firmware"))
}

fn trouble(d: &PnpDevice, searched: bool) -> Option<String> {
    if missing(d) {
        let lead = if searched {
            "Windows Update no tiene driver"
        } else {
            "Sin driver"
        };
        let text = match d.problem {
            Some(code) => format!("{lead} (código {code})"),
            None => lead.to_owned(),
        };
        let id = d
            .hardware
            .first()
            .map(|id| cap(id, HWID_CAP))
            .unwrap_or_default();
        return Some(match id.as_str() {
            "" => text,
            id => format!(
                "{text} · {}",
                id.replace('&', "&\u{200b}").replace('\\', "\\\u{200b}")
            ),
        });
    }
    match d.problem {
        Some(code) if !IGNORED.contains(&code) => Some(format!("Con error (código {code})")),
        _ => None,
    }
}

fn device_name(d: &PnpDevice) -> String {
    match cap(&d.name, TITLE_CAP) {
        name if name.is_empty() => "Dispositivo sin nombre".to_owned(),
        name => name,
    }
}

fn rank(d: &PnpDevice) -> u8 {
    if missing(d) {
        0
    } else if faulty(d) {
        1
    } else {
        2
    }
}

pub fn entries(found: Option<&[DriverUpdate]>, pnp: &[PnpDevice]) -> Vec<Entry> {
    let mut covered = BTreeSet::new();
    let mut out: Vec<Entry> = found
        .unwrap_or_default()
        .iter()
        .map(|u| {
            let hits = matched(u, pnp);
            covered.extend(hits.iter().copied());
            let device = hits.iter().map(|&i| &pnp[i]).min_by_key(|d| rank(d));
            let firmware = firmware(u, pnp);
            let by_hand = match u.manual.as_str() {
                "input" => Some(BY_HAND),
                "eula" => Some(LICENSE),
                _ => None,
            };
            let lost = u32::try_from(u.problem).is_ok_and(|code| MISSING.contains(&code));
            let flag = match device {
                Some(d) if missing(d) => Some("Sin driver"),
                None if lost => Some("Sin driver"),
                Some(d) if faulty(d) => Some("Con error"),
                _ => None,
            };
            Entry {
                id: u.id.clone(),
                group: device.map_or(Group::Other, |d| group(&d.class)),
                name: device.map_or_else(|| card_name(u), device_name),
                detail: match by_hand {
                    Some(text) if firmware => format!("{FIRMWARE} {text}"),
                    Some(text) => text.to_owned(),
                    None if firmware => FIRMWARE.to_owned(),
                    None => card_detail(u),
                },
                maker: u.manufacturer.clone(),
                info: by_hand.is_some(),
                firmware,
                flag,
            }
        })
        .collect();
    for (i, d) in pnp.iter().enumerate() {
        if covered.contains(&i) {
            continue;
        }
        if let Some(detail) = trouble(d, found.is_some()) {
            out.push(Entry {
                id: format!("dev:{i}"),
                group: group(&d.class),
                name: device_name(d),
                detail,
                maker: cap(&d.name, TITLE_CAP),
                info: true,
                firmware: false,
                flag: None,
            });
        }
    }
    out.sort_by_key(|e| e.group);
    out
}

pub fn mono(name: &str) -> String {
    let mut letters = name.chars().filter(|c| c.is_alphanumeric());
    match letters.next() {
        None => "?".into(),
        Some(first) => first
            .to_uppercase()
            .chain(letters.next().into_iter().flat_map(char::to_lowercase))
            .collect(),
    }
}
