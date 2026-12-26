use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use toml::Value;

use super::{
    Action, App, Catalog, FileMode, Format, RegType, RoleMode, Scope, Screen, Source, Status,
};

pub(crate) const VENDOR_HOSTS: &[&str] = &["us.download.nvidia.com", "drivers.amd.com"];
pub(crate) const ICON_HOSTS: &[&str] = &[
    "antigravity.google",
    "avatars.githubusercontent.com",
    "brave.com",
    "claude.ai",
    "git-scm.com",
    "raw.githubusercontent.com",
    "www.google.com",
];
const PLACEHOLDER: &str = "COMPROBAR";
const MAX_DESC: usize = 90;
const CONFIG_ROOTS: &[&str] = &["%APPDATA%\\", "%LOCALAPPDATA%\\", "%USERPROFILE%\\"];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum CatalogError {
    DuplicateId {
        kind: &'static str,
        id: String,
    },
    UnknownRef {
        from: String,
        field: &'static str,
        target: String,
    },
    WrongScreen {
        from: String,
        target: String,
    },
    MissingSource {
        id: String,
    },
    MissingWhyOff {
        id: String,
    },
    MissingHardware {
        id: String,
    },
    BadSha256 {
        id: String,
    },
    BadGithubUrl {
        id: String,
    },
    BadScriptUrl {
        id: String,
    },
    BadVendorUrl {
        id: String,
    },
    BadIconUrl {
        id: String,
    },
    EmptyPublisher {
        id: String,
    },
    VendorUnpinned {
        id: String,
    },
    BadMinVersion {
        id: String,
    },
    ZipWithoutExe {
        id: String,
    },
    BadScope {
        id: String,
    },
    BadId {
        kind: &'static str,
        id: String,
    },
    BadExe {
        id: String,
    },
    BadPackageId {
        id: String,
    },
    BadAction {
        id: String,
        field: &'static str,
    },
    SelfReference {
        id: String,
        field: &'static str,
    },
    RequiresCycle {
        id: String,
    },
    RequiresConflict {
        id: String,
        target: String,
    },
    WaitingRef {
        id: String,
        field: &'static str,
        target: String,
    },
    BuiltinWithoutRole {
        role: String,
        builtin: String,
    },
    BadMax {
        role: String,
    },
    BadMono {
        id: String,
    },
    DescTooLong {
        id: String,
    },
    MissingMax {
        role: String,
    },
    EmptyThemeList {
        list: &'static str,
    },
    Placeholder {
        path: String,
    },
    UnknownIcon {
        id: String,
        icon: String,
    },
    BadOwnsWhenRequired {
        id: String,
    },
    SplitSection {
        section: String,
    },
    EmptySection {
        group: String,
    },
    SectionOffScreen {
        group: String,
    },
    UnsectionedAfterSection {
        group: String,
    },
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CatalogError::DuplicateId { kind, id } => write!(f, "duplicate {kind} id {id:?}"),
            CatalogError::SplitSection { section } => {
                write!(f, "section {section:?} is split by another group")
            }
            CatalogError::EmptySection { group } => write!(f, "{group}: empty section"),
            CatalogError::SectionOffScreen { group } => {
                write!(f, "{group}: sections exist only on opcionales")
            }
            CatalogError::UnsectionedAfterSection { group } => {
                write!(f, "{group}: has no section but follows a sectioned group")
            }
            CatalogError::UnknownRef {
                from,
                field,
                target,
            } => write!(f, "{from}: {field} points to unknown {target:?}"),
            CatalogError::WrongScreen { from, target } => {
                write!(f, "{from}: {target:?} is on another screen")
            }
            CatalogError::MissingSource { id } => write!(f, "{id}: no source"),
            CatalogError::MissingWhyOff { id } => write!(f, "{id}: en-espera without why_off"),
            CatalogError::MissingHardware { id } => {
                write!(f, "{id}: a drivers-screen app needs requires_hw")
            }
            CatalogError::BadSha256 { id } => write!(f, "{id}: sha256 is not 64 lowercase hex"),
            CatalogError::BadGithubUrl { id } => {
                write!(f, "{id}: url is not a GitHub release download")
            }
            CatalogError::BadScriptUrl { id } => {
                write!(f, "{id}: url is not a raw GitHub file at a pinned commit")
            }
            CatalogError::BadVendorUrl { id } => write!(f, "{id}: url is not an allowed vendor"),
            CatalogError::BadIconUrl { id } => {
                write!(f, "{id}: icon_download url is not an allowed logo source")
            }
            CatalogError::EmptyPublisher { id } => write!(f, "{id}: empty publisher"),
            CatalogError::VendorUnpinned { id } => {
                write!(f, "{id}: vendor download needs sha256 or min_version")
            }
            CatalogError::BadMinVersion { id } => {
                write!(f, "{id}: min_version is not 2 to 4 dotted numbers")
            }
            CatalogError::ZipWithoutExe { id } => write!(f, "{id}: zip without exe"),
            CatalogError::BadScope { id } => write!(f, "{id}: only exe installers run as the user"),
            CatalogError::BadId { kind, id } => write!(f, "bad {kind} id {id:?}"),
            CatalogError::BadExe { id } => write!(f, "{id}: exe is not a relative path"),
            CatalogError::BadPackageId { id } => write!(f, "{id}: bad package id"),
            CatalogError::BadAction { id, field } => write!(f, "{id}: bad action {field}"),
            CatalogError::SelfReference { id, field } => {
                write!(f, "{id}: {field} points to itself")
            }
            CatalogError::RequiresCycle { id } => write!(f, "{id}: requires forms a cycle"),
            CatalogError::RequiresConflict { id, target } => {
                write!(f, "{id}: {target:?} is both required and in conflict")
            }
            CatalogError::WaitingRef { id, field, target } => {
                write!(f, "{id}: {field} points to en-espera {target:?}")
            }
            CatalogError::BuiltinWithoutRole { role, builtin } => {
                write!(f, "{role}: builtin {builtin:?} does not list the role")
            }
            CatalogError::BadMax { role } => {
                write!(f, "{role}: max must be 1 or more, on up-to roles only")
            }
            CatalogError::BadMono { id } => write!(f, "{id}: mono must have 1 or 2 characters"),
            CatalogError::DescTooLong { id } => {
                write!(f, "{id}: desc is over {MAX_DESC} characters")
            }
            CatalogError::MissingMax { role } => write!(f, "{role}: up-to role without max"),
            CatalogError::EmptyThemeList { list } => write!(f, "no {list} themes"),
            CatalogError::Placeholder { path } => write!(f, "{path}: still {PLACEHOLDER}"),
            CatalogError::UnknownIcon { id, icon } => write!(f, "{id}: unknown icon {icon:?}"),
            CatalogError::BadOwnsWhenRequired { id } => write!(
                f,
                "{id}: owns_when_required without a role that owns keys or an app that requires it"
            ),
        }
    }
}

