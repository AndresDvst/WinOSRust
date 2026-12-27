use crate::drivers::cap;

pub const APPX_SCRIPT: &str = include_str!("../../../scripts/appx-remove.ps1");

const WHY_CAP: usize = 120;

pub const REMOVABLE: &[(&str, &str)] = &[
    ("Noticias", "Microsoft.BingNews"),
    ("Clima", "Microsoft.BingWeather"),
    ("Solitario", "Microsoft.MicrosoftSolitaireCollection"),
    ("Clipchamp", "Clipchamp.Clipchamp"),
    ("Copilot", "Microsoft.Copilot"),
    ("Calculadora", "Microsoft.WindowsCalculator"),
    ("Notas rápidas", "Microsoft.MicrosoftStickyNotes"),
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Removed {
    pub removed: Vec<String>,
    pub missing: Vec<String>,
    pub failed: Vec<(String, String)>,
}

pub fn removable(package: &str) -> bool {
    REMOVABLE.iter().any(|(_, p)| *p == package)
}

pub fn display(package: &str) -> &str {
    REMOVABLE
        .iter()
        .find(|(_, p)| *p == package)
        .map_or(package, |(name, _)| name)
}

pub fn parse_removed(text: &str, names: &[String]) -> Removed {
    let mut ok = Vec::new();
    let mut missing = Vec::new();
    let mut partial: Vec<(&str, String)> = Vec::new();
    let mut failed: Vec<(&str, String)> = Vec::new();
    for line in text.lines() {
        let mut words = line.trim_start_matches('\u{feff}').trim().splitn(3, ' ');
        let (word, name) = (words.next(), words.next().unwrap_or_default());
        let rest = words.next().unwrap_or_default();
        match word {
            Some("ok") => ok.push(name),
            Some("missing") => missing.push(name),
            Some("partial") => partial.push((name, cap(rest, WHY_CAP))),
            Some("failed") => failed.push((name, cap(rest, WHY_CAP))),
            _ => {}
        }
    }
    let mut result = Removed::default();
    for name in names {
        if result.removed.contains(name)
            || result.missing.contains(name)
            || result.failed.iter().any(|(n, _)| n == name)
        {
            continue;
        }
        let failure = failed.iter().find(|(n, _)| n == name);
        if let (None, Some((_, why))) = (failure, partial.iter().find(|(n, _)| n == name)) {
            result.removed.push(name.clone());
            result.failed.push((
                name.clone(),
                format!("se quitó para las cuentas actuales, pero no de la imagen: {why}"),
            ));
            continue;
        }
        match failure {
            Some((_, why)) => result.failed.push((name.clone(), why.clone())),
            None if ok.contains(&name.as_str()) => result.removed.push(name.clone()),
            None if missing.contains(&name.as_str()) => result.missing.push(name.clone()),
            None => result.failed.push((name.clone(), String::new())),
        }
    }
    result
}
