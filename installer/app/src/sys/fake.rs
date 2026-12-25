use std::collections::{BTreeMap, BTreeSet};

use slint::{ModelRc, SharedString, VecModel};
use winosrust_core::catalog::{App, Catalog, Hardware, RoleMode, Source, Status as Waiting};

use crate::{Appx, Check, Level, Status};

fn check(status: Status, title: &str, detail: &str, word: &str) -> Check {
    Check {
        title: title.into(),
        detail: detail.into(),
        status,
        word: word.into(),
    }
}

pub fn checks() -> Vec<Check> {
    vec![
        check(
            Status::Warn,
            "Cuenta sin permisos de administrador",
            "Sin administrador solo se instalan las apps de tu usuario (las de scoop). Los ajustes, los drivers, WinRust y las apps del sistema fallarán.",
            "",
        ),
        check(
            Status::Ok,
            "Windows 11",
            "Windows 11 Pro · 25H2 · compilación 26200",
            "",
        ),
        check(
            Status::Ok,
            "Base detectada",
            "Windows 11 oficial. También funciona sobre MiniOS o la imagen personal de WinOSRust.",
            "Detectada",
        ),
        check(
            Status::Ok,
            "Red",
            "Conectado. Sin red solo se haría lo local; lo demás quedaría «pendiente de red».",
            "",
        ),
        check(Status::Ok, "Espacio en disco", "C: · 61 GB libres", ""),
        check(
            Status::Ok,
            "Reinicio pendiente",
            "No hay ningún reinicio pendiente.",
            "",
        ),
        check(
            Status::Run,
            "winget (App Installer)",
            "No estaba registrado. Lo estamos registrando y volveremos a probar. Si sigue sin estar listo, las apps de winget fallarán.",
            "",
        ),
    ]
}

fn strings(items: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items
            .iter()
            .map(|s| SharedString::from(*s))
            .collect::<Vec<_>>(),
    ))
}

fn level(name: &str, count: i32, blurb: &str, items: &[(&str, &str)]) -> Level {
    let names: Vec<&str> = items.iter().map(|(n, _)| *n).collect();
    let notes: Vec<&str> = items.iter().map(|(_, n)| *n).collect();
    Level {
        name: name.into(),
        count,
        blurb: blurb.into(),
        items: strings(&names),
        notes: strings(&notes),
    }
}

pub fn levels() -> Vec<Level> {
    vec![
        level(
            "Ninguno",
            0,
            "No cambia el sistema. Solo instala lo que elijas.",
            &[],
        ),
        level(
            "Básico",
            4,
            "Lo más seguro: telemetría y apps sugeridas.",
            &[
                ("Sin apps promocionadas", ""),
                ("Sin programas del firmware", ""),
                ("Servicios en manual", ""),
                ("Telemetría apagada", ""),
            ],
        ),
        level(
            "Medio",
            10,
            "Básico más privacidad, limpieza y extras del Explorador.",
            &[
                ("Sin historial de actividad", ""),
                ("Carpetas más rápidas", ""),
                ("Ubicación apagada", "Sin zona horaria automática"),
                ("Sin compartir descargas", ""),
                ("Borrar temporales", ""),
                ("«Finalizar tarea» en la barra", ""),
            ],
        ),
        level(
            "Extremo",
            14,
            "Medio más quitar widgets, OneDrive, la IA de Windows y el menú moderno.",
            &[
                ("Quitar widgets", "Sin deshacer"),
                ("Quitar OneDrive", "Tus archivos se quedan"),
                ("Quitar IA de Windows", "Deshacer parcial"),
                ("Menú contextual clásico", ""),
            ],
        ),
    ]
}