impl std::error::Error for CatalogError {}

struct Index<'a> {
    roles: BTreeMap<&'a str, Screen>,
    apps: BTreeMap<&'a str, Screen>,
    groups: BTreeMap<&'a str, Screen>,
    waiting: BTreeSet<&'a str>,
    owning: BTreeSet<&'a str>,
    required: BTreeSet<&'a str>,
}

fn sections(cat: &Catalog, errs: &mut Vec<CatalogError>) {
    let mut closed = BTreeSet::new();
    let mut open: Option<(Screen, &str)> = None;
    let mut sectioned = false;
    for group in &cat.groups {
        let here = group.section.as_deref().map(|s| (group.screen, s));
        if here.is_some() && group.screen != Screen::Opcionales {
            errs.push(CatalogError::SectionOffScreen {
                group: group.id.clone(),
            });
            continue;
        }
        if group.screen == Screen::Opcionales {
            if here.is_none() && sectioned {
                errs.push(CatalogError::UnsectionedAfterSection {
                    group: group.id.clone(),
                });
            }
            sectioned |= here.is_some();
        }
        if let Some((_, s)) = here
            && s.trim().is_empty()
        {
            errs.push(CatalogError::EmptySection {
                group: group.id.clone(),
            });
            continue;
        }
        if here != open {
            if let Some(done) = open {
                closed.insert(done);
            }
            if let Some(next) = here
                && closed.contains(&next)
            {
                errs.push(CatalogError::SplitSection {
                    section: next.1.to_owned(),
                });
            }
            open = here;
        }
    }
}

