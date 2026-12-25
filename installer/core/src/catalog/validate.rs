use std::collections::{BTreeMap, BTreeSet};

use toml::Value;

use super::{App, Catalog, Format, RoleMode, Screen, Source, Status};

const VENDOR_HOSTS: &[&str] = &["us.download.nvidia.com", "drivers.amd.com"];
const FORBIDDEN_COMPONENTS: &[&str] = &["debloat", "purge"];
const PLACEHOLDER: &str = "COMPROBAR";
const MAX_DESC: usize = 90;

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
    EmptyPublisher {
        id: String,
    },
    ZipWithoutExe {
        id: String,
    },
    ForbiddenComponent {
        id: String,
        component: String,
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
}

struct Index<'a> {
    roles: BTreeSet<&'a str>,
    apps: BTreeSet<&'a str>,
    groups: BTreeMap<&'a str, Screen>,
    tabs: BTreeMap<&'a str, Screen>,
}

pub(super) fn validate(cat: &Catalog) -> Vec<CatalogError> {
    let mut errs = Vec::new();
    duplicates("role", cat.roles.iter().map(|r| r.id.as_str()), &mut errs);
    duplicates("tab", cat.tabs.iter().map(|t| t.id.as_str()), &mut errs);
    duplicates("group", cat.groups.iter().map(|g| g.id.as_str()), &mut errs);
    duplicates("app", cat.apps.iter().map(|a| a.id.as_str()), &mut errs);

    let index = Index {
        roles: cat.roles.iter().map(|r| r.id.as_str()).collect(),
        apps: cat.apps.iter().map(|a| a.id.as_str()).collect(),
        groups: cat
            .groups
            .iter()
            .map(|g| (g.id.as_str(), g.screen))
            .collect(),
        tabs: cat.tabs.iter().map(|t| (t.id.as_str(), t.screen)).collect(),
    };

    for role in &cat.roles {
        if let Some(builtin) = &role.builtin {
            reference(&role.id, "builtin", builtin, &index.apps, &mut errs);
        }
        if role.mode == RoleMode::UpTo && role.max.is_none() {
            errs.push(CatalogError::MissingMax {
                role: role.id.clone(),
            });
        }
    }

    for group in &cat.groups {
        if let Some(tab) = &group.tab {
            placed(&group.id, "tab", tab, group.screen, &index.tabs, &mut errs);
        }
    }

    for app in &cat.apps {
        check_app(app, &index, &mut errs);
    }

    check_download(
        "winrust.launcher",
        &cat.winrust.launcher.url,
        &cat.winrust.launcher.sha256,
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
        duplicates(list, themes.iter().map(|t| t.id.as_str()), &mut errs);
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
        reference(id, "roles", role, &index.roles, errs);
    }
    for role in app.labels.keys() {
        if !app.roles.contains(role) {
            errs.push(unknown(id, "labels", role));
        }
    }
    for target in &app.requires {
        reference(id, "requires", target, &index.apps, errs);
    }
    for target in &app.conflicts {
        reference(id, "conflicts", target, &index.apps, errs);
    }
    if let Some(target) = &app.otherwise {
        reference(id, "else", target, &index.apps, errs);
    }
    for target in app.post_when.iter().flat_map(|p| &p.any) {
        reference(id, "post_when", target, &index.apps, errs);
    }
    if let Some(group) = &app.group {
        placed(id, "group", group, app.screen, &index.groups, errs);
    }

    if !(1..=2).contains(&app.mono.chars().count()) {
        errs.push(CatalogError::BadMono { id: id.to_owned() });
    }
    let descs =
        std::iter::once(&app.desc).chain(app.labels.values().filter_map(|l| l.desc.as_ref()));
    if descs.into_iter().any(|d| d.chars().count() > MAX_DESC) {
        errs.push(CatalogError::DescTooLong { id: id.to_owned() });
    }

    match (&app.source, app.status) {
        (_, Status::EnEspera) if app.why_off.is_none() => {
            errs.push(CatalogError::MissingWhyOff { id: id.to_owned() });
        }
        (None, Status::Ok) => errs.push(CatalogError::MissingSource { id: id.to_owned() }),
        _ => {}
    }
    if let Some(source) = &app.source {
        check_source(id, source, errs);
    }
}

fn check_source(id: &str, source: &Source, errs: &mut Vec<CatalogError>) {
    match source {
        Source::Github {
            url,
            sha256,
            format,
            exe,
            ..
        } => {
            check_download(id, url, sha256, errs);
            if *format == Format::Zip && exe.is_none() {
                errs.push(CatalogError::ZipWithoutExe { id: id.to_owned() });
            }
        }
        Source::Script { url, sha256 } => {
            if !is_hex(sha256, 64) {
                errs.push(CatalogError::BadSha256 { id: id.to_owned() });
            }
            if !is_script_url(url) {
                errs.push(CatalogError::BadScriptUrl { id: id.to_owned() });
            }
        }
        Source::Vendor { url, publisher, .. } => {
            if !is_vendor_url(url) {
                errs.push(CatalogError::BadVendorUrl { id: id.to_owned() });
            }
            if publisher.trim().is_empty() {
                errs.push(CatalogError::EmptyPublisher { id: id.to_owned() });
            }
        }
        Source::Winrust { component } => {
            if FORBIDDEN_COMPONENTS.contains(&component.as_str()) {
                errs.push(CatalogError::ForbiddenComponent {
                    id: id.to_owned(),
                    component: component.clone(),
                });
            }
        }
        Source::Winget { .. }
        | Source::Msstore { .. }
        | Source::Scoop { .. }
        | Source::Builtin
        | Source::Feature => {}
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

fn duplicates<'a>(
    kind: &'static str,
    ids: impl Iterator<Item = &'a str>,
    errs: &mut Vec<CatalogError>,
) {
    let mut seen = BTreeSet::new();
    for id in ids {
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
    known: &BTreeSet<&str>,
    errs: &mut Vec<CatalogError>,
) {
    if !known.contains(target) {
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
        Value::String(s) if s == PLACEHOLDER => errs.push(CatalogError::Placeholder {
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

fn is_clean_path(s: &str) -> bool {
    !s.is_empty()
        && !s.chars().any(|c| c.is_whitespace() || c == '?' || c == '#')
        && s.split('/').all(|seg| !seg.is_empty() && seg != "..")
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

fn is_vendor_url(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(host, path)| VENDOR_HOSTS.contains(&host) && is_clean_path(path))
}