pub fn appx() -> Vec<Appx> {
    [
        ("Noticias", "Microsoft.BingNews"),
        ("Clima", "Microsoft.BingWeather"),
        ("Solitario", "Microsoft.MicrosoftSolitaireCollection"),
        ("Clipchamp", "Clipchamp.Clipchamp"),
        ("Copilot", "Microsoft.Copilot"),
        ("Calculadora", "Microsoft.WindowsCalculator"),
        ("Notas rápidas", "Microsoft.MicrosoftStickyNotes"),
    ]
    .into_iter()
    .map(|(name, package)| Appx {
        name: name.into(),
        package: package.into(),
        checked: false,
    })
    .collect()
}

pub fn detected() -> Vec<crate::Hardware> {
    [
        ("Gráfica", "NVIDIA GeForce RTX 3060", "Nv"),
        ("Procesador", "Intel Core i5-12400", "In"),
    ]
    .into_iter()
    .map(|(kind, name, mono)| crate::Hardware {
        kind: kind.into(),
        name: name.into(),
        mono: mono.into(),
    })
    .collect()
}

pub fn vendors() -> Vec<Hardware> {
    vec![Hardware::Nvidia, Hardware::Intel]
}

pub struct Update {
    pub id: &'static str,
    pub name: &'static str,
    pub detail: &'static str,
    pub mono: &'static str,
}

pub fn updates() -> Vec<Update> {
    vec![
        Update {
            id: "nvidia-display",
            name: "NVIDIA · Display",
            detail: "Gráfica · 32.0.15.6094",
            mono: "Nv",
        },
        Update {
            id: "intel-system",
            name: "Intel · System",
            detail: "Chipset · 10.1.19.5",
            mono: "In",
        },
        Update {
            id: "realtek-media",
            name: "Realtek · Media",
            detail: "Audio · 6.0.9600.1",
            mono: "Re",
        },
    ]
}

