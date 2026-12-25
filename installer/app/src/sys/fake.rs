use slint::{ModelRc, SharedString, VecModel};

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
