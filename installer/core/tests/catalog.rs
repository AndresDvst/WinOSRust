use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use winosrust_core::args::ICON_CAPS;
use winosrust_core::catalog::{Catalog, CatalogError, EMBEDDED, Sources};
use winosrust_core::fetch::{Sha256, hex};

const ROLES: &str = r#"
[[role]]
id = "interface"
name = "Interfaz"
screen = "personalizacion"
mode = "exclusive"
builtin = "windows-shell"

[[role]]
id = "terminal"
name = "Terminal"
screen = "terminal"
mode = "up-to"
max = 2
owns = ["ctrl-alt-t"]
fallback = { name = "Windows Terminal" }
"#;

const GROUPS: &str = r#"
[[group]]
id = "winrust"
screen = "personalizacion"
title = "Piezas de WinRust"

[[group]]
id = "cli"
screen = "terminal"
title = "Herramientas de consola"

[[group]]
id = "editors"
screen = "opcionales"
title = "Editores"

[[group]]
id = "vendor"
screen = "drivers"
title = "App del fabricante"
"#;

const APPS: &str = r#"
[[app]]
id = "windows-shell"
name = "Barra e Inicio de Windows"
desc = "Lo que ya tienes."
mono = "Wi"
screen = "personalizacion"
roles = ["interface"]
rust = false
source = { kind = "builtin" }

[[app]]
id = "topbar"
name = "topbar"
desc = "Barra e Inicio de WinRust."
icon = "winrust.png"
mono = "WR"
screen = "personalizacion"
group = "winrust"
rust = true
flags = ["sin-firmar", "joven"]
source = { kind = "winrust", component = "topbar" }

[[app]]
id = "rust-explorer"
name = "rust-explorer"
desc = "Explorador y escritorio."
icon = "winrust.png"
mono = "WR"
screen = "personalizacion"
group = "winrust"
rust = true
source = { kind = "winrust", component = "rust-explorer" }
requires = ["topbar"]
else = "rust-explorer-app"

[[app]]
id = "rust-explorer-app"
name = "rust-explorer-app"
desc = "Solo el explorador."
icon = "winrust.png"
mono = "WR"
screen = "personalizacion"
group = "winrust"
rust = true
source = { kind = "winrust", component = "rust-explorer-app" }
conflicts = ["rust-explorer"]

[[app]]
id = "alacritty"
name = "Alacritty"
desc = "Muy ligera."
icon = "alacritty.png"
mono = "Al"
screen = "terminal"
roles = ["terminal"]
labels = { terminal = { desc = "La terminal." } }
rust = true
savings = "ahorra"
source = { kind = "winget", id = "Alacritty.Alacritty" }

[[app]]
id = "hypertask"
name = "HyperTask"
desc = "Ligero, en un zip."
icon = "hypertask.png"
mono = "Ht"
screen = "personalizacion"
rust = true
source = { kind = "github", url = "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/hypertask-0.3.1-x64.zip", sha256 = "2142bf9b6c1c6e4132f14cdd695248a179b3ea2cff2774b63d69c8c2f6ff8915", format = "zip", exe = "hypertask.exe" }

[[app]]
id = "hermes"
name = "Hermes Agent"
desc = "Necesita Python."
icon = "hermes.png"
mono = "He"
screen = "opcionales"
group = "editors"
rust = false
source = { kind = "script", url = "https://raw.githubusercontent.com/NousResearch/hermes-agent/6dd407455c6254056397359e481c9101dfa60ca8/scripts/install.ps1", sha256 = "7fb084a41f4cae4cbe215204815178b5ebac12482643c7105d1bc43c1439bcec" }

[[app]]
id = "nvidia-app"
name = "NVIDIA app"
desc = "Descarga oficial."
icon = "nvidia.png"
mono = "Nv"
screen = "drivers"
group = "vendor"
rust = false
requires_hw = "nvidia"
source = { kind = "vendor", url = "https://us.download.nvidia.com/nvapp/client/11.0.9.603/x64/NVIDIA_app.exe", publisher = "NVIDIA Corporation", min_version = "11.0.9.603", args = ["-s"], headers = { Referer = "https://www.nvidia.com/" } }

[[app]]
id = "ouch"
name = "ouch"
desc = "comprimir"
icon = "ouch.png"
mono = "Ou"
screen = "terminal"
group = "cli"
rust = true
source = { kind = "scoop", bucket = "main", name = "ouch" }

[[app]]
id = "rustyrar"
name = "RustyRAR"
desc = "Comprimir y descomprimir."
mono = "RR"
screen = "personalizacion"
rust = true
status = "en-espera"
why_off = "En espera."

[[app]]
id = "frame-rust"
name = "frame-rust"
desc = "Un fondo animado siempre gasta algo."
mono = "Fr"
screen = "personalizacion"
rust = true
source = { kind = "github", url = "https://github.com/aliumutidiz/frame-rust/releases/download/v3.3.0/frame-rust-v3.3.0-win64-setup.msi", sha256 = "fb4f3917b0bbe7dfacffac30707d39171f40003385b855c45ed5abcf34e29b5d", format = "msi" }
post = [{ kind = "env", name = "FRAME", value = "1" }, { kind = "file", path = '%APPDATA%\frame\settings.json', mode = "json-merge", json = '{}' }]
post_when = [{ any = ["rust-explorer"], actions = [{ kind = "registry", hive = "HKCU", key = 'Software\rs-shell', name = "NativeDesktop", type = "dword", value = "1" }, { kind = "manual", text = "Cierra sesión." }] }]
"#;

const WINRUST: &str = r#"
launcher = { url = "https://github.com/HuhDept/WinRust/releases/download/v0.8.9/WinRust.exe", sha256 = "483504e50015d844014096cc09907e15eb9687acd47664d4c0257cebf44cdc19" }
"#;

const THEMES: &str = r##"
[[omp]]
id = "pure"
preview = ["#bf616a", "#81a1c1", "#6c6c6c"]

[[starship]]
id = "tokyo-night"
preview = ["#769ff0", "#394260", "#212736"]

[[fastfetch]]
id = "examples/13"
preview = ["#c50f1f", "#13a10e", "#c19c00"]
"##;

const BOOTSTRAP: &str = r#"
scoop = { url = "https://raw.githubusercontent.com/ScoopInstaller/Install/e983215f03f87e63e341337fe106fb5fc9c35bd1/install.ps1", sha256 = "4d2e09ddc6deba5268dc8125f5234c16327cc3f39b104172e91fe3838ac9c639" }
"#;

const OK: Sources<'static> = Sources {
    roles: ROLES,
    groups: GROUPS,
    apps: &[("apps.toml", APPS)],
    winrust: WINRUST,
    themes: THEMES,
    bootstrap: BOOTSTRAP,
};

