use std::collections::BTreeMap;
use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub(crate) mod validate;

pub use validate::CatalogError;

#[derive(Debug, Clone, Serialize)]
pub struct Catalog {
    pub roles: Vec<Role>,
    pub groups: Vec<Group>,
    pub apps: Vec<App>,
    pub winrust: WinRust,
    pub themes: Themes,
    pub bootstrap: Bootstrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Screen {
    Drivers,
    Personalizacion,
    Terminal,
    Opcionales,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RoleMode {
    Exclusive,
    One,
    UpTo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Role {
    pub id: String,
    pub name: String,
    pub screen: Screen,
    pub mode: RoleMode,
    pub hint: Option<String>,
    pub builtin: Option<String>,
    #[serde(default)]
    pub owns: Vec<String>,
    pub fallback: Option<Fallback>,
    pub max: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fallback {
    pub name: String,
    pub appx: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: String,
    pub screen: Screen,
    pub section: Option<String>,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct App {
    pub id: String,
    pub name: String,
    pub desc: String,
    pub icon: Option<String>,
    pub icon_download: Option<Download>,
    pub mono: String,
    pub screen: Screen,
    pub group: Option<String>,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, Label>,
    pub rust: bool,
    pub savings: Option<Savings>,
    #[serde(default)]
    pub flags: Vec<Flag>,
    pub risk: Option<String>,
    #[serde(default)]
    pub status: Status,
    pub why_off: Option<String>,
    pub source: Option<Source>,
    pub check: Option<Check>,
    pub exe: Option<String>,
    #[serde(default)]
    pub always: bool,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub owns_when_required: bool,
    #[serde(rename = "else")]
    pub otherwise: Option<String>,
    #[serde(default)]
    pub conflicts: Vec<String>,
    pub requires_hw: Option<Hardware>,
    #[serde(default)]
    pub assoc: BTreeMap<String, String>,
    #[serde(default)]
    pub claim: Vec<Action>,
    #[serde(default)]
    pub release: Vec<Action>,
    #[serde(default)]
    pub post: Vec<Action>,
    #[serde(default)]
    pub post_when: Vec<PostWhen>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub name: Option<String>,
    pub desc: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Savings {
    Ahorra,
    Poco,
    Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Flag {
    Recomendado,
    Joven,
    SinFirmar,
    DePago,
    Privacidad,
    Opcional,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    #[default]
    Ok,
    EnEspera,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hardware {
    Nvidia,
    Amd,
    Intel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Source {
    Winget {
        id: String,
    },
    Msstore {
        id: String,
    },
    Github {
        url: String,
        sha256: String,
        format: Format,
        exe: Option<String>,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Scope::is_machine")]
        scope: Scope,
    },
    Scoop {
        bucket: ScoopBucket,
        name: String,
    },
    Vendor {
        url: String,
        publisher: String,
        sha256: Option<String>,
        min_version: Option<String>,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
    Winrust {
        component: WinrustComponent,
    },
    Script {
        url: String,
        sha256: String,
        #[serde(default)]
        args: Vec<String>,
    },
    Builtin {},
    Feature {},
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WinrustComponent {
    Topbar,
    RustExplorer,
    RustExplorerApp,
    RustSearch,
    #[serde(rename = "rtaskmgr-win32")]
    RtaskmgrWin32,
    Wiztree,
    RustSettings,
    Wintools,
}

impl WinrustComponent {
    pub fn id(self) -> &'static str {
        match self {
            WinrustComponent::Topbar => "topbar",
            WinrustComponent::RustExplorer => "rust-explorer",
            WinrustComponent::RustExplorerApp => "rust-explorer-app",
            WinrustComponent::RustSearch => "rust-search",
            WinrustComponent::RtaskmgrWin32 => "rtaskmgr-win32",
            WinrustComponent::Wiztree => "wiztree",
            WinrustComponent::RustSettings => "rust-settings",
            WinrustComponent::Wintools => "wintools",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Msi,
    Zip,
    Exe,
    Bin,
    Font,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Machine,
    User,
}

impl Scope {
    pub fn is_machine(&self) -> bool {
        *self == Scope::Machine
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScoopBucket {
    Main,
    Extras,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub uninstall: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Action {
    Registry {
        hive: Hive,
        key: String,
        name: String,
        #[serde(rename = "type")]
        value_type: RegType,
        value: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        overwrite: Vec<String>,
    },
    Env {
        name: String,
        value: String,
    },
    File {
        path: String,
        mode: FileMode,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        json: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        text: String,
    },
    Manual {
        text: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Hive {
    Hklm,
    Hkcu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RegType {
    Sz,
    Dword,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileMode {
    JsonMerge,
    CreateIfMissing,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostWhen {
    pub any: Vec<String>,
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WinRust {
    pub launcher: Download,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    pub url: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bootstrap {
    pub scoop: Download,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Themes {
    pub omp: Vec<Theme>,
    pub starship: Vec<Theme>,
    pub fastfetch: Vec<Theme>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub id: String,
    pub preview: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct Sources<'a> {
    pub roles: &'a str,
    pub groups: &'a str,
    pub apps: &'a [(&'a str, &'a str)],
    pub winrust: &'a str,
    pub themes: &'a str,
    pub bootstrap: &'a str,
}

pub const EMBEDDED: Sources<'static> = Sources {
    roles: include_str!("../../../catalog/roles.toml"),
    groups: include_str!("../../../catalog/groups.toml"),
    apps: &[
        (
            "drivers.toml",
            include_str!("../../../catalog/drivers.toml"),
        ),
        (
            "personalizacion.toml",
            include_str!("../../../catalog/personalizacion.toml"),
        ),
        (
            "terminal.toml",
            include_str!("../../../catalog/terminal.toml"),
        ),
        (
            "opcionales.toml",
            include_str!("../../../catalog/opcionales.toml"),
        ),
    ],
    winrust: include_str!("../../../catalog/winrust.toml"),
    themes: include_str!("../../../catalog/themes.toml"),
    bootstrap: include_str!("../../../catalog/bootstrap.toml"),
};

#[derive(Debug)]
pub struct LoadError {
    pub file: String,
    pub source: toml::de::Error,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} does not load", self.file)
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RolesFile {
    role: Vec<Role>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupsFile {
    group: Vec<Group>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppsFile {
    app: Vec<App>,
}

fn parse<T: DeserializeOwned>(file: &str, text: &str) -> Result<T, LoadError> {
    toml::from_str(text).map_err(|source| LoadError {
        file: file.to_owned(),
        source,
    })
}

impl Catalog {
    pub fn embedded() -> Catalog {
        match Catalog::load_from_strs(&EMBEDDED) {
            Ok(catalog) => catalog,
            Err(err) => panic!("embedded catalogue: {err}: {}", err.source),
        }
    }

    pub fn load_from_strs(src: &Sources<'_>) -> Result<Catalog, LoadError> {
        let roles: RolesFile = parse("roles.toml", src.roles)?;
        let groups: GroupsFile = parse("groups.toml", src.groups)?;
        let mut apps = Vec::new();
        for (file, text) in src.apps {
            let parsed: AppsFile = parse(file, text)?;
            apps.extend(parsed.app);
        }
        Ok(Catalog {
            roles: roles.role,
            groups: groups.group,
            apps,
            winrust: parse("winrust.toml", src.winrust)?,
            themes: parse("themes.toml", src.themes)?,
            bootstrap: parse("bootstrap.toml", src.bootstrap)?,
        })
    }

    pub fn validate(&self) -> Vec<CatalogError> {
        validate::validate(self)
    }

    pub fn unknown_icons(&self, known: &[&str]) -> Vec<CatalogError> {
        validate::unknown_icons(self, known)
    }
}
