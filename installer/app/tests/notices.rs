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
fn slint_comes_with_its_gpl_licence_only() {
    let text = &notices()[0].1;
    let linked = section(text, "\n6. Rust crates\n", "\n7. Other crates");
    assert!(linked.contains("Used under GPL-3.0-only."));
    assert!(linked.contains("GPL-3.0-only.txt"));
    assert!(!linked.contains("LicenseRef-Slint-Royalty-free-2.0.md"));
    assert!(!linked.contains("LicenseRef-Slint-Software-3.0.md"));
}

fn copyleft() -> Vec<(String, String)> {
    let tsv = read(&root().join("scripts/notices/icons.tsv"));
    let mut lines = tsv.lines();
    let head: Vec<&str> = lines.next().expect("header").split('\t').collect();
    let column = |name: &str| head.iter().position(|h| *h == name).expect(name);
    let (name, licence) = (column("name"), column("licence"));
    lines
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter_map(|row| {
            let id = row[licence].split(' ').next()?;
            ["GPL-", "AGPL-", "EUPL-"]
                .iter()
                .any(|p| id.starts_with(p))
                .then(|| (row[name].to_owned(), id.to_owned()))
        })
        .collect()
}

fn icon_block<'a>(text: &'a str, name: &str) -> &'a str {
    let head = format!("\n{name}\n  File:      installer/app/assets/icons/{name}.png\n");
    let from = text
        .find(&head)
        .unwrap_or_else(|| panic!("no block for {name}"))
        + 1;
    let rest = &text[from + head.len()..];
    let to = [rest.find("\n  File:      "), rest.find("\n=====")]
        .into_iter()
        .flatten()
        .min()
        .map_or(text.len(), |i| from + head.len() + i);
    &text[from..to]
}

fn pinned(block: &str) -> bool {
    block.split_whitespace().any(|w| {
        w.starts_with("https://github.com/")
            && w.split('/').nth(5) == Some("blob")
            && w.split('/')
                .nth(6)
                .is_some_and(|c| c.len() == 40 && c.chars().all(|ch| ch.is_ascii_hexdigit()))
    })
}

#[test]
fn copyleft_icons_carry_their_licence_and_source() {
    let icons = icons();
    let copyleft = copyleft();
    assert_eq!(copyleft.len(), 15, "{copyleft:?}");
    assert!(!copyleft.iter().any(|(name, _)| name == "termusic"));
    for (file, text) in notices() {
        for (name, licence) in &copyleft {
            assert!(icons.contains(&format!("{name}.png")), "{name}.png");
            let block = icon_block(&text, name);
            assert!(
                block.contains(licence.as_str()),
                "{file}: {name} licence\n{block}"
            );
            let original = block
                .lines()
                .find_map(|l| l.trim().strip_prefix("Original:"))
                .map(str::trim)
                .unwrap_or_else(|| panic!("{file}: {name} has no in-repo original\n{block}"));
            assert!(
                original.starts_with(&format!("scripts/notices/sources/{name}.")),
                "{file}: {name}: {original}"
            );
            assert!(root().join(original).is_file(), "{original}");
            assert!(
                pinned(block),
                "{file}: {name} has no pinned source link\n{block}"
            );
            assert!(block.contains("  Changes:   "), "{file}: {name}");
        }
    }
    let text = &notices()[0].1;
    let standard = section(text, "\n2. Standard licence texts\n", "\n3. WinUtil");
    for needle in [
        "GNU GENERAL PUBLIC LICENSE\n                       Version 3, 29 June 2007",
        "GNU GENERAL PUBLIC LICENSE\n                       Version 2, June 1991",
        "GNU AFFERO GENERAL PUBLIC LICENSE",
        "EUROPEAN UNION PUBLIC LICENCE v. 1.2",
    ] {
        assert!(standard.contains(needle), "{needle}");
    }
    for (name, _) in &copyleft {
        let block = icon_block(text, name);
        assert!(
            block.contains("Same text as the standard ")
                || block.contains("GENERAL PUBLIC LICENSE")
                || block.contains("EUROPEAN UNION PUBLIC LICENCE"),
            "{name} has no licence text\n{block}"
        );
    }
}

#[test]
fn the_notices_say_the_exe_is_gpl() {
    let statement = "The WinOSRust source code is MIT (LICENSE). The compiled winosrust.exe includes GPL-3.0, AGPL-3.0, GPL-2.0-or-later and EUPL-1.2 artwork and is distributed under GPL-3.0; source: https://github.com/AndresDvst/WinOSRust. Each artwork keeps its own licence; no trademark rights are granted.";
    for (file, text) in notices() {
        let head: String = text
            .split("\n=====")
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(head.contains(statement), "{file}: {head}");
    }
}

#[test]
fn termusic_is_credited_under_mit() {
    let text = &notices()[0].1;
    let block = icon_block(text, "termusic");
    assert!(block.contains("Licence:   MIT"), "{block}");
    assert!(block.contains("Copyright (c) 2021 Larry Hao"), "{block}");
    assert!(!block.contains("GENERAL PUBLIC LICENSE"), "{block}");
    assert!(
        !root()
            .join("scripts/notices/icons/termusic.GPLv3.txt")
            .exists()
    );
}

#[test]
fn kopuz_names_its_logo_designer() {
    for (file, text) in notices() {
        assert!(
            icon_block(&text, "kopuz")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains("Logo design by: Lucas Amorim"),
            "{file}"
        );
    }
}

#[test]
fn the_readme_says_the_exe_is_gpl() {
    let readme = read(&root().join("README.md"));
    let licence = section(&readme, "## Licencia", "\n## ");
    for needle in ["MIT", "GPL-3.0", "LICENSE", "NOTICES"] {
        assert!(licence.contains(needle), "{needle}: {licence}");
    }
}

#[test]
fn the_about_dialog_states_the_exe_licence_and_warranty() {
    let dialog = read(&app_dir().join("ui/screens/dialogs.slint"));
    let about = section(
        &dialog,
        "export component AboutDialog",
        "notices := ListView",
    );
    for line in [
        "@tr(\"El código es MIT. Este .exe lleva logotipos GPL, AGPL y EUPL y se distribuye bajo la GPL-3.0; código fuente en github.com/AndresDvst/WinOSRust.\")",
        "@tr(\"Sin ninguna garantía. Puedes redistribuirlo bajo la GPL-3.0; el texto está más abajo, en la sección 2.\")",
    ] {
        assert!(about.contains(line), "{line}");
    }
}

#[test]
fn every_icon_file_is_a_logo() {
    let logos = read(&app_dir().join("ui/components/logos.slint"));
    for icon in icons() {
        assert!(
            logos.contains(&format!("\"{icon}\",")),
            "{icon} not in Logos.names"
        );
        assert!(
            logos.contains(&format!("@image-url(\"../../assets/icons/{icon}\"),")),
            "{icon} not in Logos.images"
        );
    }
}

#[test]
fn crates_without_a_licence_file_say_which_licence_is_used() {
    let text = &notices()[0].1;
    let accesskit = section(text, "\naccesskit 0.25.2\n", "\n\n");
    assert!(accesskit.contains("Used under Apache-2.0"), "{accesskit}");
}