pub(super) fn validate(cat: &Catalog) -> Vec<CatalogError> {
    let mut errs = Vec::new();
    ids(
        "role",
        cat.roles.iter().map(|r| r.id.as_str()),
        is_id,
        &mut errs,
    );
    ids(
        "group",
        cat.groups.iter().map(|g| g.id.as_str()),
        is_id,
        &mut errs,
    );
    ids(
        "app",
        cat.apps.iter().map(|a| a.id.as_str()),
        is_id,
        &mut errs,
    );

    let index = Index {
        roles: cat
            .roles
            .iter()
            .map(|r| (r.id.as_str(), r.screen))
            .collect(),
        apps: cat.apps.iter().map(|a| (a.id.as_str(), a.screen)).collect(),
        groups: cat
            .groups
            .iter()
            .map(|g| (g.id.as_str(), g.screen))
            .collect(),
        waiting: cat
            .apps
            .iter()
            .filter(|a| a.status == Status::EnEspera)
            .map(|a| a.id.as_str())
            .collect(),
        owning: cat
            .roles
            .iter()
            .filter(|r| !r.owns.is_empty())
            .map(|r| r.id.as_str())
            .collect(),
        required: cat
            .apps
            .iter()
            .flat_map(|a| a.requires.iter().map(String::as_str))
            .collect(),
    };

    for role in &cat.roles {
        if let Some(builtin) = &role.builtin {
            placed(
                &role.id,
                "builtin",
                builtin,
                role.screen,
                &index.apps,
                &mut errs,
            );
            if cat
                .apps
                .iter()
                .any(|app| app.id == *builtin && !app.roles.contains(&role.id))
            {
                errs.push(CatalogError::BuiltinWithoutRole {
                    role: role.id.clone(),
                    builtin: builtin.clone(),
                });
            }
        }
        match (role.mode, role.max) {
            (RoleMode::UpTo, None) => errs.push(CatalogError::MissingMax {
                role: role.id.clone(),
            }),
            (RoleMode::UpTo, Some(1..)) | (_, None) => {}
            _ => errs.push(CatalogError::BadMax {
                role: role.id.clone(),
            }),
        }
    }

    sections(cat, &mut errs);

    for app in &cat.apps {
        check_app(app, &index, &mut errs);
    }
    requires_cycles(cat, &mut errs);
    requires_conflicts(cat, &mut errs);

    check_download(
        "winrust.launcher",
        &cat.winrust.launcher.url,
        &cat.winrust.launcher.sha256,
        &mut errs,
    );
    check_script(
        "bootstrap.scoop",
        &cat.bootstrap.scoop.url,
        &cat.bootstrap.scoop.sha256,
        &mut errs,
    );

    for (list, themes) in [
        ("omp", &cat.themes.omp),
        ("starship", &cat.themes.starship),
        ("fastfetch", &cat.themes.fastfetch),
    ] {
        if themes.is_empty() {
            errs.push(CatalogError::EmptyThemeList { list });
        }
        let valid = |id: &str| {
            let name = if list == "fastfetch" {
                id.strip_prefix("examples/")
            } else {
                Some(id)
            };
            name.is_some_and(is_theme_name)
        };
        ids(list, themes.iter().map(|t| t.id.as_str()), valid, &mut errs);
    }

    match Value::try_from(cat) {
        Ok(value) => placeholders(&value, "", &mut errs),
        Err(err) => panic!("catalogue types must serialize to TOML: {err}"),
    }
    errs
}

pub(super) fn unknown_icons(cat: &Catalog, known: &[&str]) -> Vec<CatalogError> {
    cat.apps
        .iter()
        .filter_map(|app| {
            let icon = app.icon.as_deref()?;
            (!known.contains(&icon)).then(|| CatalogError::UnknownIcon {
                id: app.id.clone(),
                icon: icon.to_owned(),
            })
        })
        .collect()
}

