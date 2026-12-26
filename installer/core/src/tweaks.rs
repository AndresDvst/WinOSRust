use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::rules::TweakLevel;

pub const LEVELS: &str = include_str!("../../../catalog/tweak-levels.toml");
pub const WINUTIL_TWEAKS: &str = include_str!("../../../third_party/winutil/config/tweaks.json");
pub const WINUTIL_FUNCTIONS: &[(&str, &str)] = &[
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
    "mpssvc",
    "wscsvc",
    "Sense",
    "BITS",
    "UsoSvc",
];
const PROTECTED_PREFIXES: &[&str] = &["edgeupdate"];
const SERVICES_KEY: &str = r"HKLM:\SYSTEM\CurrentControlSet\Services\";
const DEFENDER_TEXT: &[&str] = &["MpPreference", "Defender"];
const UNSUPPORTED_KEYS: &[&str] = &["appx", "scheduledtask"];
const SCRIPT_KEYS: [&str; 2] = ["InvokeScript", "UndoScript"];
const CALL_MARKS: &[&str] = &["-WinUtil", "-WPF", "-WinOSRust"];
const ELEVATED_BANNED: &[&str] = &[
    "HKCU",
    "HKEY_CURRENT_USER",
    "$Env:Temp",
    "$Env:TMP",
    "AppData",
    "USERPROFILE",
    "$HOME",
    "OneDrive",
    "Set-Acl",
    "icacls",
    "powershell.exe",
    "pwsh",
    "taskkill",
    "explorer",
    "winget",
    "ProgramData",
    r"\Users\",
    "ClassicContextMenu",
];
const CAUTION: &str = "CAUTION";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Undo {
    Yes,
    Partial,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pass {
    Machine,
    User,
}

impl Pass {
    fn hive(self) -> &'static str {
        match self {
            Pass::Machine => "HKLM:",
            Pass::User => "HKCU:",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scripts {
    #[serde(default)]
    pub invoke: Vec<String>,
    #[serde(default)]
    pub undo: Vec<String>,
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
    pub scripts: Option<Pass>,
    pub machine: Option<Scripts>,
    pub user: Option<Scripts>,
}

impl Tweak {
    fn own_scripts(&self, pass: Pass) -> Option<&Scripts> {
        match pass {
            Pass::Machine => self.machine.as_ref(),
            Pass::User => self.user.as_ref(),
        }
    }

    fn overridden(&self) -> bool {
        self.machine.is_some() || self.user.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TweakLevels {
    pub winutil: String,
    pub tweak: Vec<Tweak>,
}

pub type Definitions = Map<String, Value>;
type Part<'t> = (&'t Tweak, Map<String, Value>);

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
    NoPass(String),
    UnknownHive { id: String, path: String },
    Elevated { id: String, what: String },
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
                write!(f, "{id} calls {function}, which WinOSRust does not ship")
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
            TweakError::NoPass(id) => {
                write!(
                    f,
                    "{id} has WinUtil scripts but no scripts = \"machine\" or \"user\""
                )
            }
            TweakError::UnknownHive { id, path } => {
                write!(f, "{id} writes {path}, which is neither HKLM nor HKCU")
            }
            TweakError::Elevated { id, what } => {
                write!(f, "{id} would touch {what} from the elevated worker")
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

fn defined<'a>(files: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for text in files {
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

fn list<'v>(def: &'v Value, key: &str) -> impl Iterator<Item = &'v Value> {
    def.get(key).and_then(Value::as_array).into_iter().flatten()
}

fn text_of<'v>(v: &'v Value, key: &str) -> &'v str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn protected(name: &str) -> bool {
    PROTECTED_SERVICES
        .iter()
        .any(|p| p.eq_ignore_ascii_case(name))
        || PROTECTED_PREFIXES
            .iter()
            .any(|p| name.to_ascii_lowercase().starts_with(p))
}

fn disabled_services(def: &Value) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for s in list(def, "service") {
        let name = text_of(s, "Name");
        if protected(name) && text_of(s, "StartupType").eq_ignore_ascii_case("Disabled") {
            found.insert(name.to_owned());
        }
    }
    for r in list(def, "registry") {
        let path = text_of(r, "Path");
        let service = path
            .get(..SERVICES_KEY.len())
            .filter(|head| head.eq_ignore_ascii_case(SERVICES_KEY))
            .and_then(|_| path.get(SERVICES_KEY.len()..))
            .map(|rest| rest.trim_end_matches('\\'))
            .filter(|rest| !rest.contains('\\'));
        if let Some(service) = service
            && protected(service)
            && text_of(r, "Name").eq_ignore_ascii_case("Start")
            && text_of(r, "Value") == "4"
        {
            found.insert(service.to_owned());
        }
    }
    for script in scripts(def) {
        found.extend(words(script).filter(|w| protected(w)).map(str::to_owned));
    }
    found
}

