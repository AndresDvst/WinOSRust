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
        "Copyright 2015 The Chromium Authors. All rights reserved.",
        "The Rust Standard Library",
        "Copyright (c) 2018 Visly Inc.",
        "Copyright (c) 1994 Anthony Dekker",
    ] {
        assert!(text.contains(needle), "missing {needle:?}");
    }
}

fn section<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let from = text.find(start).unwrap_or_else(|| panic!("no {start:?}"));
    let to = text[from..].find(end).map_or(text.len(), |i| from + i);
    &text[from..to]
}

#[test]
fn the_linked_section_lists_the_linked_crates() {
    for (file, text) in notices() {
        let linked = section(&text, "\n6. Rust crates\n", "\n7. Other crates");
        let crates: Vec<&str> = linked
            .lines()
            .filter(|l| {
                l.split(' ')
                    .nth(1)
                    .is_some_and(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()))
            })
            .filter(|l| !l.starts_with(' '))
            .collect();
        assert!(crates.len() > 100, "{file}: {} crates", crates.len());
        for name in ["slint", "i-slint-core", "accesskit_windows", "windows-sys"] {
            assert!(
                crates.iter().any(|l| l.starts_with(&format!("{name} "))),
                "{file}: {name} not in the linked section"
            );
        }
    }
}

#[test]
fn chromium_code_in_accesskit_is_credited() {
    let text = &notices()[0].1;
    let chromium = section(text, "code adapted from Chromium", "\n====");
    for name in [
        "accesskit 0.25.2",
        "accesskit_consumer 0.39.3",
        "accesskit_windows 0.35.3",
    ] {
        assert!(chromium.contains(name), "{name}");
    }
    assert!(chromium.contains("Neither the name of Google Inc."));
}

#[test]
fn slint_comes_with_its_royalty_free_licence_only() {
    let text = &notices()[0].1;
    let linked = section(text, "\n6. Rust crates\n", "\n7. Other crates");
    assert!(linked.contains("Royalty-free"));
    assert!(!linked.contains("LicenseRef-Slint-Software-3.0.md"));
    assert!(!linked.contains("GPL-3.0-only.txt"));
}

#[test]
fn crates_without_a_licence_file_say_which_licence_is_used() {
    let text = &notices()[0].1;
    let accesskit = section(text, "\naccesskit 0.25.2\n", "\n\n");
    assert!(accesskit.contains("Used under Apache-2.0"), "{accesskit}");
}