const ICON_FILES: &[&str] = &[
    "7-zip.png",
    "aeri.png",
    "alacritty.png",
    "amd.png",
    "anicraft.png",
    "antigravity.png",
    "argus.png",
    "artcraft.png",
    "bat.png",
    "beetroot.png",
    "bolttorrent.png",
    "bottom.png",
    "boxcraft.png",
    "brave.png",
    "broot.png",
    "cadcraft.png",
    "cap.png",
    "chrome.png",
    "claude.png",
    "codex.png",
    "craft-anything.png",
    "craft-launcher.png",
    "czkawka.png",
    "deckcraft.png",
    "designcraft.png",
    "dorion.png",
    "effectcraft.png",
    "eza.png",
    "fastfetch.png",
    "fd.png",
    "figcraft.png",
    "filmcraft.png",
    "firefox.png",
    "fontcraft.png",
    "frame-rust.png",
    "git.png",
    "gitbutler.png",
    "gitilla.png",
    "gitui.png",
    "glint.png",
    "gridcraft.png",
    "grok-build.png",
    "helix.png",
    "hermes.png",
    "hyperbox.png",
    "hyperdownload.png",
    "hypertask.png",
    "intel.png",
    "kopuz.png",
    "lapce.png",
    "lightcraft.png",
    "loopcraft.png",
    "magnitude.png",
    "mailcraft.png",
    "materialcraft.png",
    "miro.png",
    "norbanner.png",
    "nushell.png",
    "nvidia.png",
    "oculante.png",
    "ohmyposh.png",
    "openclaw.png",
    "opencode.png",
    "opera-gx.png",
    "opera.png",
    "orca.png",
    "ouch.png",
    "paperbat.png",
    "pdfcraft.png",
    "photocraft.png",
    "qbittorrent.png",
    "realtek.png",
    "rio.png",
    "rnote.png",
    "rowel.png",
    "rqbit.png",
    "rusty-teams.png",
    "rustyfiles.png",
    "rustyrar.png",
    "smooth.ico",
    "soia.png",
    "soundcraft.png",
    "starship.png",
    "termusic.png",
    "texturecraft.png",
    "tinycorder.png",
    "uutils.png",
    "vectorcraft.png",
    "vivaldi.png",
    "warp.png",
    "wezterm.png",
    "winrar.png",
    "winrust.png",
    "wordcraft.png",
    "yazi.png",
    "zed.png",
    "zellij.png",
    "zoxide.png",
];

fn errors(src: &Sources<'_>) -> Vec<CatalogError> {
    match Catalog::load_from_strs(src) {
        Ok(catalog) => catalog.validate(),
        Err(err) => panic!("fixture does not load: {err}"),
    }
}

fn swap(text: &str, from: &str, to: &str) -> String {
    assert_eq!(
        text.matches(from).count(),
        1,
        "fixture must contain {from:?} once"
    );
    text.replacen(from, to, 1)
}

fn apps_errors(from: &str, to: &str) -> Vec<CatalogError> {
    let apps = swap(APPS, from, to);
    errors(&Sources {
        apps: &[("apps.toml", &apps)],
        ..OK
    })
}

fn roles_errors(from: &str, to: &str) -> Vec<CatalogError> {
    let roles = swap(ROLES, from, to);
    errors(&Sources {
        roles: &roles,
        ..OK
    })
}

fn load_error(apps: &str) -> winosrust_core::catalog::LoadError {
    match Catalog::load_from_strs(&Sources {
        apps: &[("apps.toml", apps)],
        ..OK
    }) {
        Ok(_) => panic!("changed fixture should not load"),
        Err(err) => err,
    }
}

fn sorted(mut found: Vec<CatalogError>) -> Vec<CatalogError> {
    found.sort();
    found
}

fn assert_only(found: Vec<CatalogError>, expected: CatalogError) {
    assert_eq!(found, vec![expected]);
}

fn id(s: &str) -> String {
    s.to_owned()
}

fn unknown(from: &str, field: &'static str, target: &str) -> CatalogError {
    CatalogError::UnknownRef {
        from: id(from),
        field,
        target: id(target),
    }
}

#[test]
fn fixture_is_valid() {
    assert_eq!(errors(&OK), vec![]);
}