fn check_app(app: &App, index: &Index<'_>, errs: &mut Vec<CatalogError>) {
    let id = app.id.as_str();
    for role in &app.roles {
        placed(id, "roles", role, app.screen, &index.roles, errs);
    }
    for role in app.labels.keys() {
        if !app.roles.contains(role) {
            errs.push(unknown(id, "labels", role));
        }
    }
    let links = (app.requires.iter().map(|t| ("requires", t)))
        .chain(app.conflicts.iter().map(|t| ("conflicts", t)))
        .chain(app.otherwise.iter().map(|t| ("else", t)));
    for (field, target) in links {
        if *target == app.id {
            errs.push(CatalogError::SelfReference {
                id: id.to_owned(),
                field,
            });
        } else {
            reference(id, field, target, &index.apps, errs);
        }
        if field != "conflicts"
            && app.status == Status::Ok
            && index.waiting.contains(target.as_str())
        {
            errs.push(CatalogError::WaitingRef {
                id: id.to_owned(),
                field,
                target: target.clone(),
            });
        }
    }
    for target in app.post_when.iter().flat_map(|p| &p.any) {
        reference(id, "post_when", target, &index.apps, errs);
    }
    if let Some(group) = &app.group {
        placed(id, "group", group, app.screen, &index.groups, errs);
    }
    if app.owns_when_required
        && !(index.required.contains(id)
            && app.roles.iter().any(|r| index.owning.contains(r.as_str())))
    {
        errs.push(CatalogError::BadOwnsWhenRequired { id: id.to_owned() });
    }

    if !(1..=2).contains(&app.mono.chars().count()) {
        errs.push(CatalogError::BadMono { id: id.to_owned() });
    }
    let descs =
        std::iter::once(&app.desc).chain(app.labels.values().filter_map(|l| l.desc.as_ref()));
    if descs.into_iter().any(|d| d.chars().count() > MAX_DESC) {
        errs.push(CatalogError::DescTooLong { id: id.to_owned() });
    }

    if app.screen == Screen::Drivers && app.requires_hw.is_none() {
        errs.push(CatalogError::MissingHardware { id: id.to_owned() });
    }
    match (&app.source, app.status) {
        (_, Status::EnEspera) if app.why_off.as_deref().is_none_or(|w| w.trim().is_empty()) => {
            errs.push(CatalogError::MissingWhyOff { id: id.to_owned() });
        }
        (None, Status::Ok) => errs.push(CatalogError::MissingSource { id: id.to_owned() }),
        _ => {}
    }
    if app.exe.as_deref().is_some_and(|exe| !is_relative_path(exe)) {
        errs.push(CatalogError::BadExe { id: id.to_owned() });
    }
    if let Some(source) = &app.source {
        check_source(id, source, errs);
    }
    if let Some(icon) = &app.icon_download {
        if !is_hex(&icon.sha256, 64) {
            errs.push(CatalogError::BadSha256 { id: id.to_owned() });
        }
        if !is_icon_url(&icon.url) {
            errs.push(CatalogError::BadIconUrl { id: id.to_owned() });
        }
    }
    let actions = (app.claim.iter())
        .chain(&app.release)
        .chain(&app.post)
        .chain(app.post_when.iter().flat_map(|p| &p.actions));
    for action in actions {
        check_action(id, action, errs);
    }
}

fn check_action(id: &str, action: &Action, errs: &mut Vec<CatalogError>) {
    let bad = match action {
        Action::Registry {
            key,
            name,
            value_type,
            value,
            ..
        } => {
            if key.trim().is_empty() {
                Some("key")
            } else if name.trim().is_empty() {
                Some("name")
            } else if *value_type == RegType::Dword && value.parse::<u32>().is_err() {
                Some("value")
            } else {
                None
            }
        }
        Action::Env { name, .. } => (name.trim().is_empty()
            || name.trim() != name
            || name.contains('=')
            || name.eq_ignore_ascii_case("path"))
        .then_some("name"),
        Action::File {
            path,
            mode,
            json,
            text,
        } => {
            let inside = CONFIG_ROOTS.iter().any(|root| {
                path.strip_prefix(root)
                    .is_some_and(|rest| !rest.is_empty() && !rest.contains(".."))
            });
            let object =
                || serde_json::from_str::<serde_json::Value>(json).is_ok_and(|v| v.is_object());
            let marker = text.contains("# >>> winosrust:") || text.contains("# <<< winosrust:");
            if !inside {
                Some("path")
            } else if *mode == FileMode::JsonMerge {
                if !object() {
                    Some("json")
                } else {
                    (!text.is_empty()).then_some("text")
                }
            } else if text.trim().is_empty() || (*mode == FileMode::Block && marker) {
                Some("text")
            } else {
                (!json.is_empty()).then_some("json")
            }
        }
        Action::Manual { .. } => None,
    };
    if let Some(field) = bad {
        errs.push(CatalogError::BadAction {
            id: id.to_owned(),
            field,
        });
    }
}