fn part(def: &Value, t: &Tweak, pass: Pass) -> Map<String, Value> {
    let mut out = Map::new();
    if pass == Pass::Machine {
        let services: Vec<Value> = list(def, "service")
            .filter(|s| {
                !t.skip_services
                    .iter()
                    .any(|k| k.eq_ignore_ascii_case(text_of(s, "Name")))
            })
            .cloned()
            .collect();
        if !services.is_empty() {
            out.insert("service".into(), services.into());
        }
    }
    let registry: Vec<Value> = list(def, "registry")
        .filter(|r| {
            text_of(r, "Path")
                .get(..5)
                .is_some_and(|h| h.eq_ignore_ascii_case(pass.hive()))
        })
        .cloned()
        .collect();
    if !registry.is_empty() {
        out.insert("registry".into(), registry.into());
    }
    if t.overridden() {
        if let Some(own) = t.own_scripts(pass) {
            for (key, lines) in SCRIPT_KEYS.iter().zip([&own.invoke, &own.undo]) {
                if !lines.is_empty() {
                    out.insert((*key).into(), lines.clone().into());
                }
            }
        }
    } else if t.scripts == Some(pass) {
        for key in SCRIPT_KEYS {
            if let Some(v) = def.get(key) {
                out.insert(key.into(), v.clone());
            }
        }
    }
    out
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
        let known = defined(
            functions
                .iter()
                .map(|(_, text)| *text)
                .chain([TWEAKS_SCRIPT]),
        );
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
            let parts = [Pass::Machine, Pass::User].map(|p| Value::Object(part(def, t, p)));
            let texts = [def.to_string(), parts[0].to_string(), parts[1].to_string()];
            let all = texts.concat();
            for what in FORBIDDEN_TEXT.iter().filter(|w| contains(&all, w)) {
                errors.push(TweakError::Forbidden {
                    id: id(),
                    what: (*what).to_owned(),
                });
            }
            let mut disabled = disabled_services(def);
            parts
                .iter()
                .for_each(|p| disabled.extend(disabled_services(p)));
            errors.extend(
                disabled
                    .into_iter()
                    .map(|service| TweakError::DisablesService { id: id(), service }),
            );
            if !t.defender && DEFENDER_TEXT.iter().any(|w| contains(&all, w)) {
                errors.push(TweakError::Defender(id()));
            }
            for key in UNSUPPORTED_KEYS.iter().filter(|k| def.get(**k).is_some()) {
                errors.push(TweakError::Unsupported {
                    id: id(),
                    key: (*key).to_owned(),
                });
            }
            let called: BTreeSet<&str> = parts
                .iter()
                .flat_map(scripts)
                .flat_map(words)
                .filter(|w| CALL_MARKS.iter().any(|m| contains(w, m)))
                .filter(|w| !known.contains(&w.to_ascii_lowercase()))
                .collect();
            errors.extend(called.into_iter().map(|f| TweakError::MissingFunction {
                id: id(),
                function: f.to_owned(),
            }));
            for skip in &t.skip_services {
                if !list(def, "service").any(|s| text_of(s, "Name").eq_ignore_ascii_case(skip)) {
                    errors.push(TweakError::SkipUnknown {
                        id: id(),
                        service: skip.clone(),
                    });
                }
            }
            let caution = text_of(def, "category").contains(CAUTION);
            if caution && (t.level != TweakLevel::Extremo || t.warning.is_none()) {
                errors.push(TweakError::Caution(id()));
            }
            if !t.overridden() && t.scripts.is_none() && !scripts(def).is_empty() {
                errors.push(TweakError::NoPass(id()));
            }
            for r in list(def, "registry") {
                let path = text_of(r, "Path");
                let hive = path.get(..5).unwrap_or_default();
                let known = [Pass::Machine, Pass::User]
                    .iter()
                    .any(|p| hive.eq_ignore_ascii_case(p.hive()));
                if !known {
                    errors.push(TweakError::UnknownHive {
                        id: id(),
                        path: path.to_owned(),
                    });
                }
            }
            let elevated = scripts(&parts[0]).concat();
            for what in ELEVATED_BANNED.iter().filter(|w| contains(&elevated, w)) {
                errors.push(TweakError::Elevated {
                    id: id(),
                    what: (*what).to_owned(),
                });
            }
        }
        for (name, text) in functions {
            let id = (*name).to_owned();
            for what in FORBIDDEN_TEXT.iter().filter(|w| contains(text, w)) {
                errors.push(TweakError::Forbidden {
                    id: id.clone(),
                    what: (*what).to_owned(),
                });
            }
            for service in words(text)
                .filter(|w| protected(w))
                .collect::<BTreeSet<_>>()
            {
                errors.push(TweakError::DisablesService {
                    id: id.clone(),
                    service: service.to_owned(),
                });
            }
            if DEFENDER_TEXT.iter().any(|w| contains(text, w)) {
                errors.push(TweakError::Defender(id));
            }
        }
        errors
    }

    fn parts<'t>(
        &'t self,
        defs: &Definitions,
        level: TweakLevel,
        pass: Pass,
    ) -> Result<Vec<Part<'t>>, TweakError> {
        let mut out = Vec::new();
        for t in self.level(level) {
            let def = defs
                .get(&t.id)
                .ok_or_else(|| TweakError::Unknown(t.id.clone()))?;
            let part = part(def, t, pass);
            if !part.is_empty() {
                out.push((t, part));
            }
        }
        Ok(out)
    }

    pub fn job(
        &self,
        defs: &Definitions,
        level: TweakLevel,
        pass: Pass,
    ) -> Result<Value, TweakError> {
        let parts = self.parts(defs, level, pass)?;
        let ids: Vec<&str> = parts.iter().map(|(t, _)| t.id.as_str()).collect();
        let tweaks: Map<String, Value> = parts
            .iter()
            .map(|(t, p)| (t.id.clone(), Value::Object(p.clone())))
            .collect();
        Ok(json!({ "winutil": self.winutil, "pass": pass, "ids": ids, "tweaks": tweaks }))
    }
}