pub fn picked() -> BTreeSet<String> {
    [
        "norbanner",
        "rust-search",
        "rtaskmgr-win32",
        "wintools",
        "glint",
        "rustyfiles",
        "brave",
        "beetroot",
        "argus",
        "tinycorder",
        "aeri",
        "winrar",
        "paperbat",
        "hyperbox",
        "alacritty",
        "wezterm",
        "oh-my-posh",
        "fastfetch",
        "zellij",
        "ripgrep",
        "fd",
        "bat",
        "eza",
        "zoxide",
        "gitui",
        "dorion",
        "rqbit",
        "claude-code",
        "codex-cli",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Avail {
    On,
    Off(Reason),
    Forced(Reason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    Waiting(String),
    NoHardware(Hardware),
    OnlyWith { item: String, role: String },
    Conflict { item: String, with: String },
    Needs(String),
    Max(u8),
    Always,
    RequiredBy(Vec<String>),
    Replaces(String),
}

pub fn is_winrust(app: &App) -> bool {
    matches!(app.source, Some(Source::Winrust { .. }))
}

fn exclusive_role(cat: &Catalog, app: &App) -> Option<String> {
    app.roles
        .iter()
        .filter_map(|id| cat.roles.iter().find(|r| &r.id == id))
        .find(|r| r.mode == RoleMode::Exclusive)
        .map(|r| r.id.clone())
}

fn find<'a>(cat: &'a Catalog, id: &str) -> Option<&'a App> {
    cat.apps.iter().find(|a| a.id == id)
}

fn conflict(cat: &Catalog, app: &App, picked: &BTreeSet<String>) -> Option<String> {
    if exclusive_role(cat, app).is_some() {
        return None;
    }
    app.conflicts
        .iter()
        .find(|c| picked.contains(*c))
        .cloned()
        .or_else(|| {
            cat.apps
                .iter()
                .find(|b| picked.contains(&b.id) && b.conflicts.contains(&app.id))
                .map(|b| b.id.clone())
        })
}

pub fn availability(
    cat: &Catalog,
    picked: &BTreeSet<String>,
    vendors: &[Hardware],
) -> BTreeMap<String, Avail> {
    let mut out = BTreeMap::new();
    for app in &cat.apps {
        let only_with = app.requires.iter().find_map(|r| {
            let role = find(cat, r).and_then(|req| exclusive_role(cat, req))?;
            (!picked.contains(r)).then(|| (r.clone(), role))
        });
        let avail = if app.always {
            Avail::Forced(Reason::Always)
        } else if let Some(hw) = app.requires_hw.filter(|hw| !vendors.contains(hw)) {
            Avail::Off(Reason::NoHardware(hw))
        } else if app.status == Waiting::EnEspera {
            Avail::Off(Reason::Waiting(app.id.clone()))
        } else if let Some((item, role)) = only_with {
            Avail::Off(Reason::OnlyWith { item, role })
        } else if let Some(with) = conflict(cat, app, picked) {
            Avail::Off(Reason::Conflict {
                item: app.id.clone(),
                with,
            })
        } else {
            Avail::On
        };
        out.insert(app.id.clone(), avail);
    }
    for app in &cat.apps {
        if out[&app.id] != Avail::On || exclusive_role(cat, app).is_some() {
            continue;
        }
        let blocked = app
            .requires
            .iter()
            .find(|r| matches!(out.get(*r), Some(Avail::Off(_))));
        if let Some(r) = blocked {
            let reason = match &app.otherwise {
                Some(alt) => Reason::Replaces(alt.clone()),
                None => Reason::Needs(r.clone()),
            };
            out.insert(app.id.clone(), Avail::Off(reason));
        }
    }
    for role in cat.roles.iter().filter(|r| r.mode == RoleMode::UpTo) {
        let max = role.max.unwrap_or(1);
        let members: Vec<&App> = cat
            .apps
            .iter()
            .filter(|a| a.roles.contains(&role.id))
            .collect();
        let taken = members
            .iter()
            .filter(|a| picked.contains(&a.id) && out[&a.id] == Avail::On)
            .count();
        if taken >= usize::from(max) {
            for app in members {
                if !picked.contains(&app.id) && out[&app.id] == Avail::On {
                    out.insert(app.id.clone(), Avail::Off(Reason::Max(max)));
                }
            }
        }
    }
    let mut needed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for app in cat
        .apps
        .iter()
        .filter(|a| picked.contains(&a.id) && out[&a.id] == Avail::On)
    {
        for r in &app.requires {
            if out.get(r) == Some(&Avail::On) {
                needed.entry(r.clone()).or_default().push(app.id.clone());
            }
        }
    }
    for (id, by) in needed {
        out.insert(id, Avail::Forced(Reason::RequiredBy(by)));
    }
    out
}

pub fn settle(
    cat: &Catalog,
    picked: &mut BTreeSet<String>,
    vendors: &[Hardware],
) -> BTreeMap<String, Avail> {
    loop {
        let avail = availability(cat, picked, vendors);
        let before = picked.len();
        picked.retain(|id| matches!(avail.get(id), Some(Avail::On | Avail::Forced(_))));
        if picked.len() == before {
            return avail;
        }
    }
}

pub fn chosen(avail: &BTreeMap<String, Avail>, picked: &BTreeSet<String>, id: &str) -> bool {
    match avail.get(id) {
        Some(Avail::Forced(_)) => true,
        Some(Avail::On) => picked.contains(id),
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub role: String,
    pub candidates: Vec<String>,
    pub default: String,
}

pub fn questions(
    cat: &Catalog,
    avail: &BTreeMap<String, Avail>,
    picked: &BTreeSet<String>,
) -> Vec<Ask> {
    cat.roles
        .iter()
        .filter(|r| r.mode != RoleMode::Exclusive)
        .filter_map(|role| {
            let mut candidates: Vec<&App> = cat
                .apps
                .iter()
                .filter(|a| a.roles.contains(&role.id) && chosen(avail, picked, &a.id))
                .collect();
            if candidates.len() < 2 {
                return None;
            }
            candidates.sort_by_key(|a| is_winrust(a));
            Some(Ask {
                role: role.id.clone(),
                default: candidates[0].id.clone(),
                candidates: candidates.iter().map(|a| a.id.clone()).collect(),
            })
        })
        .collect()
}
