use std::collections::BTreeSet;

use winosrust_core::catalog::Hardware;
use winosrust_core::drivers::{
    DriverUpdate, INSTALL_SCRIPT, Installed, SEARCH_SCRIPT, Search, card_detail, card_name,
    chosen_found, mono, parse_install, parse_search, update_id, why_failed,
};
use winosrust_core::hw::{Device, DeviceKind, devices, vendors_of};

const NV: &str = "6f1b0c1e-7d2a-4a8e-9a55-0c9d9a1b2c3d";
const RT: &str = "0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9";

fn update(id: &str, title: &str, class: &str) -> DriverUpdate {
    DriverUpdate {
        id: id.into(),
        title: title.into(),
        class: class.into(),
        manufacturer: title.split(" - ").next().unwrap_or_default().into(),
        ..DriverUpdate::default()
    }
}

#[test]
fn only_chosen_updates_the_worker_also_finds_are_installed() {
    let found = vec![NV.to_owned(), RT.to_owned()];
    let chosen = vec![
        RT.to_owned(),
        "c0ffee00-0000-0000-0000-000000000000".to_owned(),
    ];
    assert_eq!(chosen_found(&chosen, &found), vec![RT.to_owned()]);
    assert!(chosen_found(&[], &found).is_empty());
    assert!(chosen_found(&chosen, &[]).is_empty());
    let twice = vec![NV.to_owned(), NV.to_owned()];
    assert_eq!(chosen_found(&twice, &found), vec![NV.to_owned()]);
    let upper = vec![NV.to_uppercase()];
    assert_eq!(chosen_found(&upper, &found), vec![NV.to_owned()]);
}

#[test]
fn update_ids_must_be_guids() {
    assert_eq!(update_id(NV).as_deref(), Some(NV));
    assert_eq!(
        update_id(&format!(" {} ", NV.to_uppercase())).as_deref(),
        Some(NV)
    );
    for bad in [
        "",
        "not-a-guid",
        "6f1b0c1e7d2a4a8e9a550c9d9a1b2c3d",
        "6f1b0c1e-7d2a-4a8e-9a55-0c9d9a1b2c3",
        "6f1b0c1e-7d2a-4a8e-9a55-0c9d9a1b2c3g",
        "6f1b0c1e-7d2a-4a8e-9a55-0c9d9a1b2c3d'",
        "{6f1b0c1e-7d2a-4a8e-9a55-0c9d9a1b2c3d}",
    ] {
        assert_eq!(update_id(bad), None, "{bad}");
    }
}

#[test]
fn the_search_result_is_parsed_and_bad_entries_are_dropped() {
    let json = format!(
        "\u{feff}[{{\"id\":\"{NV}\",\"title\":\"NVIDIA - Display - 32.0.15.6094\",\"class\":\"Display\",\"manufacturer\":\"NVIDIA\"}},\
         {{\"id\":\"not-a-guid\",\"title\":\"x\",\"class\":\"\",\"manufacturer\":\"\"}},\
         {{\"id\":\"{RT}\",\"title\":\"\",\"class\":\"MEDIA\",\"manufacturer\":\"Realtek\"}},\
         {{\"id\":\"{NV}\",\"title\":\"dup\",\"class\":\"Display\",\"manufacturer\":\"NVIDIA\"}}]"
    );
    let found = parse_search(Some(0), json.as_bytes(), &[]);
    let Search::Found(list) = found else {
        panic!("{found:?}")
    };
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, NV);
    assert_eq!(parse_search(Some(0), b"[]", &[]), Search::Found(vec![]));
    assert_eq!(parse_search(Some(5), b"", &[]), Search::NeedsAdmin);
    let Search::Failed(text) = parse_search(Some(1), b"", &["0x8024402c".into()]) else {
        panic!()
    };
    assert!(text.contains("0x8024402c"), "{text}");
    assert!(matches!(
        parse_search(Some(0), b"{oops", &[]),
        Search::Failed(_)
    ));
    assert!(matches!(parse_search(None, b"[]", &[]), Search::Failed(_)));
    let long = format!(
        "[{{\"id\":\"{NV}\",\"title\":\"{}\",\"class\":\"Display\",\"manufacturer\":\"NVIDIA\"}}]",
        "a".repeat(500)
    );
    let Search::Found(list) = parse_search(Some(0), long.as_bytes(), &[]) else {
        panic!()
    };
    assert!(list[0].title.chars().count() <= 120);
}

