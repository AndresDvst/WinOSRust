use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::rules::TweakLevel;

pub const LEVELS: &str = include_str!("../../../catalog/tweak-levels.toml");
pub const WINUTIL_TWEAKS: &str = include_str!("../../../third_party/winutil/config/tweaks.json");
pub const WINUTIL_FUNCTIONS: &[(&str, &str)] = &[
    (
        "Invoke-WinUtilExplorerUpdate.ps1",
        include_str!(
            "../../../third_party/winutil/functions/private/Invoke-WinUtilExplorerUpdate.ps1"
        ),
    ),
    (
        "Invoke-WinUtilScript.ps1",
        include_str!("../../../third_party/winutil/functions/private/Invoke-WinUtilScript.ps1"),
    ),
    (
        "Invoke-WinUtilTweaks.ps1",
        include_str!("../../../third_party/winutil/functions/private/Invoke-WinUtilTweaks.ps1"),
    ),
    (
        "Set-WinUtilClassicContextMenu.ps1",
        include_str!(
            "../../../third_party/winutil/functions/private/Set-WinUtilClassicContextMenu.ps1"
        ),
    ),
    (
        "Set-WinUtilRegistry.ps1",
        include_str!("../../../third_party/winutil/functions/private/Set-WinUtilRegistry.ps1"),
    ),
    (
        "Set-WinUtilService.ps1",
        include_str!("../../../third_party/winutil/functions/private/Set-WinUtilService.ps1"),
    ),
    (
        "Write-WinUtilLog.ps1",
        include_str!("../../../third_party/winutil/functions/private/Write-WinUtilLog.ps1"),
    ),
];
pub const RESTORE_SCRIPT: &str = include_str!("../../../scripts/restore.ps1");
pub const TWEAKS_SCRIPT: &str = include_str!("../../../scripts/tweaks.ps1");

const FORBIDDEN_IDS: &[&str] = &["RemoveEdge", "EdgeDebloat"];
const FORBIDDEN_TEXT: &[&str] = &[
    "DriverSearching",
    "ExcludeWUDriversInQualityUpdate",
    "hosts",
    "WindowsUpdate",
    "ResetBase",
    "MicrosoftEdge",
    "msedge",
    "WebView",
];
const PROTECTED_SERVICES: &[&str] = &[
    "wuauserv",
    "WinDefend",
    "WdNisSvc",
    "SecurityHealthService",
    "edgeupdate",
];
const DEFENDER_TEXT: &[&str] = &["MpPreference", "Defender"];
const UNSUPPORTED_KEYS: &[&str] = &["appx", "scheduledtask"];
const SCRIPT_KEYS: &[&str] = &["InvokeScript", "UndoScript"];
const CAUTION: &str = "CAUTION";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Undo {
    Yes,
    Partial,
    No,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tweak {
    pub id: String,
    pub name: String,
    pub desc: String,
    pub level: TweakLevel,
    pub undo: Undo,
    #[serde(default)]
    pub defender: bool,
    pub warning: Option<String>,
    #[serde(default)]
    pub skip_services: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TweakLevels {
    pub winutil: String,
    pub tweak: Vec<Tweak>,
}

pub type Definitions = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TweakError {
    Unknown(String),
    Forbidden { id: String, what: String },
    DisablesService { id: String, service: String },
    Defender(String),
    Unsupported { id: String, key: String },
    MissingFunction { id: String, function: String },
    SkipUnknown { id: String, service: String },
    Caution(String),
}

impl fmt::Display for TweakError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TweakError::Unknown(id) => write!(f, "{id} is not in WinUtil's tweaks.json"),
            TweakError::Forbidden { id, what } => write!(f, "{id} touches {what}"),
            TweakError::DisablesService { id, service } => {
                write!(f, "{id} can disable the protected service {service}")
            }
            TweakError::Defender(id) => {
                write!(f, "{id} touches Microsoft Defender without defender = true")
            }
            TweakError::Unsupported { id, key } => {
                write!(
                    f,
                    "{id} uses \"{key}\", which needs a WinUtil function we do not copy"
                )
            }
            TweakError::MissingFunction { id, function } => {
                write!(
                    f,
                    "{id} calls {function}, which is not in third_party/winutil"
                )
            }
            TweakError::SkipUnknown { id, service } => {
                write!(f, "{id} skips {service}, but the tweak has no such service")
            }
            TweakError::Caution(id) => {
                write!(
                    f,
                    "{id} is a WinUtil caution tweak: only in extremo, with a warning"
                )
            }
        }
    }
}

impl std::error::Error for TweakError {}

