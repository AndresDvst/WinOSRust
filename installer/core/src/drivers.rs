use serde::Deserialize;

pub const SEARCH_SCRIPT: &str = include_str!("../../../scripts/drivers-search.ps1");
pub const INSTALL_SCRIPT: &str = include_str!("../../../scripts/drivers-install.ps1");
pub const NEEDS_ADMIN: i32 = 5;

const TITLE_CAP: usize = 120;
const FIELD_CAP: usize = 60;
const LIST_CAP: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct DriverUpdate {
    pub id: String,
    pub title: String,
    pub class: String,
    pub manufacturer: String,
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

fn cap(text: &str, max: usize) -> String {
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
        });
    }
    Search::Found(list)
}

pub fn parse_install(text: &str, chosen: Option<&[String]>) -> Installed {
    let mut found = Vec::new();
    let mut ok = Vec::new();
    let mut failed: Vec<(String, String)> = Vec::new();
    let mut titles: Vec<(String, String)> = Vec::new();
    let mut reboot = false;
    for line in text.lines() {
        let mut words = line.trim_start_matches('\u{feff}').trim().splitn(3, ' ');
        let (word, id) = (words.next(), words.next().and_then(update_id));
        let rest = words.next().unwrap_or_default().trim();
        match (word, id) {
            (Some("reboot"), None) => reboot = true,
            (Some("found"), Some(id)) => found.push(id),
            (Some("ok"), Some(id)) => ok.push(id),
            (Some("failed"), Some(id)) => failed.push((id, rest.to_owned())),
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
        ..Installed::default()
    };
    for id in &target {
        match failed.iter().find(|(f, _)| f == id) {
            Some(hit) => result.failed.push(hit.clone()),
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

fn class_name(class: &str) -> String {
    match class.to_ascii_lowercase().as_str() {
        "display" => "Gráfica".into(),
        "media" => "Audio".into(),
        "net" => "Red".into(),
        "system" => "Sistema".into(),
        "hidclass" => "Entrada".into(),
        "image" | "camera" => "Cámara".into(),
        "printer" => "Impresora".into(),
        "" => "Driver".into(),
        _ => class.to_owned(),
    }
}

pub fn card_name(u: &DriverUpdate) -> String {
    parts(u).map_or_else(
        || u.title.clone(),
        |(who, what, _)| format!("{who} · {what}"),
    )
}

pub fn card_detail(u: &DriverUpdate) -> String {
    let class = class_name(&u.class);
    parts(u).map_or(class.clone(), |(_, _, version)| {
        format!("{class} · {version}")
    })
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