fn requires_cycles(cat: &Catalog, errs: &mut Vec<CatalogError>) {
    let graph: BTreeMap<&str, &[String]> = cat
        .apps
        .iter()
        .map(|a| (a.id.as_str(), a.requires.as_slice()))
        .collect();
    let mut done = BTreeSet::new();
    for app in &cat.apps {
        visit(&app.id, &graph, &mut Vec::new(), &mut done, errs);
    }
}

fn requires_conflicts(cat: &Catalog, errs: &mut Vec<CatalogError>) {
    let apps: BTreeMap<&str, &App> = cat.apps.iter().map(|a| (a.id.as_str(), a)).collect();
    for app in &cat.apps {
        let mut closure = BTreeSet::new();
        let mut stack = vec![app.id.as_str()];
        while let Some(id) = stack.pop() {
            if closure.insert(id)
                && let Some(found) = apps.get(id)
            {
                stack.extend(found.requires.iter().map(String::as_str));
            }
        }
        let mut targets = BTreeSet::new();
        for member in &closure {
            let conflicts = apps.get(member).map_or(&[][..], |a| a.conflicts.as_slice());
            for other in conflicts {
                if other != member && closure.contains(other.as_str()) {
                    targets.insert(if *other == app.id { *member } else { other });
                }
            }
        }
        for target in targets {
            errs.push(CatalogError::RequiresConflict {
                id: app.id.clone(),
                target: target.to_owned(),
            });
        }
    }
}

fn visit<'a>(
    id: &'a str,
    graph: &BTreeMap<&'a str, &'a [String]>,
    path: &mut Vec<&'a str>,
    done: &mut BTreeSet<&'a str>,
    errs: &mut Vec<CatalogError>,
) {
    if done.contains(id) {
        return;
    }
    if path.contains(&id) {
        errs.push(CatalogError::RequiresCycle { id: id.to_owned() });
        return;
    }
    path.push(id);
    for next in graph.get(id).copied().unwrap_or_default() {
        if next != id {
            visit(next, graph, path, done, errs);
        }
    }
    path.pop();
    done.insert(id);
}

fn check_source(id: &str, source: &Source, errs: &mut Vec<CatalogError>) {
    match source {
        Source::Github {
            url,
            sha256,
            format,
            exe,
            scope,
            ..
        } => {
            check_download(id, url, sha256, errs);
            if *scope == Scope::User && *format != Format::Exe {
                errs.push(CatalogError::BadScope { id: id.to_owned() });
            }
            match exe {
                None if matches!(format, Format::Zip | Format::Font) => {
                    errs.push(CatalogError::ZipWithoutExe { id: id.to_owned() });
                }
                Some(exe) if !is_relative_path(exe) => {
                    errs.push(CatalogError::BadExe { id: id.to_owned() });
                }
                _ => {}
            }
        }
        Source::Script { url, sha256, .. } => check_script(id, url, sha256, errs),
        Source::Winget { id: package }
        | Source::Msstore { id: package }
        | Source::Scoop { name: package, .. } => {
            if !is_package_id(package) {
                errs.push(CatalogError::BadPackageId { id: id.to_owned() });
            }
        }
        Source::Vendor {
            url,
            publisher,
            sha256,
            min_version,
            ..
        } => {
            if !is_vendor_url(url) {
                errs.push(CatalogError::BadVendorUrl { id: id.to_owned() });
            }
            if publisher.trim().is_empty() {
                errs.push(CatalogError::EmptyPublisher { id: id.to_owned() });
            }
            if sha256.is_none() && min_version.is_none() {
                errs.push(CatalogError::VendorUnpinned { id: id.to_owned() });
            }
            if sha256.as_deref().is_some_and(|h| !is_hex(h, 64)) {
                errs.push(CatalogError::BadSha256 { id: id.to_owned() });
            }
            if min_version
                .as_deref()
                .is_some_and(|v| crate::fetch::version(v).is_none())
            {
                errs.push(CatalogError::BadMinVersion { id: id.to_owned() });
            }
        }
        Source::Winrust { .. } | Source::Builtin {} | Source::Feature {} => {}
    }
}

fn check_script(id: &str, url: &str, sha256: &str, errs: &mut Vec<CatalogError>) {
    if !is_hex(sha256, 64) {
        errs.push(CatalogError::BadSha256 { id: id.to_owned() });
    }
    if !is_script_url(url) {
        errs.push(CatalogError::BadScriptUrl { id: id.to_owned() });
    }
}