fn strict(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut inside, mut escaped) = (false, false);
    for c in text.trim_start_matches('\u{feff}').chars() {
        match c {
            _ if escaped => {
                escaped = false;
                out.push(c);
            }
            '\\' if inside => {
                escaped = true;
                out.push(c);
            }
            '"' => {
                inside = !inside;
                out.push(c);
            }
            '\n' if inside => out.push_str("\\n"),
            '\r' if inside => out.push_str("\\r"),
            '\t' if inside => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

pub fn definitions(text: &str) -> Result<Definitions, serde_json::Error> {
    serde_json::from_str(&strict(text))
}

fn contains(haystack: &str, needle: &str) -> bool {
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

fn scripts(def: &Value) -> Vec<&str> {
    SCRIPT_KEYS
        .iter()
        .filter_map(|k| def.get(*k).and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|w| !w.is_empty())
}

fn defined(functions: &[(&str, &str)]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for (_, text) in functions {
        let mut previous = "";
        for word in words(text) {
            if previous.eq_ignore_ascii_case("function") {
                names.insert(word.to_ascii_lowercase());
            }
            previous = word;
        }
    }
    names
}

fn services(def: &Value) -> impl Iterator<Item = &Value> {
    def.get("service")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn protected(name: &str) -> Option<&'static str> {
    PROTECTED_SERVICES.iter().copied().find(|p| {
        let name = name.to_ascii_lowercase();
        let p = p.to_ascii_lowercase();
        if p == "edgeupdate" {
            name.starts_with(&p)
        } else {
            name == p
        }
    })
}

impl TweakLevels {
    pub fn parse(text: &str) -> Result<TweakLevels, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn embedded() -> TweakLevels {
        match TweakLevels::parse(LEVELS) {
            Ok(levels) => levels,
            Err(err) => panic!("embedded tweak-levels.toml: {err}"),
        }
    }

    pub fn level(&self, level: TweakLevel) -> Vec<&Tweak> {
        self.tweak.iter().filter(|t| t.level <= level).collect()
    }

    pub fn check(&self, defs: &Definitions, functions: &[(&str, &str)]) -> Vec<TweakError> {
        let known = defined(functions);
        let mut errors = Vec::new();
        for t in &self.tweak {
            let id = || t.id.clone();
            let Some(def) = defs.get(&t.id) else {
                errors.push(TweakError::Unknown(id()));
                continue;
            };
            for what in FORBIDDEN_IDS.iter().filter(|w| contains(&t.id, w)) {
                errors.push(TweakError::Forbidden {
                    id: id(),
                    what: (*what).to_owned(),
                });
            }
            let text = def.to_string();
            for what in FORBIDDEN_TEXT.iter().filter(|w| contains(&text, w)) {
                errors.push(TweakError::Forbidden {
                    id: id(),
                    what: (*what).to_owned(),
                });
            }
            let mut disabled = BTreeSet::new();
            for s in services(def) {
                let name = s.get("Name").and_then(Value::as_str).unwrap_or_default();
                let start = s.get("StartupType").and_then(Value::as_str);
                if protected(name).is_some()
                    && start.is_some_and(|v| v.eq_ignore_ascii_case("Disabled"))
                {
                    disabled.insert(name.to_owned());
                }
            }
            for script in scripts(def) {
                for word in words(script).filter(|w| protected(w).is_some()) {
                    disabled.insert(word.to_owned());
                }
            }
            errors.extend(
                disabled
                    .into_iter()
                    .map(|service| TweakError::DisablesService { id: id(), service }),
            );
            if !t.defender && DEFENDER_TEXT.iter().any(|w| contains(&text, w)) {
                errors.push(TweakError::Defender(id()));
            }
            for key in UNSUPPORTED_KEYS.iter().filter(|k| def.get(**k).is_some()) {
                errors.push(TweakError::Unsupported {
                    id: id(),
                    key: (*key).to_owned(),
                });
            }
            let called: BTreeSet<&str> = scripts(def)
                .into_iter()
                .flat_map(words)
                .filter(|w| contains(w, "-WinUtil") || contains(w, "-WPF"))
                .filter(|w| !known.contains(&w.to_ascii_lowercase()))
                .collect();
            errors.extend(called.into_iter().map(|f| TweakError::MissingFunction {
                id: id(),
                function: f.to_owned(),
            }));
            for skip in &t.skip_services {
                let found = services(def).any(|s| {
                    s.get("Name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| n.eq_ignore_ascii_case(skip))
                });
                if !found {
                    errors.push(TweakError::SkipUnknown {
                        id: id(),
                        service: skip.clone(),
                    });
                }
            }
            let caution = def
                .get("category")
                .and_then(Value::as_str)
                .is_some_and(|c| c.contains(CAUTION));
            if caution && (t.level != TweakLevel::Extremo || t.warning.is_none()) {
                errors.push(TweakError::Caution(id()));
            }
        }
        errors
    }

    pub fn job(&self, defs: &Definitions, level: TweakLevel) -> Result<Value, TweakError> {
        let chosen = self.level(level);
        let mut tweaks = Map::new();
        for t in &chosen {
            let mut def = defs
                .get(&t.id)
                .cloned()
                .ok_or_else(|| TweakError::Unknown(t.id.clone()))?;
            if let Some(list) = def.get_mut("service").and_then(Value::as_array_mut) {
                list.retain(|s| {
                    let name = s.get("Name").and_then(Value::as_str).unwrap_or_default();
                    !t.skip_services.iter().any(|k| k.eq_ignore_ascii_case(name))
                });
            }
            tweaks.insert(t.id.clone(), def);
        }
        let ids: Vec<&str> = chosen.iter().map(|t| t.id.as_str()).collect();
        Ok(json!({ "winutil": self.winutil, "ids": ids, "tweaks": tweaks }))
    }
}
