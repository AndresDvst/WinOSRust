use std::fs;
use std::path::{Path, PathBuf};

fn app_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn root() -> PathBuf {
    app_dir().join("../..")
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn icons() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(app_dir().join("assets/icons"))
        .expect("assets/icons")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".png"))
        .collect();
    names.sort();
    names
}

fn locked() -> Vec<(String, String)> {
    let lock = read(&root().join("Cargo.lock"));
    let mut out = Vec::new();
    for block in lock.split("[[package]]").skip(1) {
        let field = |key: &str| {
            block
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{key} = \"")))
                .and_then(|v| v.strip_suffix('"'))
                .map(str::to_owned)
        };
        let (Some(name), Some(version)) = (field("name"), field("version")) else {
            continue;
        };
        if field("source").is_some() {
            out.push((name, version));
        }
    }
    out
}

fn notices() -> [(&'static str, String); 2] {
    [
        (
            "THIRD-PARTY.txt",
            read(&app_dir().join("assets/THIRD-PARTY.txt")),
        ),
        ("NOTICES", read(&root().join("NOTICES"))),
    ]
}

#[test]
fn every_icon_has_a_notice() {
    let icons = icons();
    assert!(icons.len() > 50);
    for (file, text) in notices() {
        let missing: Vec<&String> = icons
            .iter()
            .filter(|i| !text.contains(&format!("installer/app/assets/icons/{i}")))
            .collect();
        assert!(missing.is_empty(), "{file} misses icons {missing:?}");
    }
}

#[test]
fn every_locked_crate_has_a_notice() {
    let crates = locked();
    assert!(crates.len() > 100);
    for (file, text) in notices() {
        let missing: Vec<String> = crates
            .iter()
            .map(|(name, version)| format!("{name} {version}"))
            .filter(|c| {
                !text
                    .lines()
                    .any(|l| l.trim() == c || l.starts_with(&format!("{c} ")))
            })
            .collect();
        assert!(missing.is_empty(), "{file} misses crates {missing:?}");
    }
}

#[test]
fn notices_carry_the_licence_texts() {
    let text = &notices()[0].1;
    for needle in [
        "Copyright (c) 2026 AndresDvst",
        "Copyright (c) 2022 CT Tech Group LLC",
        "Copyright (c) Microsoft Corporation. All rights reserved.",
        "Apache License\n                           Version 2.0, January 2004",
        "Mozilla Public License Version 2.0",
        "ISC License",
        "https://creativecommons.org/licenses/by/4.0/",
        "jannuary",
    ] {
        assert!(text.contains(needle), "missing {needle:?}");
    }
}
