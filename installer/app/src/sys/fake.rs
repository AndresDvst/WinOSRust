use std::collections::BTreeSet;

use slint::{ModelRc, SharedString, VecModel};
use winosrust_core::catalog::Hardware;
use winosrust_core::drivers::DriverUpdate;
use winosrust_core::hw::{Device, devices as devices_from, vendors_of};

use crate::{Appx, Check, Level, Status};

#[cfg(not(windows))]
mod executor;

#[cfg(not(windows))]
pub use executor::Executor;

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
                ("Borrar temporales", "Sin deshacer"),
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

pub fn devices() -> Vec<Device> {
    devices_from(
        &[(
            "NVIDIA GeForce RTX 3060".into(),
            r"PCI\VEN_10DE&DEV_2504".into(),
        )],
        Some(("GenuineIntel".into(), "Intel Core i5-12400".into())),
    )
}

pub fn vendors() -> BTreeSet<Hardware> {
    vendors_of(&devices())
}

pub fn updates() -> Vec<DriverUpdate> {
    [
        (
            "3f8d5c1a-6b2e-4c7d-9a10-2b3c4d5e6f70",
            "NVIDIA - Display - 32.0.15.6094",
            "Display",
            "NVIDIA",
        ),
        (
            "5a6b7c8d-1e2f-4a3b-8c4d-5e6f7a8b9c0d",
            "Intel - System - 10.1.19.5",
            "System",
            "Intel",
        ),
        (
            "9e8d7c6b-5a4f-4e3d-8c2b-1a0f9e8d7c6b",
            "Realtek - Media - 6.0.9600.1",
            "MEDIA",
            "Realtek",
        ),
    ]
    .into_iter()
    .map(|(id, title, class, manufacturer)| DriverUpdate {
        id: id.into(),
        title: title.into(),
        class: class.into(),
        manufacturer: manufacturer.into(),
    })
    .collect()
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