fn check_download(id: &str, url: &str, sha256: &str, errs: &mut Vec<CatalogError>) {
    if !is_hex(sha256, 64) {
        errs.push(CatalogError::BadSha256 { id: id.to_owned() });
    }
    if !is_github_release_url(url) {
        errs.push(CatalogError::BadGithubUrl { id: id.to_owned() });
    }
}

fn ids<'a>(
    kind: &'static str,
    ids: impl Iterator<Item = &'a str>,
    valid: impl Fn(&str) -> bool,
    errs: &mut Vec<CatalogError>,
) {
    let mut seen = BTreeSet::new();
    for id in ids {
        if !valid(id) {
            errs.push(CatalogError::BadId {
                kind,
                id: id.to_owned(),
            });
        }
        if !seen.insert(id) {
            errs.push(CatalogError::DuplicateId {
                kind,
                id: id.to_owned(),
            });
        }
    }
}

fn unknown(from: &str, field: &'static str, target: &str) -> CatalogError {
    CatalogError::UnknownRef {
        from: from.to_owned(),
        field,
        target: target.to_owned(),
    }
}

fn reference(
    from: &str,
    field: &'static str,
    target: &str,
    known: &BTreeMap<&str, Screen>,
    errs: &mut Vec<CatalogError>,
) {
    if !known.contains_key(target) {
        errs.push(unknown(from, field, target));
    }
}

fn placed(
    from: &str,
    field: &'static str,
    target: &str,
    screen: Screen,
    known: &BTreeMap<&str, Screen>,
    errs: &mut Vec<CatalogError>,
) {
    match known.get(target) {
        None => errs.push(unknown(from, field, target)),
        Some(found) if *found != screen => errs.push(CatalogError::WrongScreen {
            from: from.to_owned(),
            target: target.to_owned(),
        }),
        Some(_) => {}
    }
}

fn placeholders(value: &Value, path: &str, errs: &mut Vec<CatalogError>) {
    match value {
        Value::String(s) if s.contains(PLACEHOLDER) => errs.push(CatalogError::Placeholder {
            path: path.to_owned(),
        }),
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                let key = item
                    .get("id")
                    .and_then(Value::as_str)
                    .map_or_else(|| i.to_string(), str::to_owned);
                placeholders(item, &join(path, &key), errs);
            }
        }
        Value::Table(table) => {
            for (key, item) in table {
                placeholders(item, &join(path, key), errs);
            }
        }
        _ => {}
    }
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_id(s: &str) -> bool {
    !s.starts_with('-')
        && !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_theme_name(s: &str) -> bool {
    !s.starts_with('-')
        && !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn is_package_id(s: &str) -> bool {
    !s.starts_with('-')
        && !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_relative_path(s: &str) -> bool {
    !s.contains(':')
        && s.split(['/', '\\'])
            .all(|seg| !seg.trim_end_matches(['.', ' ']).is_empty())
}

fn is_clean_path(s: &str) -> bool {
    !s.is_empty()
        && !s.contains("..")
        && !["%2e", "%2f", "%5c"]
            .iter()
            .any(|bad| s.to_ascii_lowercase().contains(bad))
        && !s
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '?' | '#' | '\\'))
        && s.split('/').all(|seg| !seg.is_empty())
}

fn is_github_release_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://github.com/") else {
        return false;
    };
    let mut parts = rest.splitn(5, '/');
    match (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) {
        (Some(owner), Some(repo), Some("releases"), Some("download"), Some(tail)) => {
            is_slug(owner) && is_slug(repo) && tail.contains('/') && is_clean_path(tail)
        }
        _ => false,
    }
}

fn is_script_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://raw.githubusercontent.com/") else {
        return false;
    };
    let mut parts = rest.splitn(4, '/');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(owner), Some(repo), Some(commit), Some(path)) => {
            is_slug(owner) && is_slug(repo) && is_hex(commit, 40) && is_clean_path(path)
        }
        _ => false,
    }
}

fn is_icon_url(url: &str) -> bool {
    if url.starts_with("https://raw.githubusercontent.com/") {
        return is_script_url(url);
    }
    url.strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(host, path)| ICON_HOSTS.contains(&host) && is_clean_path(path))
}

fn is_vendor_url(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(host, path)| VENDOR_HOSTS.contains(&host) && is_clean_path(path))
}
