use std::collections::BTreeSet;

use slint::{ModelRc, SharedString, VecModel};
use winosrust_core::catalog::Hardware;
use winosrust_core::run::StepStatus;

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
        ("gpu", "NVIDIA GeForce RTX 3060", "Nv"),
        ("cpu", "Intel Core i5-12400", "In"),
    ]
    .into_iter()
    .map(|(kind, name, mono)| crate::Hardware {
        kind: kind.into(),
        name: name.into(),
        mono: mono.into(),
    })
    .collect()
}

pub fn vendors() -> BTreeSet<Hardware> {
    BTreeSet::from([Hardware::Nvidia, Hardware::Intel])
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

pub fn outcome(step: &str, retried: bool) -> (StepStatus, &'static str) {
    match step {
        "drivers" => (StepStatus::RebootNeeded, ""),
        "install:git" => (StepStatus::AlreadyDone, ""),
        "install:tinycorder" if !retried => (
            StepStatus::Failed,
            "El sha256 no coincide con el del catálogo. No se ha instalado nada.",
        ),
        _ => (StepStatus::Ok, ""),
    }
}

pub fn tail(name: &str) -> Vec<String> {
    vec![
        format!("Buscando {name}…"),
        "Descargando 18,4 MB / 31,0 MB".to_owned(),
        "Comprobando la firma…".to_owned(),
    ]
}