#[test]
fn driver_cards_read_well_in_spanish() {
    let nv = update(NV, "NVIDIA - Display - 32.0.15.6094", "Display");
    assert_eq!(card_name(&nv), "NVIDIA · Display");
    assert_eq!(card_detail(&nv), "Nuevo: 32.0.15.6094 · NVIDIA");
    let audio = update(
        RT,
        "Realtek Semiconductor Corp. - MEDIA - 6.0.9600.1",
        "MEDIA",
    );
    assert_eq!(
        card_detail(&audio),
        "Nuevo: 6.0.9600.1 · Realtek Semiconductor Corp."
    );
    let odd = update(RT, "Some vendor driver update", "Firmware");
    assert_eq!(card_name(&odd), "Some vendor driver update");
    assert_eq!(card_detail(&odd), "Some vendor driver update");
    let dated = DriverUpdate {
        date: "2025-03-04".into(),
        manufacturer: String::new(),
        ..odd
    };
    assert_eq!(card_detail(&dated), "Nuevo: 2025-03-04");
    assert_eq!(mono("NVIDIA"), "Nv");
    assert_eq!(mono("Intel"), "In");
    assert_eq!(mono("realtek"), "Re");
    assert_eq!(mono("Ü"), "Ü");
    assert_eq!(mono(""), "?");
}

#[test]
fn the_install_result_lists_what_went_in_and_asks_for_a_reboot() {
    let chosen = vec![NV.to_owned(), RT.to_owned()];
    let other = "c0ffee00-0000-0000-0000-000000000000";
    let text = format!(
        "\u{feff}found {NV}\r\nfound {other}\r\nok {NV}\r\nok {other}\r\nfailed {RT} 0x80240022\r\nreboot\r\n"
    );
    assert_eq!(
        parse_install(&text, Some(&chosen)),
        Installed {
            ok: vec![NV.to_owned()],
            failed: vec![],
            missing: vec![RT.to_owned()],
            reboot: true,
            titles: vec![],
            skipped_firmware: false,
            manual: vec![],
        }
    );
    let text = format!(
        "found {RT}\r\nfound {NV}\r\ntitle {NV} NVIDIA - Display - 32.0.15.6094\r\nfailed {RT} input\r\nok {NV}\r\n"
    );
    assert_eq!(
        parse_install(&text, Some(&chosen)),
        Installed {
            ok: vec![NV.to_owned()],
            failed: vec![(RT.to_owned(), "input".to_owned())],
            missing: vec![],
            reboot: false,
            titles: vec![(NV.to_owned(), "NVIDIA - Display - 32.0.15.6094".to_owned())],
            skipped_firmware: false,
            manual: vec![],
        }
    );
    assert_eq!(
        parse_install("", Some(&chosen)),
        Installed {
            missing: chosen.clone(),
            ..Installed::default()
        }
    );
    assert_eq!(
        parse_install(&format!("firmware {NV}\r\n"), None),
        Installed {
            skipped_firmware: true,
            ..Installed::default()
        }
    );
    assert!(!parse_install("firmware nope\r\n", None).skipped_firmware);
}

#[test]
fn installing_everything_takes_every_driver_found() {
    let text = format!(
        "found {NV}\r\nfound {RT}\r\nok {NV}\r\nfailed {RT} eula\r\nok c0ffee00-0000-0000-0000-000000000000\r\n"
    );
    let done = parse_install(&text, None);
    assert_eq!(done.ok, vec![NV.to_owned()]);
    assert_eq!(done.failed, vec![(RT.to_owned(), "eula".to_owned())]);
    assert!(done.missing.is_empty());
    let text = format!("found {NV}\r\nfound {RT}\r\nok {NV}\r\nmanual {RT} input\r\n");
    let done = parse_install(&text, None);
    assert_eq!(done.ok, vec![NV.to_owned()]);
    assert!(done.failed.is_empty());
    assert_eq!(done.manual, vec![(RT.to_owned(), "input".to_owned())]);
    assert_eq!(parse_install("", None), Installed::default());
    let long = format!(
        "found {NV}\r\ntitle {NV} {}\r\nok {NV}\r\n",
        "é".repeat(300)
    );
    let done = parse_install(&long, None);
    assert_eq!(done.titles[0].1.chars().count(), 120);
}

#[test]
fn the_scripts_reset_modules_and_never_evaluate_text() {
    for script in [SEARCH_SCRIPT, INSTALL_SCRIPT] {
        assert!(script.contains("$env:PSModulePath = \"$PSHOME\\Modules\""));
        assert!(script.contains("Microsoft.Update.Session"));
        assert!(script.contains("Type='Driver'"));
        for banned in [
            "Invoke-Expression",
            "iex ",
            "DownloadString",
            "-EncodedCommand",
        ] {
            assert!(!script.contains(banned), "{banned}");
        }
    }
    assert!(INSTALL_SCRIPT.contains("RebootRequired"));
    assert!(INSTALL_SCRIPT.contains("-contains"));
    for rule in [
        "CanRequestUserInput",
        "ForceQuiet = $true",
        "IsDownloaded",
        "EulaAccepted",
        "$work.all",
        "-Encoding UTF8",
    ] {
        assert!(INSTALL_SCRIPT.contains(rule), "{rule}");
    }
}

