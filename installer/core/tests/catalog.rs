use winosrust_core::catalog::{Catalog, CatalogError, EMBEDDED, Sources};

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
[[tab]]
id = "apps"
screen = "opcionales"
title = "Apps"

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
tab = "apps"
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
source = { kind = "vendor", url = "https://us.download.nvidia.com/nvapp/client/11.0.9.603/x64/NVIDIA_app.exe", publisher = "NVIDIA Corporation", args = ["-s"], headers = { Referer = "https://www.nvidia.com/" } }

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
post = [{ kind = "env", name = "FRAME", value = "1" }]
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

const OK: Sources<'static> = Sources {
    roles: ROLES,
    groups: GROUPS,
    apps: &[("apps.toml", APPS)],
    winrust: WINRUST,
    themes: THEMES,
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

    let groups = swap(GROUPS, r#"tab = "apps""#, r#"tab = "nope""#);
    assert_only(
        errors(&Sources {
            groups: &groups,
            ..OK
        }),
        unknown("editors", "tab", "nope"),
    );
}

#[test]
fn groups_and_tabs_match_their_screen() {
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
    let groups = swap(
        GROUPS,
        "screen = \"opcionales\"\ntab = \"apps\"",
        "screen = \"terminal\"\ntab = \"apps\"",
    );
    let found = errors(&Sources {
        groups: &groups,
        ..OK
    });
    assert!(found.contains(&CatalogError::WrongScreen {
        from: id("editors"),
        target: id("apps"),
    }));
}

#[test]
fn sha256_is_64_lowercase_hex() {
    let github = "2142bf9b6c1c6e4132f14cdd695248a179b3ea2cff2774b63d69c8c2f6ff8915";
    let upper = github.to_uppercase();
    let not_hex = format!("{}g", &github[..63]);
    for bad in [&github[..63], upper.as_str(), not_hex.as_str()] {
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
    ] {
        assert_only(
            apps_errors(good, bad),
            CatalogError::BadGithubUrl {
                id: id("hypertask"),
            },
        );
    }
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
    ] {
        assert_only(
            apps_errors(good, bad),
            CatalogError::BadScriptUrl { id: id("hermes") },
        );
    }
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
fn zip_downloads_name_their_exe() {
    assert_only(
        apps_errors(r#", exe = "hypertask.exe""#, ""),
        CatalogError::ZipWithoutExe {
            id: id("hypertask"),
        },
    );
}

#[test]
fn unknown_fields_and_values_do_not_load() {
    for (from, to) in [
        (r#"bucket = "main""#, r#"bucket = "versions""#),
        (r#"savings = "ahorra""#, r#"savings = "mucho""#),
        (r#"format = "msi""#, r#"format = "dmg""#),
        (r#"mono = "Ou""#, "mono = \"Ou\"\nicono = \"x.png\""),
        (
            r#", exe = "hypertask.exe""#,
            r#", exe = "hypertask.exe", silent = true"#,
        ),
        (r#"kind = "manual", text"#, r#"kind = "manual", texto"#),
    ] {
        let apps = swap(APPS, from, to);
        let loaded = Catalog::load_from_strs(&Sources {
            apps: &[("apps.toml", &apps)],
            ..OK
        });
        match loaded {
            Ok(_) => panic!("{to:?} should not load"),
            Err(err) => assert_eq!(err.file, "apps.toml"),
        }
    }
}

#[test]
fn winrust_never_uses_debloat_or_purge() {
    for component in ["debloat", "purge"] {
        assert_only(
            apps_errors(
                r#"component = "topbar""#,
                &format!("component = {component:?}"),
            ),
            CatalogError::ForbiddenComponent {
                id: id("topbar"),
                component: id(component),
            },
        );
    }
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
fn embedded_catalogue_only_has_the_known_placeholders() {
    let mut found = Catalog::embedded().validate();
    found.sort();
    let mut expected: Vec<CatalogError> = [
        "apps.amd-software.source.args.0",
        "apps.codex.source.id",
        "apps.magnitude.source.args.0",
        "apps.nvidia-app.source.args.0",
        "apps.rusty-teams.source.args.0",
        "themes.fastfetch.examples/20.preview.0",
        "themes.fastfetch.examples/20.preview.1",
        "themes.fastfetch.examples/20.preview.2",
        "themes.fastfetch.examples/29.preview.0",
        "themes.fastfetch.examples/29.preview.1",
        "themes.fastfetch.examples/29.preview.2",
        "themes.fastfetch.examples/32.preview.1",
        "themes.fastfetch.examples/32.preview.2",
        "themes.fastfetch.examples/8.preview.1",
        "themes.fastfetch.examples/8.preview.2",
    ]
    .into_iter()
    .map(|path| CatalogError::Placeholder { path: id(path) })
    .collect();
    expected.sort();
    assert_eq!(found, expected);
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
    assert!(!catalog.groups.is_empty() && !catalog.tabs.is_empty());
}