#[test]
fn duplicate_ids_are_reported() {
    assert_only(
        apps_errors(r#"id = "ouch""#, r#"id = "hermes""#),
        CatalogError::DuplicateId {
            kind: "app",
            id: id("hermes"),
        },
    );
    let roles = swap(ROLES, r#"id = "terminal""#, r#"id = "interface""#);
    let found = errors(&Sources {
        roles: &roles,
        ..OK
    });
    assert!(found.contains(&CatalogError::DuplicateId {
        kind: "role",
        id: id("interface"),
    }));

    let groups =
        format!("{GROUPS}\n[[group]]\nid = \"cli\"\nscreen = \"terminal\"\ntitle = \"Otra\"\n");
    assert_only(
        errors(&Sources {
            groups: &groups,
            ..OK
        }),
        CatalogError::DuplicateId {
            kind: "group",
            id: id("cli"),
        },
    );

    let themes = format!("{THEMES}\n[[omp]]\nid = \"pure\"\npreview = [\"#bf616a\"]\n");
    assert_only(
        errors(&Sources {
            themes: &themes,
            ..OK
        }),
        CatalogError::DuplicateId {
            kind: "omp",
            id: id("pure"),
        },
    );
}

#[test]
fn ids_are_slugs() {
    for bad in [
        "../ouch", "ou/ch", "ou\\ch", "ou ch", "-ouch", "Ouch", "ou..ch", "",
    ] {
        assert_only(
            apps_errors(r#"id = "ouch""#, &format!("id = {bad:?}")),
            CatalogError::BadId {
                kind: "app",
                id: bad.to_owned(),
            },
        );
    }
    let found = roles_errors(r#"id = "interface""#, r#"id = "inter/face""#);
    assert!(found.contains(&CatalogError::BadId {
        kind: "role",
        id: id("inter/face"),
    }));
    let groups = swap(GROUPS, r#"id = "vendor""#, r#"id = "Vendor""#);
    let found = errors(&Sources {
        groups: &groups,
        ..OK
    });
    assert!(found.contains(&CatalogError::BadId {
        kind: "group",
        id: id("Vendor"),
    }));
    for (from, to, kind) in [
        (r#"id = "pure""#, r#"id = "pu/re""#, "omp"),
        (r#"id = "tokyo-night""#, r#"id = "..""#, "starship"),
        (
            r#"id = "examples/13""#,
            r#"id = "examples/../13""#,
            "fastfetch",
        ),
        (r#"id = "examples/13""#, r#"id = "other/13""#, "fastfetch"),
    ] {
        let themes = swap(THEMES, from, to);
        let bad = to.trim_start_matches("id = ").trim_matches('"');
        assert_only(
            errors(&Sources {
                themes: &themes,
                ..OK
            }),
            CatalogError::BadId { kind, id: id(bad) },
        );
    }
}

#[test]
fn references_must_exist() {
    let cases = [
        (
            r#"roles = ["terminal"]"#,
            r#"roles = ["terminal", "nope"]"#,
            unknown("alacritty", "roles", "nope"),
        ),
        (
            r#"requires = ["topbar"]"#,
            r#"requires = ["nope"]"#,
            unknown("rust-explorer", "requires", "nope"),
        ),
        (
            r#"conflicts = ["rust-explorer"]"#,
            r#"conflicts = ["nope"]"#,
            unknown("rust-explorer-app", "conflicts", "nope"),
        ),
        (
            r#"else = "rust-explorer-app""#,
            r#"else = "nope""#,
            unknown("rust-explorer", "else", "nope"),
        ),
        (
            r#"group = "cli""#,
            r#"group = "nope""#,
            unknown("ouch", "group", "nope"),
        ),
        (
            r#"labels = { terminal = "#,
            r#"labels = { nope = "#,
            unknown("alacritty", "labels", "nope"),
        ),
        (
            r#"any = ["rust-explorer"]"#,
            r#"any = ["nope"]"#,
            unknown("frame-rust", "post_when", "nope"),
        ),
    ];
    for (from, to, expected) in cases {
        assert_only(apps_errors(from, to), expected);
    }

    let roles = swap(ROLES, r#"builtin = "windows-shell""#, r#"builtin = "nope""#);
    assert_only(
        errors(&Sources {
            roles: &roles,
            ..OK
        }),
        unknown("interface", "builtin", "nope"),
    );
}

#[test]
fn groups_match_their_screen() {
    assert_only(
        apps_errors(
            "screen = \"terminal\"\ngroup = \"cli\"",
            "screen = \"opcionales\"\ngroup = \"cli\"",
        ),
        CatalogError::WrongScreen {
            from: id("ouch"),
            target: id("cli"),
        },
    );
}

fn opcionales_group(id: &str, section: Option<&str>) -> String {
    let section = section.map_or(String::new(), |s| format!("section = {s:?}\n"));
    format!("\n[[group]]\nid = {id:?}\nscreen = \"opcionales\"\n{section}title = \"T\"\n")
}

#[test]
fn a_section_is_one_run_of_groups() {
    let run = format!(
        "{GROUPS}{}{}",
        opcionales_group("craft-a", Some("Suite Craft")),
        opcionales_group("craft-b", Some("Suite Craft")),
    );
    assert_eq!(errors(&Sources { groups: &run, ..OK }), vec![]);
    let split = format!(
        "{GROUPS}{}{}{}",
        opcionales_group("craft-a", Some("Suite Craft")),
        opcionales_group("chat", Some("Chat")),
        opcionales_group("craft-b", Some("Suite Craft")),
    );
    assert_only(
        errors(&Sources {
            groups: &split,
            ..OK
        }),
        CatalogError::SplitSection {
            section: "Suite Craft".to_owned(),
        },
    );
    let empty = format!("{GROUPS}{}", opcionales_group("craft-a", Some(" ")));
    assert_only(
        errors(&Sources {
            groups: &empty,
            ..OK
        }),
        CatalogError::EmptySection {
            group: id("craft-a"),
        },
    );
}

#[test]
fn a_vendor_app_names_the_hardware_it_needs() {
    assert_only(
        apps_errors("requires_hw = \"nvidia\"\n", ""),
        CatalogError::MissingHardware {
            id: id("nvidia-app"),
        },
    );
}

#[test]
fn sections_live_only_on_opcionales() {
    let off = swap(
        GROUPS,
        "screen = \"terminal\"\n",
        "screen = \"terminal\"\nsection = \"Consola\"\n",
    );
    assert_only(
        errors(&Sources { groups: &off, ..OK }),
        CatalogError::SectionOffScreen { group: id("cli") },
    );
}

#[test]
fn a_group_without_a_section_cannot_follow_a_sectioned_one() {
    let before = format!(
        "{GROUPS}{}{}",
        opcionales_group("chat", None),
        opcionales_group("craft-a", Some("Suite Craft")),
    );
    assert_eq!(
        errors(&Sources {
            groups: &before,
            ..OK
        }),
        vec![]
    );
    let after = format!(
        "{GROUPS}{}{}",
        opcionales_group("craft-a", Some("Suite Craft")),
        opcionales_group("chat", None),
    );
    assert_only(
        errors(&Sources {
            groups: &after,
            ..OK
        }),
        CatalogError::UnsectionedAfterSection { group: id("chat") },
    );
    let other_screen = format!(
        "{}{GROUPS}",
        opcionales_group("craft-a", Some("Suite Craft")),
    );
    assert_only(
        errors(&Sources {
            groups: &other_screen,
            ..OK
        }),
        CatalogError::UnsectionedAfterSection {
            group: id("editors"),
        },
    );
}

#[test]
fn tabs_are_gone_from_the_catalogue() {
    for groups in [
        format!("[[tab]]\nid = \"apps\"\nscreen = \"opcionales\"\ntitle = \"Apps\"\n{GROUPS}"),
        swap(
            GROUPS,
            "screen = \"opcionales\"\n",
            "screen = \"opcionales\"\ntab = \"apps\"\n",
        ),
    ] {
        assert!(
            Catalog::load_from_strs(&Sources {
                groups: &groups,
                ..OK
            })
            .is_err(),
            "{groups}"
        );
    }
}

#[test]
fn the_optional_screen_is_one_list_with_two_sections() {
    let catalog = Catalog::embedded();
    let groups: Vec<(&str, Option<&str>)> = catalog
        .groups
        .iter()
        .filter(|g| g.screen == winosrust_core::catalog::Screen::Opcionales)
        .map(|g| (g.id.as_str(), g.section.as_deref()))
        .collect();
    let craft = Some("Suite Craft");
    let agents = Some("Agentes de IA");
    assert_eq!(
        groups,
        [
            ("editors", None),
            ("chat", None),
            ("git-gui", None),
            ("torrents", None),
            ("more", None),
            ("craft", craft),
            ("craft-image", craft),
            ("craft-video", craft),
            ("craft-office", craft),
            ("craft-other", craft),
            ("agents-terminal", agents),
            ("agents-desktop", agents),
            ("agents-local", agents),
        ]
    );
}

#[test]
fn activated_apps_have_their_pinned_sources() {
    use winosrust_core::catalog::{Format, Scope, Source, Status};
    let catalog = Catalog::embedded();
    let app = |id: &str| {
        catalog
            .apps
            .iter()
            .find(|a| a.id == id)
            .unwrap_or_else(|| panic!("{id}"))
    };
    for (id, url, sha, format, args) in [
        (
            "rustyrar",
            "https://github.com/Sujalx77/Rustyrar/releases/download/v0.3.13/RustyRAR-v0.3.13-windows-x64-setup.exe",
            "b500fa8e9e88d86c724a5a617f95bced307a7cc2bc2bca522223e529c6b98408",
            Format::Exe,
            vec!["/S".to_owned()],
        ),
        (
            "mailcraft",
            "https://github.com/UCSLabs/mailcraft/releases/download/v0.19.0/mailcraft-0.19.0-windows-x64.msi",
            "b5ab2464c50dd017a749a3b4fc7a379d6d87c54adf6e558c68b61a3fd76a2af7",
            Format::Msi,
            vec![],
        ),
        (
            "notecraft",
            "https://github.com/AlienTechSoftware/notecraft/releases/download/v0.0.43/notecraft-0.0.43-windows-x64.msi",
            "2ae7e612c0f0f3b4c226ef21579af00ff1e07b4dcdf43aee86810a47ac174bcf",
            Format::Msi,
            vec![],
        ),
        (
            "solidcraft",
            "https://github.com/tangency-labs/solidcraft/releases/download/v0.73.0/solidcraft-0.73.0-windows-x64.msi",
            "77766a79b5ae06f7d41ffdef99927e588bd9d31e3e4bdfe519b790e4660d04ff",
            Format::Msi,
            vec![],
        ),
    ] {
        let found = app(id);
        assert_ne!(found.status, Status::EnEspera, "{id}");
        assert_eq!(found.why_off, None, "{id}");
        assert_eq!(
            found.source,
            Some(Source::Github {
                url: url.to_owned(),
                sha256: sha.to_owned(),
                format,
                exe: None,
                args,
                scope: if id == "rustyrar" {
                    Scope::User
                } else {
                    Scope::Machine
                },
            }),
            "{id}"
        );
    }
    assert_eq!(app("dorion").risk, None);
    assert!(app("rusty-teams").risk.is_some());
}

#[test]
fn sha256_is_64_lowercase_hex() {
    let github = "2142bf9b6c1c6e4132f14cdd695248a179b3ea2cff2774b63d69c8c2f6ff8915";
    let upper = github.to_uppercase();
    let not_hex = format!("{}g", &github[..63]);
    let long = format!("{github}0");
    for bad in [
        &github[..63],
        upper.as_str(),
        not_hex.as_str(),
        long.as_str(),
    ] {
        assert_only(
            apps_errors(github, bad),
            CatalogError::BadSha256 {
                id: id("hypertask"),
            },
        );
    }
    assert_only(
        apps_errors(
            "7fb084a41f4cae4cbe215204815178b5ebac12482643c7105d1bc43c1439bcec",
            "7fb084",
        ),
        CatalogError::BadSha256 { id: id("hermes") },
    );
    let winrust = swap(
        WINRUST,
        "483504e50015d844014096cc09907e15eb9687acd47664d4c0257cebf44cdc19",
        "",
    );
    assert_only(
        errors(&Sources {
            winrust: &winrust,
            ..OK
        }),
        CatalogError::BadSha256 {
            id: id("winrust.launcher"),
        },
    );
}

#[test]
fn github_urls_are_release_downloads() {
    let good =
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/hypertask-0.3.1-x64.zip";
    for bad in [
        "http://github.com/gelenmedya/hypertask/releases/download/v0.3.1/hypertask-0.3.1-x64.zip",
        "https://github.com/gelenmedya/hypertask/archive/v0.3.1.zip",
        "https://github.com/gelenmedya/releases/download/v0.3.1/hypertask-0.3.1-x64.zip",
        "https://github.com/gelenmedya/hypertask/releases/download/hypertask.zip",
        "https://github.com.evil.example/gelenmedya/hypertask/releases/download/v0.3.1/a.zip",
        "https://example.com/gelenmedya/hypertask/releases/download/v0.3.1/a.zip",
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/../a.zip",
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/a.zip?x=1",
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/a.zip#x",
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/a b.zip",
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1\\\\a.zip",
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/%2e%2e/a.zip",
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/%2E./a.zip",
        "https://github.com/../hypertask/releases/download/v0.3.1/a.zip",
        "https://github.com/gelen@medya/hypertask/releases/download/v0.3.1/a.zip",
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/..%2fa.zip",
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/x%2Fa.zip",
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/x%5ca.zip",
        "https://github.com/gelenmedya/hypertask/releases/download/v0.3.1/x%5Ca.zip",
    ] {
        assert_only(
            apps_errors(good, bad),
            CatalogError::BadGithubUrl {
                id: id("hypertask"),
            },
        );
    }
    assert_eq!(
        apps_errors(
            good,
            "https://github.com/gelenmedya/hypertask/releases/download/%40x/cli%400.3.1/a.zip"
        ),
        vec![]
    );
    let winrust = swap(
        WINRUST,
        "https://github.com/HuhDept/WinRust/releases/download/",
        "https://github.com/HuhDept/WinRust/raw/",
    );
    assert_only(
        errors(&Sources {
            winrust: &winrust,
            ..OK
        }),
        CatalogError::BadGithubUrl {
            id: id("winrust.launcher"),
        },
    );
}

#[test]
fn script_urls_pin_a_commit() {
    let good = "https://raw.githubusercontent.com/NousResearch/hermes-agent/6dd407455c6254056397359e481c9101dfa60ca8/scripts/install.ps1";
    for bad in [
        "https://raw.githubusercontent.com/NousResearch/hermes-agent/main/scripts/install.ps1",
        "https://raw.githubusercontent.com/NousResearch/hermes-agent/6dd407455c6254056397359e481c9101dfa60ca/scripts/install.ps1",
        "https://raw.githubusercontent.com/NousResearch/hermes-agent/6DD407455C6254056397359E481C9101DFA60CA8/scripts/install.ps1",
        "https://raw.githubusercontent.com/NousResearch/hermes-agent/6dd407455c6254056397359e481c9101dfa60ca8/",
        "https://example.com/NousResearch/hermes-agent/6dd407455c6254056397359e481c9101dfa60ca8/scripts/install.ps1",
        "https://raw.githubusercontent.com/NousResearch/hermes-agent/6dd407455c6254056397359e481c9101dfa60ca80/scripts/install.ps1",
        "https://raw.githubusercontent.com/NousResearch/hermes-agent/6dd407455c6254056397359e481c9101dfa60ca8/scripts/%2e%2e/install.ps1",
        "https://raw.githubusercontent.com/NousResearch/hermes-agent/6dd407455c6254056397359e481c9101dfa60ca8/scripts/%2E./install.ps1",
        "https://raw.githubusercontent.com/NousResearch/hermes-agent/6dd407455c6254056397359e481c9101dfa60ca8/scripts\\\\install.ps1",
        "https://raw.githubusercontent.com/NousResearch/hermes-agent/6dd407455c6254056397359e481c9101dfa60ca8/scripts%2Finstall.ps1",
        "https://raw.githubusercontent.com/NousResearch/hermes-agent/6dd407455c6254056397359e481c9101dfa60ca8/scripts%5cinstall.ps1",
    ] {
        assert_only(
            apps_errors(good, bad),
            CatalogError::BadScriptUrl { id: id("hermes") },
        );
    }
    assert_eq!(
        apps_errors(
            "/install.ps1\", sha256",
            "/install.ps1\", args = [\"-NonInteractive\"], sha256"
        ),
        vec![]
    );
}

#[test]
fn scoop_bootstrap_is_a_pinned_script() {
    let bootstrap = swap(
        BOOTSTRAP,
        "e983215f03f87e63e341337fe106fb5fc9c35bd1",
        "master",
    );
    assert_only(
        errors(&Sources {
            bootstrap: &bootstrap,
            ..OK
        }),
        CatalogError::BadScriptUrl {
            id: id("bootstrap.scoop"),
        },
    );
    let bootstrap = swap(
        BOOTSTRAP,
        "4d2e09ddc6deba5268dc8125f5234c16327cc3f39b104172e91fe3838ac9c639",
        "4d2e09",
    );
    assert_only(
        errors(&Sources {
            bootstrap: &bootstrap,
            ..OK
        }),
        CatalogError::BadSha256 {
            id: id("bootstrap.scoop"),
        },
    );
}

#[test]
fn vendor_downloads_are_https_from_allowed_hosts_with_publisher() {
    let good = "https://us.download.nvidia.com/nvapp/";
    for bad in [
        "http://us.download.nvidia.com/nvapp/",
        "https://download.example.com/nvapp/",
        "https://us.download.nvidia.com@evil.example/nvapp/",
        "https://us.download.nvidia.com.evil.example/nvapp/",
    ] {
        assert_only(
            apps_errors(good, bad),
            CatalogError::BadVendorUrl {
                id: id("nvidia-app"),
            },
        );
    }
    assert_only(
        apps_errors(r#"publisher = "NVIDIA Corporation""#, r#"publisher = "  ""#),
        CatalogError::EmptyPublisher {
            id: id("nvidia-app"),
        },
    );
}

#[test]
fn downloaded_icons_are_pinned_https_from_allowed_hosts() {
    let icon = r#"icon = "nvidia.png""#;
    let sha = "1abaf2cae987f9fbe9025a54ed434d63d42b07c41acbe2f336537ac365494ccd";
    let with = |url: &str, sha: &str| {
        apps_errors(
            icon,
            &format!("{icon}\nicon_download = {{ url = {url:?}, sha256 = {sha:?} }}"),
        )
    };
    for good in [
        "https://avatars.githubusercontent.com/u/191904",
        "https://www.google.com/chrome/static/images/chrome-logo-m100.svg",
        "https://raw.githubusercontent.com/HuhDept/WinRust/1a9070ebfd8a78c68b69f12c1495bfad9d2b959f/assets/logo.svg",
    ] {
        assert_eq!(with(good, sha), vec![], "{good}");
    }
    for bad in [
        "http://avatars.githubusercontent.com/u/191904",
        "https://example.com/logo.png",
        "https://avatars.githubusercontent.com.evil.example/u/191904",
        "https://avatars.githubusercontent.com@evil.example/u/191904",
        "https://avatars.githubusercontent.com/u/191904?s=64",
        "https://raw.githubusercontent.com/HuhDept/WinRust/main/assets/logo.svg",
    ] {
        assert_only(
            with(bad, sha),
            CatalogError::BadIconUrl {
                id: id("nvidia-app"),
            },
        );
    }
    assert_only(
        with("https://avatars.githubusercontent.com/u/191904", ""),
        CatalogError::BadSha256 {
            id: id("nvidia-app"),
        },
    );
    let err = load_error(&swap(
        APPS,
        icon,
        &format!(
            "{icon}\nicon_download = {{ url = \"https://avatars.githubusercontent.com/u/191904\" }}"
        ),
    ));
    assert!(err.source.to_string().contains("sha256"), "{}", err.source);
}

#[test]
fn vendor_downloads_are_pinned_by_hash_or_minimum_version() {
    assert_only(
        apps_errors(r#", min_version = "11.0.9.603""#, ""),
        CatalogError::VendorUnpinned {
            id: id("nvidia-app"),
        },
    );
    assert!(
        apps_errors(
            r#"min_version = "11.0.9.603""#,
            r#"sha256 = "2142bf9b6c1c6e4132f14cdd695248a179b3ea2cff2774b63d69c8c2f6ff8915""#
        )
        .is_empty()
    );
    assert_only(
        apps_errors(r#"min_version = "11.0.9.603""#, r#"sha256 = "ABC""#),
        CatalogError::BadSha256 {
            id: id("nvidia-app"),
        },
    );
    for bad in ["", "11", "11.x.9", "11..9", "1.2.3.4.5", "-1.0"] {
        assert_only(
            apps_errors(
                r#"min_version = "11.0.9.603""#,
                &format!(r#"min_version = "{bad}""#),
            ),
            CatalogError::BadMinVersion {
                id: id("nvidia-app"),
            },
        );
    }
}

#[test]
fn zip_downloads_name_their_exe() {
    assert_only(
        apps_errors(r#", exe = "hypertask.exe""#, ""),
        CatalogError::ZipWithoutExe {
            id: id("hypertask"),
        },
    );
}

#[test]
fn zip_exe_is_a_relative_path() {
    for good in [r#""bin/hypertask.exe""#, r#"'bin\hypertask.exe'"#] {
        assert_eq!(
            apps_errors(r#""hypertask.exe""#, good),
            vec![],
            "{good} is a valid exe"
        );
    }
    for bad in [
        r#""""#,
        r#"'C:\hypertask.exe'"#,
        r#"'\hypertask.exe'"#,
        r#""/hypertask.exe""#,
        r#""bin//hypertask.exe""#,
        r#"'..\hypertask.exe'"#,
        r#""bin/../hypertask.exe""#,
        r#"'bin\..\hypertask.exe'"#,
        r#"".""#,
        r#""bin/.""#,
        r#""...""#,
        r#"".. ""#,
        r#"'.. \hypertask.exe'"#,
        r#""bin/. /hypertask.exe""#,
    ] {
        assert_only(
            apps_errors(r#""hypertask.exe""#, bad),
            CatalogError::BadExe {
                id: id("hypertask"),
            },
        );
    }
}

#[test]
fn app_exe_is_a_relative_path() {
    let anchor = "savings = \"ahorra\"\n";
    assert_eq!(
        apps_errors(anchor, "savings = \"ahorra\"\nexe = 'bin\\alacritty.exe'\n"),
        vec![]
    );
    for bad in [
        r#"'C:\alacritty.exe'"#,
        r#""../alacritty.exe""#,
        r#""bin/.""#,
    ] {
        assert_only(
            apps_errors(anchor, &format!("savings = \"ahorra\"\nexe = {bad}\n")),
            CatalogError::BadExe {
                id: id("alacritty"),
            },
        );
    }
}

#[test]
fn package_ids_are_slug_like() {
    let winget = r#"kind = "winget", id = "Alacritty.Alacritty""#;
    for bad in [
        "",
        "-Alacritty",
        "Alacritty Alacritty",
        "Alacritty;x",
        "Alacritty/x",
    ] {
        for kind in ["winget", "msstore"] {
            assert_only(
                apps_errors(winget, &format!("kind = {kind:?}, id = {bad:?}")),
                CatalogError::BadPackageId {
                    id: id("alacritty"),
                },
            );
        }
    }
    assert_eq!(
        apps_errors(winget, r#"kind = "msstore", id = "9NQLRJ3HF1C9""#),
        vec![]
    );
    for bad in ["", "--global", "ou ch", "ou/ch"] {
        assert_only(
            apps_errors(
                r#"bucket = "main", name = "ouch""#,
                &format!("bucket = \"main\", name = {bad:?}"),
            ),
            CatalogError::BadPackageId { id: id("ouch") },
        );
    }
    assert_eq!(
        apps_errors(
            r#"bucket = "main", name = "ouch""#,
            r#"bucket = "main", name = "ouch_cli-2.0""#
        ),
        vec![]
    );
}

#[test]
fn actions_are_checked() {
    let registry =
        r#"key = 'Software\rs-shell', name = "NativeDesktop", type = "dword", value = "1""#;
    for (bad, field) in [
        (
            r#"key = '', name = "NativeDesktop", type = "dword", value = "1""#,
            "key",
        ),
        (
            r#"key = 'Software\rs-shell', name = " ", type = "dword", value = "1""#,
            "name",
        ),
        (
            r#"key = 'Software\rs-shell', name = "NativeDesktop", type = "dword", value = "on""#,
            "value",
        ),
        (
            r#"key = 'Software\rs-shell', name = "NativeDesktop", type = "dword", value = "-1""#,
            "value",
        ),
        (
            r#"key = 'Software\rs-shell', name = "NativeDesktop", type = "dword", value = "4294967296""#,
            "value",
        ),
    ] {
        assert_only(
            apps_errors(registry, bad),
            CatalogError::BadAction {
                id: id("frame-rust"),
                field,
            },
        );
    }
    assert_eq!(
        apps_errors(
            registry,
            r#"key = 'Software\rs-shell', name = "NativeDesktop", type = "sz", value = "on""#
        ),
        vec![]
    );

    let env = r#"name = "FRAME", value = "1""#;
    for bad in [
        "", "PATH", "Path", "path", "Path ", " Path", "\tPATH", "A=B", "=C:", "FRAME ",
    ] {
        assert_only(
            apps_errors(env, &format!("name = {bad:?}, value = \"1\"")),
            CatalogError::BadAction {
                id: id("frame-rust"),
                field: "name",
            },
        );
    }

    let file = r#"path = '%APPDATA%\frame\settings.json'"#;
    assert_eq!(
        apps_errors(file, r#"path = '%LOCALAPPDATA%\frame\settings.json'"#),
        vec![]
    );
    for bad in [
        r#"path = 'C:\Windows\settings.json'"#,
        r#"path = '%APPDATA%settings.json'"#,
        r#"path = '%TEMP%\settings.json'"#,
        r#"path = '%APPDATA%\..\settings.json'"#,
        r#"path = '%appdata%\frame\settings.json'"#,
    ] {
        assert_only(
            apps_errors(file, bad),
            CatalogError::BadAction {
                id: id("frame-rust"),
                field: "path",
            },
        );
    }

    assert_eq!(
        apps_errors(file, r#"path = '%USERPROFILE%\.frame.lua'"#),
        vec![]
    );
    let merge = r#"mode = "json-merge", json = '{}'"#;
    for (good, _) in [
        (r#"mode = "create-if-missing", text = "a = 1""#, ""),
        (r#"mode = "block", text = "frame --start""#, ""),
        (r#"mode = "json-merge", json = '{"a":{"b":false}}'"#, ""),
    ] {
        assert_eq!(apps_errors(merge, good), vec![], "{good}");
    }
    for (bad, field) in [
        (r#"mode = "json-merge", json = '[1]'"#, "json"),
        (r#"mode = "json-merge", json = '{"a":'"#, "json"),
        (r#"mode = "json-merge", json = '{}', text = "x""#, "text"),
        (r#"mode = "create-if-missing", text = """#, "text"),
        (r#"mode = "create-if-missing""#, "text"),
        (
            r#"mode = "create-if-missing", text = "x", json = '{}'"#,
            "json",
        ),
        (r#"mode = "block", text = "  ""#, "text"),
        (
            r##"mode = "block", text = "# >>> winosrust:x >>>""##,
            "text",
        ),
        (
            r##"mode = "block", text = "a\n# <<< winosrust:frame-rust <<<""##,
            "text",
        ),
    ] {
        assert_only(
            apps_errors(merge, bad),
            CatalogError::BadAction {
                id: id("frame-rust"),
                field,
            },
        );
    }

    for list in ["claim", "release"] {
        assert_only(
            apps_errors(
                "post = [",
                &format!(
                    "{list} = [{{ kind = \"env\", name = \"Path\", value = \"x\" }}]\npost = ["
                ),
            ),
            CatalogError::BadAction {
                id: id("frame-rust"),
                field: "name",
            },
        );
    }
}

#[test]
fn only_exe_installers_may_run_as_the_user() {
    let msi = r#"format = "msi" }
post = ["#;
    assert_eq!(
        apps_errors(
            msi,
            "format = \"exe\", args = [\"/S\"], scope = \"user\" }\npost = ["
        ),
        vec![]
    );
    for format in ["msi", "bin"] {
        assert_only(
            apps_errors(
                msi,
                &format!("format = \"{format}\", scope = \"user\" }}\npost = ["),
            ),
            CatalogError::BadScope {
                id: id("frame-rust"),
            },
        );
    }
    assert_eq!(
        apps_errors(msi, "format = \"msi\", scope = \"machine\" }\npost = ["),
        vec![]
    );
}

#[test]
fn requires_graph_is_sound() {
    for (from, to, field) in [
        (
            r#"requires = ["topbar"]"#,
            r#"requires = ["rust-explorer"]"#,
            "requires",
        ),
        (
            r#"conflicts = ["rust-explorer"]"#,
            r#"conflicts = ["rust-explorer-app"]"#,
            "conflicts",
        ),
        (
            r#"else = "rust-explorer-app""#,
            r#"else = "rust-explorer""#,
            "else",
        ),
    ] {
        let found = apps_errors(from, to);
        assert!(
            found.iter().any(|err| matches!(
                err,
                CatalogError::SelfReference { field: f, .. } if *f == field
            )),
            "{to}: {found:?}"
        );
    }
    assert_only(
        apps_errors(
            r#"source = { kind = "winrust", component = "topbar" }"#,
            "source = { kind = \"winrust\", component = \"topbar\" }\nrequires = [\"rust-explorer\"]",
        ),
        CatalogError::RequiresCycle { id: id("topbar") },
    );
    assert_only(
        apps_errors(
            r#"conflicts = ["rust-explorer"]"#,
            "conflicts = [\"rust-explorer\"]\nrequires = [\"rust-explorer\"]",
        ),
        CatalogError::RequiresConflict {
            id: id("rust-explorer-app"),
            target: id("rust-explorer"),
        },
    );
    let topbar = r#"source = { kind = "winrust", component = "topbar" }"#;
    assert_only(
        apps_errors(
            topbar,
            &format!("{topbar}\nconflicts = [\"rust-explorer\"]"),
        ),
        CatalogError::RequiresConflict {
            id: id("rust-explorer"),
            target: id("topbar"),
        },
    );
    let apps = swap(
        &swap(
            APPS,
            topbar,
            &format!("{topbar}\nrequires = [\"windows-shell\"]"),
        ),
        r#"requires = ["topbar"]"#,
        "requires = [\"topbar\"]\nconflicts = [\"windows-shell\"]",
    );
    assert_only(
        errors(&Sources {
            apps: &[("apps.toml", &apps)],
            ..OK
        }),
        CatalogError::RequiresConflict {
            id: id("rust-explorer"),
            target: id("windows-shell"),
        },
    );
}

#[test]
fn ready_apps_do_not_lean_on_waiting_ones() {
    for (from, to, field) in [
        (
            r#"requires = ["topbar"]"#,
            r#"requires = ["rustyrar"]"#,
            "requires",
        ),
        (
            r#"else = "rust-explorer-app""#,
            r#"else = "rustyrar""#,
            "else",
        ),
    ] {
        assert_only(
            apps_errors(from, to),
            CatalogError::WaitingRef {
                id: id("rust-explorer"),
                field,
                target: id("rustyrar"),
            },
        );
    }
    assert_eq!(
        apps_errors(
            "why_off = \"En espera.\"",
            "why_off = \"En espera.\"\nrequires = [\"topbar\"]",
        ),
        vec![]
    );
}

#[test]
fn roles_and_their_apps_share_a_screen() {
    assert_only(
        apps_errors("roles = [\"interface\"]\n", ""),
        CatalogError::BuiltinWithoutRole {
            role: id("interface"),
            builtin: id("windows-shell"),
        },
    );
    assert_eq!(
        sorted(apps_errors(
            "mono = \"Wi\"\nscreen = \"personalizacion\"",
            "mono = \"Wi\"\nscreen = \"terminal\"",
        )),
        sorted(vec![
            CatalogError::WrongScreen {
                from: id("interface"),
                target: id("windows-shell"),
            },
            CatalogError::WrongScreen {
                from: id("windows-shell"),
                target: id("interface"),
            },
        ])
    );
    assert_only(
        apps_errors(
            "screen = \"terminal\"\nroles = [\"terminal\"]",
            "screen = \"opcionales\"\nroles = [\"terminal\"]",
        ),
        CatalogError::WrongScreen {
            from: id("alacritty"),
            target: id("terminal"),
        },
    );
}

#[test]
fn unknown_fields_and_values_do_not_load() {
    for (from, to, token) in [
        (r#"bucket = "main""#, r#"bucket = "versions""#, "versions"),
        (r#"savings = "ahorra""#, r#"savings = "mucho""#, "mucho"),
        (r#"format = "msi""#, r#"format = "dmg""#, "dmg"),
        (
            r#"mono = "Ou""#,
            "mono = \"Ou\"\nicono = \"x.png\"",
            "icono",
        ),
        (
            r#", exe = "hypertask.exe""#,
            r#", exe = "hypertask.exe", silent = true"#,
            "silent",
        ),
        (
            r#"kind = "manual", text"#,
            r#"kind = "manual", texto"#,
            "texto",
        ),
        (r#"hive = "HKCU""#, r#"hive = "HKCR""#, "HKCR"),
        (
            r#"source = { kind = "builtin" }"#,
            r#"source = { kind = "builtin", id = "x" }"#,
            "id",
        ),
        (
            r#"source = { kind = "builtin" }"#,
            r#"source = { kind = "feature", name = "x" }"#,
            "name",
        ),
    ] {
        let err = load_error(&swap(APPS, from, to));
        assert_eq!(err.file, "apps.toml");
        let detail = err.source.to_string();
        assert!(detail.contains(token), "{token:?} not in {detail:?}");
        assert!(!err.to_string().contains(&detail));
    }
    assert_eq!(
        apps_errors(
            r#"source = { kind = "builtin" }"#,
            r#"source = { kind = "feature" }"#
        ),
        vec![]
    );
}

#[test]
fn winrust_components_are_an_allow_list() {
    for component in ["Debloat", "debloat", "purge", "--all"] {
        let err = load_error(&swap(
            APPS,
            r#"component = "topbar""#,
            &format!("component = {component:?}"),
        ));
        assert!(err.source.to_string().contains(component));
    }
}

#[test]
fn catalog_errors_are_std_errors() {
    let err: Box<dyn std::error::Error> = Box::new(CatalogError::BadMono { id: id("ouch") });
    assert!(err.to_string().contains("ouch"));
}

#[test]
fn waiting_apps_say_why_and_others_have_a_source() {
    assert_only(
        apps_errors("why_off = \"En espera.\"\n", ""),
        CatalogError::MissingWhyOff { id: id("rustyrar") },
    );
    assert_only(
        apps_errors("status = \"en-espera\"\n", ""),
        CatalogError::MissingSource { id: id("rustyrar") },
    );
    assert_only(
        apps_errors(r#"why_off = "En espera.""#, r#"why_off = "  ""#),
        CatalogError::MissingWhyOff { id: id("rustyrar") },
    );
    assert_only(
        apps_errors(
            r#"desc = "comprimir""#,
            "desc = \"comprimir\"\nstatus = \"en-espera\"",
        ),
        CatalogError::MissingWhyOff { id: id("ouch") },
    );
}

#[test]
fn mono_has_one_or_two_chars() {
    assert_eq!(apps_errors(r#"mono = "Ou""#, r#"mono = "Ñé""#), vec![]);
    assert_eq!(apps_errors(r#"mono = "Ou""#, r#"mono = "O""#), vec![]);
    for bad in ["", "Ouc"] {
        assert_only(
            apps_errors(r#"mono = "Ou""#, &format!("mono = {bad:?}")),
            CatalogError::BadMono { id: id("ouch") },
        );
    }
}

#[test]
fn desc_fits_the_card() {
    let fits = "é".repeat(90);
    assert_eq!(
        apps_errors(r#"desc = "comprimir""#, &format!("desc = {fits:?}")),
        vec![]
    );
    let long = "é".repeat(91);
    assert_only(
        apps_errors(r#"desc = "comprimir""#, &format!("desc = {long:?}")),
        CatalogError::DescTooLong { id: id("ouch") },
    );
    assert_only(
        apps_errors(r#"desc = "La terminal.""#, &format!("desc = {long:?}")),
        CatalogError::DescTooLong {
            id: id("alacritty"),
        },
    );
}

#[test]
fn up_to_roles_have_max() {
    let roles = swap(ROLES, "max = 2\n", "");
    assert_only(
        errors(&Sources {
            roles: &roles,
            ..OK
        }),
        CatalogError::MissingMax {
            role: id("terminal"),
        },
    );
    assert_only(
        roles_errors("max = 2\n", "max = 0\n"),
        CatalogError::BadMax {
            role: id("terminal"),
        },
    );
    assert_only(
        roles_errors("mode = \"exclusive\"\n", "mode = \"exclusive\"\nmax = 1\n"),
        CatalogError::BadMax {
            role: id("interface"),
        },
    );
}

#[test]
fn theme_lists_are_not_empty() {
    let starship =
        "[[starship]]\nid = \"tokyo-night\"\npreview = [\"#769ff0\", \"#394260\", \"#212736\"]\n";
    let themes = format!("starship = []\n{}", swap(THEMES, starship, ""));
    assert_only(
        errors(&Sources {
            themes: &themes,
            ..OK
        }),
        CatalogError::EmptyThemeList { list: "starship" },
    );
}

#[test]
fn placeholders_are_reported_with_their_path() {
    assert_only(
        apps_errors(r#"args = ["-s"]"#, r#"args = ["COMPROBAR"]"#),
        CatalogError::Placeholder {
            path: id("apps.nvidia-app.source.args.0"),
        },
    );
    assert_only(
        apps_errors(r#"args = ["-s"]"#, r#"args = ["-s COMPROBAR"]"#),
        CatalogError::Placeholder {
            path: id("apps.nvidia-app.source.args.0"),
        },
    );
    let themes = swap(THEMES, r##""#394260""##, r#""COMPROBAR""#);
    assert_only(
        errors(&Sources {
            themes: &themes,
            ..OK
        }),
        CatalogError::Placeholder {
            path: id("themes.starship.tokyo-night.preview.1"),
        },
    );
}

#[test]
fn icons_must_be_known() {
    let catalog = match Catalog::load_from_strs(&OK) {
        Ok(catalog) => catalog,
        Err(err) => panic!("fixture does not load: {err}"),
    };
    let known = [
        "winrust.png",
        "alacritty.png",
        "hypertask.png",
        "hermes.png",
        "nvidia.png",
    ];
    assert_eq!(
        catalog.unknown_icons(&known),
        vec![CatalogError::UnknownIcon {
            id: id("ouch"),
            icon: id("ouch.png"),
        }]
    );
}

#[test]
fn embedded_catalogue_is_valid() {
    assert_eq!(Catalog::embedded().validate(), vec![]);
}

#[test]
fn embedded_icons_exist_in_the_design_folder() {
    let known: Vec<String> = ICON_FILES
        .iter()
        .map(|name| match name.strip_suffix(".ico") {
            Some(stem) => format!("{stem}.png"),
            None => (*name).to_owned(),
        })
        .collect();
    let known: Vec<&str> = known.iter().map(String::as_str).collect();
    assert_eq!(Catalog::embedded().unknown_icons(&known), vec![]);
}

#[test]
fn embedded_files_are_all_loaded() {
    let catalog = Catalog::embedded();
    assert_eq!(EMBEDDED.apps.len(), 4);
    assert!(catalog.apps.iter().any(|app| app.id == "nvidia-app"));
    assert!(catalog.apps.iter().any(|app| app.id == "windows-shell"));
    assert!(catalog.apps.iter().any(|app| app.id == "git"));
    assert!(catalog.apps.iter().any(|app| app.id == "zed"));
    assert!(catalog.roles.iter().any(|role| role.id == "terminal"));
    assert!(!catalog.groups.is_empty());
}

#[test]
fn owns_when_required_needs_an_owning_role_and_a_requirer() {
    let topbar = "source = { kind = \"winrust\", component = \"topbar\" }\n";
    assert_only(
        apps_errors(topbar, &format!("{topbar}owns_when_required = true\n")),
        CatalogError::BadOwnsWhenRequired { id: id("topbar") },
    );
    let alacritty = "source = { kind = \"winget\", id = \"Alacritty.Alacritty\" }\n";
    assert_only(
        apps_errors(
            alacritty,
            &format!("{alacritty}owns_when_required = true\n"),
        ),
        CatalogError::BadOwnsWhenRequired {
            id: id("alacritty"),
        },
    );
}

#[test]
#[ignore = "release gate: cargo test -p winosrust-core --test catalog -- --ignored"]
fn pinned_logos_still_match_their_sha256() {
    let mut pins: BTreeMap<String, String> = BTreeMap::new();
    for app in Catalog::embedded().apps {
        if let Some(icon) = app.icon_download {
            let pinned = pins.entry(icon.url.clone()).or_insert(icon.sha256.clone());
            assert_eq!(*pinned, icon.sha256, "{}: {}", app.id, icon.url);
        }
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("pinned-logos");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("dir");
    let mut changed = Vec::new();
    for (i, (url, sha256)) in pins.iter().enumerate() {
        let out = dir.join(i.to_string());
        let ok = Command::new("curl")
            .args([
                "--disable",
                "--silent",
                "--show-error",
                "--fail",
                "--location",
            ])
            .args([
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-redirs",
                "5",
            ])
            .args(["--max-filesize", &ICON_CAPS.max_size.to_string()])
            .args(["--max-time", &ICON_CAPS.budget.as_secs().to_string()])
            .arg("--output")
            .arg(&out)
            .args(["--url", url])
            .status()
            .expect("curl")
            .success();
        let found = fs::read(&out).ok().filter(|_| ok).map(|bytes| {
            let mut sha = Sha256::default();
            sha.update(&bytes);
            hex(&sha.finish())
        });
        if found.as_deref() != Some(sha256.as_str()) {
            changed.push(format!("{url}: {found:?}"));
        }
    }
    assert!(changed.is_empty(), "{changed:#?}");
}