#[test]
fn the_search_marks_what_windows_update_cannot_install_quietly() {
    assert!(SEARCH_SCRIPT.contains(
        "manual = if (-not $u.EulaAccepted) { 'eula' } elseif ($u.InstallationBehavior.CanRequestUserInput) { 'input' } else { '' }"
    ));
    assert_eq!(
        why_failed("input"),
        "necesita que lo instales a mano desde Windows Update"
    );
    assert_eq!(why_failed("eula"), "hay que aceptar su licencia");
    assert_eq!(why_failed("0x80240022"), "0x80240022");
}

#[test]
fn installing_everything_leaves_what_needs_a_person_as_manual_not_failed() {
    let branch = INSTALL_SCRIPT
        .split("Write-Result (\"title $id \"")
        .nth(1)
        .and_then(|rest| rest.split("[void]$chosen.Add($u)").next())
        .expect("manual branch");
    assert!(branch.contains("$word = if ($all) { 'manual' } else { 'failed' }"));
    assert!(branch.contains("Write-Result \"$word $id eula\""));
    assert!(branch.contains("Write-Result \"$word $id input\""));
}

#[test]
fn installing_everything_skips_firmware_before_it_is_counted() {
    let skip = INSTALL_SCRIPT
        .find("if ($all -and ([string]$u.DriverClass -eq 'Firmware' -or [string]$u.Title -match '\\b(Firmware|BIOS|UEFI)\\b' -or @($u.Categories | Where-Object { [string]$_.Name -match 'Firmware' }).Count -gt 0)) {")
        .expect("firmware skip");
    let found = INSTALL_SCRIPT
        .find("Write-Result \"found $id\"")
        .expect("found");
    assert!(skip < found);
    assert!(INSTALL_SCRIPT[skip..found].contains("Write-Result \"firmware $id\""));
    assert!(INSTALL_SCRIPT[skip..found].contains("continue"));
}

#[test]
fn a_zero_com_date_is_not_sent() {
    assert!(SEARCH_SCRIPT.contains("$u.DriverVerDate -and $u.DriverVerDate.Year -gt 1980"));
}

#[test]
fn devices_give_names_and_vendors() {
    let found = devices(
        &[
            (
                "NVIDIA GeForce RTX 4070".into(),
                r"PCI\VEN_10DE&DEV_2786&SUBSYS".into(),
            ),
            (
                "NVIDIA GeForce RTX 4070".into(),
                r"PCI\VEN_10DE&DEV_2786&SUBSYS".into(),
            ),
            (
                "Microsoft Remote Display Adapter".into(),
                r"SWD\REMOTEDISPLAYENUM".into(),
            ),
            (
                "AMD Radeon(TM) Graphics".into(),
                r"PCI\VEN_1002&DEV_164E".into(),
            ),
        ],
        Some((
            "AuthenticAMD".into(),
            "  AMD Ryzen 7 7800X3D 8-Core Processor   ".into(),
        )),
    );
    assert_eq!(
        found,
        vec![
            Device {
                kind: DeviceKind::Gpu,
                name: "NVIDIA GeForce RTX 4070".into(),
                vendor: Some(Hardware::Nvidia),
            },
            Device {
                kind: DeviceKind::Gpu,
                name: "AMD Radeon(TM) Graphics".into(),
                vendor: Some(Hardware::Amd),
            },
            Device {
                kind: DeviceKind::Cpu,
                name: "AMD Ryzen 7 7800X3D 8-Core Processor".into(),
                vendor: None,
            },
        ]
    );
    assert_eq!(
        vendors_of(&found, &[]),
        BTreeSet::from([Hardware::Nvidia, Hardware::Amd])
    );

    let intel = devices(
        &[
            (
                "Intel(R) UHD Graphics 730".into(),
                r"PCI\VEN_8086&DEV_4692&SUBSYS".into(),
            ),
            (
                "Microsoft Basic Render Driver".into(),
                r"ROOT\BasicRender".into(),
            ),
        ],
        Some(("GenuineIntel".into(), "Intel(R) Core(TM) i5-12400".into())),
    );
    assert_eq!(intel.len(), 2);
    assert_eq!(intel[0].kind, DeviceKind::Gpu);
    assert_eq!(intel[0].vendor, Some(Hardware::Intel));
    assert_eq!(intel[1].kind, DeviceKind::Cpu);
    assert_eq!(intel[1].vendor, Some(Hardware::Intel));
    assert_eq!(vendors_of(&intel, &[]), BTreeSet::from([Hardware::Intel]));

    let vm = devices(
        &[(
            "Microsoft Basic Display Adapter".into(),
            r"PCI\VEN_1234&DEV_1111".into(),
        )],
        Some(("".into(), "   ".into())),
    );
    assert_eq!(
        vm,
        vec![Device {
            kind: DeviceKind::Gpu,
            name: "Microsoft Basic Display Adapter".into(),
            vendor: None,
        }]
    );
    assert!(vendors_of(&vm, &[]).is_empty());
    assert!(devices(&[], None).is_empty());
}
