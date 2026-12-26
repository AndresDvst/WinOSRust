use std::path::PathBuf;

use serde_json::{Map, Value};

use crate::catalog::{Action, FileMode, Hive, RegType};
use crate::rules::{Prompt, Themes};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roots {
    pub appdata: PathBuf,
    pub local_appdata: PathBuf,
    pub profile: PathBuf,
    pub documents: PathBuf,
}

pub const PROFILES: [&str; 2] = [
    r"%DOCUMENTS%\WindowsPowerShell\Microsoft.PowerShell_profile.ps1",
    r"%DOCUMENTS%\PowerShell\Microsoft.PowerShell_profile.ps1",
];
const NOT_ADMIN: &str = "if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {";
const POLICY_KEY: &str = r"Software\Microsoft\PowerShell\1\ShellIds\Microsoft.PowerShell";

pub fn expand(path: &str, roots: &Roots) -> Option<PathBuf> {
    let (root, rest) = [
        ("%APPDATA%\\", &roots.appdata),
        ("%LOCALAPPDATA%\\", &roots.local_appdata),
        ("%USERPROFILE%\\", &roots.profile),
        ("%DOCUMENTS%\\", &roots.documents),
    ]
    .into_iter()
    .find_map(|(prefix, root)| Some((root, path.strip_prefix(prefix)?)))?;
    let parts: Vec<&str> = rest.split('\\').collect();
    let clean = parts.iter().all(|part| {
        !part.is_empty()
            && *part != "."
            && *part != ".."
            && !part.chars().any(|c| {
                c.is_control() || matches!(c, '/' | ':' | '%' | '*' | '?' | '"' | '<' | '>' | '|')
            })
    });
    clean.then(|| {
        let mut out = root.clone();
        out.extend(parts);
        out
    })
}

fn markers(id: &str) -> (String, String) {
    (
        format!("# >>> winosrust:{id} >>>"),
        format!("# <<< winosrust:{id} <<<"),
    )
}

pub fn block(existing: &str, id: &str, body: &str) -> Option<String> {
    let (start, end) = markers(id);
    let mut lines = Vec::new();
    let mut at = 0;
    for line in existing.split_inclusive('\n') {
        lines.push((at, at + line.len(), line.trim()));
        at += line.len();
    }
    let find = |marker: &str| -> Vec<(usize, usize)> {
        lines
            .iter()
            .filter(|(_, _, l)| *l == marker)
            .map(|(a, b, _)| (*a, *b))
            .collect()
    };
    let mut ours = String::new();
    for line in [start.as_str()]
        .into_iter()
        .chain(body.lines())
        .chain([end.as_str()])
    {
        ours.push_str(line);
        ours.push_str("\r\n");
    }
    match (find(&start).as_slice(), find(&end).as_slice()) {
        ([], []) => {
            let mut out = existing.to_owned();
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str("\r\n");
            }
            out.push_str(&ours);
            Some(out)
        }
        ([(from, _)], [(_, to)]) if from < to => {
            Some(format!("{}{ours}{}", &existing[..*from], &existing[*to..]))
        }
        _ => None,
    }
}

fn merge(into: &mut Map<String, Value>, patch: &Map<String, Value>) -> Option<()> {
    for (key, value) in patch {
        match (into.get_mut(key), value) {
            (Some(Value::Object(inner)), Value::Object(more)) => merge(inner, more)?,
            (Some(_), Value::Object(_)) => return None,
            _ => {
                into.insert(key.clone(), value.clone());
            }
        }
    }
    Some(())
}

pub fn json_merge(existing: Option<&str>, patch: &str) -> Option<String> {
    let Ok(Value::Object(patch)) = serde_json::from_str::<Value>(patch) else {
        return None;
    };
    let text = existing.map(|t| t.trim_start_matches('\u{feff}'));
    let mut current = match text {
        Some(t) if !t.trim().is_empty() => match serde_json::from_str::<Value>(t) {
            Ok(Value::Object(map)) => map,
            _ => return None,
        },
        _ => Map::new(),
    };
    let before = current.clone();
    merge(&mut current, &patch)?;
    match existing {
        Some(original) if before == current && !original.trim().is_empty() => {
            Some(original.to_owned())
        }
        _ => serde_json::to_string_pretty(&Value::Object(current))
            .ok()
            .map(|t| t + "\n"),
    }
}

fn profile_block(text: String) -> Vec<Action> {
    let policy = Action::Registry {
        hive: Hive::Hkcu,
        key: POLICY_KEY.to_owned(),
        name: "ExecutionPolicy".to_owned(),
        value_type: RegType::Sz,
        value: "RemoteSigned".to_owned(),
        overwrite: vec!["Undefined".to_owned(), "Restricted".to_owned()],
    };
    let text = format!("{NOT_ADMIN}\n{text}\n}}");
    std::iter::once(policy)
        .chain(PROFILES.iter().map(|path| Action::File {
            path: (*path).to_owned(),
            mode: FileMode::Block,
            json: String::new(),
            text: text.clone(),
        }))
        .collect()
}

pub(crate) fn profile_actions(app: &str, themes: &Themes) -> Vec<Action> {
    let text = match (app, &themes.prompt, &themes.fastfetch) {
        ("oh-my-posh", Some(Prompt::Omp(theme)), _) => format!(
            "oh-my-posh init pwsh --config \"$env:POSH_THEMES_PATH\\{theme}.omp.json\" | Invoke-Expression"
        ),
        ("starship", Some(Prompt::Starship(preset)), _) => format!(
            "if (-not (Test-Path \"$HOME\\.config\\starship.toml\")) {{ New-Item -ItemType Directory -Force \"$HOME\\.config\" | Out-Null; starship preset {preset} -o \"$HOME\\.config\\starship.toml\" }}\nInvoke-Expression (&starship init powershell)"
        ),
        ("fastfetch", _, Some(preset)) => format!("fastfetch --config {preset}"),
        _ => return Vec::new(),
    };
    profile_block(text)
}
