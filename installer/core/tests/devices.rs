use std::collections::BTreeSet;

use winosrust_core::catalog::Hardware;
use winosrust_core::drivers::{
    BY_HAND, DriverUpdate, Entry, FIRMWARE, Group, LICENSE, Search, entries, firmware, group,
    matched, newer, offered, parse_search,
};
use winosrust_core::hw::{
    Device, DeviceKind, PnpDevice, adapters, devices, filetime_date, multi_sz, vendors_of,
};

const NV: &str = "6f1b0c1e-7d2a-4a8e-9a55-0c9d9a1b2c3d";
const RT: &str = "0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9";
const FW: &str = "f1f2f3f4-0000-4000-8000-000000000001";

fn pnp(name: &str, class: &str, hardware: &[&str], compatible: &[&str]) -> PnpDevice {
    PnpDevice {
        name: name.into(),
        class: class.into(),
        hardware: hardware.iter().map(|s| s.to_string()).collect(),
        compatible: compatible.iter().map(|s| s.to_string()).collect(),
        ..PnpDevice::default()
    }
}

fn update(id: &str, title: &str, hwid: &str, date: &str) -> DriverUpdate {
    DriverUpdate {
        id: id.into(),
        title: title.into(),
        class: title.split(" - ").nth(1).unwrap_or_default().into(),
        manufacturer: title.split(" - ").next().unwrap_or_default().into(),
        hwid: hwid.into(),
        date: date.into(),
        ..DriverUpdate::default()
    }
}

fn gpu(name: &str, vendor: Option<Hardware>) -> Device {
    Device {
        kind: DeviceKind::Gpu,
        name: name.into(),
        vendor,
    }
}

#[test]
fn vendor_apps_follow_the_gpu_and_any_intel_part() {
    let nvidia_intel = devices(
        &[("RTX".into(), r"PCI\VEN_10DE&DEV_2504".into())],
        Some(("GenuineIntel".into(), "Core i5".into())),
    );
    assert_eq!(
        vendors_of(&nvidia_intel, &[]),
        BTreeSet::from([Hardware::Nvidia, Hardware::Intel])
    );
    let amd = devices(
        &[("Radeon".into(), r"PCI\VEN_1002&DEV_73BF".into())],
        Some(("AuthenticAMD".into(), "Ryzen".into())),
    );
    let audio = [pnp(
        "AMD High Definition Audio",
        "MEDIA",
        &[r"HDAUDIO\FUNC_01&VEN_1002&DEV_AA01"],
        &[],
    )];
    assert_eq!(vendors_of(&amd, &audio), BTreeSet::from([Hardware::Amd]));
    let nvidia_audio = [pnp(
        "HD Audio",
        "MEDIA",
        &[r"HDAUDIO\FUNC_01&VEN_10DE"],
        &[],
    )];
    assert!(vendors_of(&[], &nvidia_audio).is_empty());
    let wifi = [pnp(
        "Intel Wi-Fi 6",
        "Net",
        &[r"PCI\VEN_8086&DEV_A0F0"],
        &[],
    )];
    assert_eq!(
        vendors_of(&amd, &wifi),
        BTreeSet::from([Hardware::Amd, Hardware::Intel])
    );
    let bluetooth = [pnp(
        "Intel Wireless Bluetooth",
        "Bluetooth",
        &[r"USB\VID_8087&PID_0026"],
        &[],
    )];
    assert_eq!(
        vendors_of(&[gpu("x", None)], &bluetooth),
        BTreeSet::from([Hardware::Intel])
    );
}

#[test]
fn the_gpu_list_comes_from_display_devices() {
    let list = [
        pnp("RTX 3060", "Display", &[r"PCI\VEN_10DE&DEV_2504"], &[]),
        pnp(
            "Realtek Audio",
            "MEDIA",
            &[r"HDAUDIO\FUNC_01&VEN_10EC"],
            &[],
        ),
        pnp("Sin ids", "Display", &[], &[]),
    ];
    assert_eq!(
        adapters(&list),
        [("RTX 3060".to_owned(), r"PCI\VEN_10DE&DEV_2504".to_owned())]
    );
}

#[test]
fn multi_strings_and_filetimes_are_read() {
    let wide: Vec<u16> = "PCI\\A\0PCI\\B\0\0junk\0".encode_utf16().collect();
    assert_eq!(multi_sz(&wide), ["PCI\\A", "PCI\\B"]);
    assert!(multi_sz(&[0, 0]).is_empty());
    assert!(multi_sz(&[]).is_empty());
    assert_eq!(filetime_date(116_444_736_000_000_000), "1970-01-01");
    assert_eq!(filetime_date(133_485_408_000_000_000), "2024-01-01");
    assert_eq!(filetime_date(0), "1601-01-01");
    assert_eq!(filetime_date(125_911_584_000_000_000), "2000-01-01");
    assert_eq!(filetime_date(125_962_560_000_000_000), "2000-02-29");
}

#[test]
fn an_update_finds_its_device_by_hardware_id_then_compatible_id() {
    let list = [
        pnp(
            "Realtek Audio",
            "MEDIA",
            &[r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897&SUBSYS_1"],
            &[r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897"],
        ),
        pnp(
            "Otro Realtek",
            "MEDIA",
            &[r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897"],
            &[],
        ),
    ];
    let by_hw = update(
        RT,
        "Realtek - MEDIA - 6.0.9600.1",
        r"hdaudio\func_01&ven_10ec&dev_0897",
        "",
    );
    assert_eq!(matched(&by_hw, &list), [1]);
    let by_compat = update(
        RT,
        "Realtek - MEDIA - 6.0.9600.1",
        r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897&SUBSYS_1",
        "",
    );
    assert_eq!(matched(&by_compat, &list), [0]);
    let only_compat = [list[0].clone()];
    assert_eq!(matched(&by_hw, &only_compat), [0]);
    assert!(matched(&update(RT, "x", "", ""), &list).is_empty());
    assert!(matched(&update(RT, "x", r"PCI\NOPE", ""), &list).is_empty());
}

fn nic(problem: Option<u32>) -> PnpDevice {
    let mut d = pnp("Intel Ethernet", "Net", &[r"PCI\VEN_8086&DEV_15F3"], &[]);
    d.date = "2024-05-01".into();
    d.version = "1.0.2".into();
    d.problem = problem;
    d
}

#[test]
fn twin_devices_are_all_matched_and_covered() {
    let fix = update(
        RT,
        "Intel - Net - 1.0.2",
        r"PCI\VEN_8086&DEV_15F3",
        "2024-05-01",
    );
    let list = [nic(None), nic(Some(28))];
    assert_eq!(matched(&fix, &list), [0, 1]);
    assert_eq!(
        offered(vec![fix.clone()], &list),
        std::slice::from_ref(&fix)
    );
    let got = entries(Some(std::slice::from_ref(&fix)), &list);
    assert_eq!(ids(&got), [(RT, Group::Net)]);
    assert_eq!(got[0].flag, Some("Sin driver"));

    let list = [nic(None), nic(None)];
    assert!(offered(vec![fix.clone()], &list).is_empty());
    let mut old = nic(None);
    old.date = "2023-01-01".into();
    let list = [nic(None), old];
    assert_eq!(
        offered(vec![fix.clone()], &list),
        std::slice::from_ref(&fix)
    );
    let got = entries(Some(&[fix]), &list);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].flag, None);
}

#[test]
fn updates_windows_installs_only_by_hand_are_shown_but_cannot_be_ticked() {
    let json = format!(
        "[{{\"id\":\"{NV}\",\"title\":\"TP-LINK - Android Bootloader Interface\",\"manual\":\"input\"}},\
         {{\"id\":\"{RT}\",\"title\":\"MediaTek - Ports - 3.0.1\",\"manual\":\"eula\"}},\
         {{\"id\":\"{FW}\",\"title\":\"Intel - System - 1.0\",\"manual\":\"$(boom)\"}}]"
    );
    let Search::Found(list) = parse_search(Some(0), json.as_bytes(), &[]) else {
        panic!("search")
    };
    let manual: Vec<&str> = list.iter().map(|u| u.manual.as_str()).collect();
    assert_eq!(manual, ["input", "eula", "input"]);
    let got = entries(Some(&list), &[]);
    let shown: Vec<(&str, bool, &str)> = got
        .iter()
        .map(|e| (e.id.as_str(), e.info, e.detail.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (NV, true, BY_HAND),
            (RT, true, LICENSE),
            (FW, true, BY_HAND)
        ]
    );
    let firmware = DriverUpdate {
        class: "Firmware".into(),
        manual: "eula".into(),
        ..list[2].clone()
    };
    let got = entries(Some(&[firmware]), &[]);
    assert!(got[0].firmware && got[0].info);
    assert_eq!(got[0].detail, format!("{FIRMWARE} {LICENSE}"));
    let Search::Found(plain) = parse_search(
        Some(0),
        format!("[{{\"id\":\"{FW}\",\"title\":\"Intel - System - 1.0\",\"manual\":\" \"}}]")
            .as_bytes(),
        &[],
    ) else {
        panic!("search")
    };
    assert_eq!(plain[0].manual, "");
}

#[test]
fn device_text_drops_control_bidi_and_zero_width_characters() {
    let mut evil = pnp(
        "Teclado\nfalso\u{202e}gpj.exe\u{200b}",
        "",
        &["USB\\VID_1\r\n\u{2066}&PID_2"],
        &[],
    );
    evil.problem = Some(28);
    let got = entries(Some(&[]), &[evil.clone()]);
    assert_eq!(got[0].name, "Tecladofalsogpj.exe");
    assert_eq!(got[0].maker, "Tecladofalsogpj.exe");
    assert_eq!(
        got[0].detail.replace('\u{200b}', ""),
        r"Windows Update no tiene driver (código 28) · USB\VID_1&PID_2"
    );
    assert!(!got[0].detail.chars().any(|c| c.is_control()));
    evil.name = "\u{202e}\n".into();
    evil.hardware = vec!["\u{200f}".into()];
    let got = entries(Some(&[]), &[evil.clone()]);
    assert_eq!(got[0].name, "Dispositivo sin nombre");
    assert_eq!(got[0].detail, "Windows Update no tiene driver (código 28)");
    evil.name = "a\u{00ad}b\u{061c}c\u{2028}d\u{2029}e\u{2060}f\u{2064}g\u{feff}h".into();
    let got = entries(Some(&[]), &[evil.clone()]);
    assert_eq!(got[0].name, "abcdefgh");
    evil.name = "x".repeat(500);
    evil.hardware = vec!["y".repeat(500)];
    let got = entries(Some(&[]), &[evil]);
    assert_eq!(got[0].name.chars().count(), 120);
    assert_eq!(got[0].detail.chars().filter(|&c| c == 'y').count(), 200);
}

fn ids(list: &[Entry]) -> Vec<(&str, Group)> {
    list.iter().map(|e| (e.id.as_str(), e.group)).collect()
}

#[test]
fn entries_name_the_device_and_group_it() {
    let list = [
        pnp(
            "Realtek High Definition Audio",
            "MEDIA",
            &[r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897"],
            &[],
        ),
        pnp(
            "NVIDIA GeForce RTX 3060",
            "Display",
            &[r"PCI\VEN_10DE&DEV_2504"],
            &[],
        ),
    ];
    let found = [
        update(
            RT,
            "Realtek - MEDIA - 6.0.9600.1",
            r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897",
            "",
        ),
        update(FW, "Contoso - Other - 1.0", r"ACPI\NOPE", ""),
        update(
            NV,
            "NVIDIA - Display - 32.0.15.6094",
            r"PCI\VEN_10DE&DEV_2504",
            "",
        ),
    ];
    let got = entries(Some(&found), &list);
    assert_eq!(
        ids(&got),
        [(NV, Group::Display), (RT, Group::Sound), (FW, Group::Other)]
    );
    assert_eq!(got[0].name, "NVIDIA GeForce RTX 3060");
    assert_eq!(got[0].detail, "Nuevo: 32.0.15.6094 · NVIDIA");
    assert_eq!(got[1].name, "Realtek High Definition Audio");
    assert_eq!(got[2].name, "Contoso · Other");
    assert!(
        got.iter()
            .all(|e| !e.info && !e.firmware && e.flag.is_none())
    );
}

#[test]
fn devices_without_a_driver_or_with_errors_are_listed() {
    let mut lost = pnp(
        "Controlador PCI",
        "",
        &[r"PCI\VEN_1B21&DEV_1242&SUBSYS_86751043&REV_00"],
        &[],
    );
    lost.problem = Some(28);
    let mut broken = pnp("Cámara", "Camera", &[r"USB\VID_04F2"], &[]);
    broken.problem = Some(43);
    let mut off = pnp("Apagado", "Net", &[r"PCI\VEN_8086"], &[]);
    off.problem = Some(22);
    let mut gone = pnp("Desconectado", "USB", &[r"USB\VID_1"], &[]);
    gone.problem = Some(45);
    let mut unknown = pnp("", "Unknown", &[], &[]);
    unknown.problem = Some(1);
    let fine = pnp("Teclado", "Keyboard", &[r"HID\VID_1"], &[]);
    let raw = pnp("PDO sin clase", "", &[r"ROOT\X"], &[]);
    let list = [lost, broken, off, gone, unknown, fine, raw];
    let got = entries(Some(&[]), &list);
    assert_eq!(
        ids(&got),
        [
            ("dev:1", Group::Camera),
            ("dev:0", Group::Other),
            ("dev:4", Group::Other)
        ]
    );
    assert!(got.iter().all(|e| e.info));
    assert_eq!(got[0].detail, "Con error (código 43)");
    assert_eq!(
        got[1].detail.replace('\u{200b}', ""),
        r"Windows Update no tiene driver (código 28) · PCI\VEN_1B21&DEV_1242&SUBSYS_86751043&REV_00"
    );
    assert!(got[1].detail.contains("&\u{200b}DEV_1242"));
    assert_eq!(got[2].name, "Dispositivo sin nombre");
    assert_eq!(got[2].detail, "Windows Update no tiene driver (código 1)");

    let fix = update(
        RT,
        "ASMedia - USB - 1.16",
        r"PCI\VEN_1B21&DEV_1242&SUBSYS_86751043&REV_00",
        "",
    );
    let got = entries(Some(&[fix]), &list);
    assert_eq!(got.iter().filter(|e| e.id == "dev:0").count(), 0);
    let card = got.iter().find(|e| e.id == RT).expect("update card");
    assert_eq!(card.name, "Controlador PCI");
    assert_eq!(card.flag, Some("Sin driver"));
}

#[test]
fn groups_keep_their_order() {
    let classes = [
        ("Display", Group::Display),
        ("MEDIA", Group::Sound),
        ("Net", Group::Net),
        ("Bluetooth", Group::Net),
        ("USB", Group::Usb),
        ("USBDevice", Group::Usb),
        ("System", Group::System),
        ("HDC", Group::Storage),
        ("SCSIAdapter", Group::Storage),
        ("DiskDrive", Group::Storage),
        ("HIDClass", Group::Input),
        ("Keyboard", Group::Input),
        ("Mouse", Group::Input),
        ("Camera", Group::Camera),
        ("Image", Group::Camera),
        ("Printer", Group::Other),
        ("", Group::Other),
    ];
    for (class, want) in classes {
        assert_eq!(group(class), want, "{class}");
    }
    let order = [
        Group::Display,
        Group::Sound,
        Group::Net,
        Group::Usb,
        Group::System,
        Group::Storage,
        Group::Input,
        Group::Camera,
        Group::Other,
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]));
    let titles: Vec<&str> = order.iter().map(|g| g.title()).collect();
    assert_eq!(
        titles,
        [
            "Gráfica",
            "Sonido",
            "Red",
            "USB",
            "Chipset y sistema",
            "Almacenamiento",
            "Entrada",
            "Cámara",
            "Otros"
        ]
    );
}

#[test]
fn the_search_reads_the_device_fields_and_old_results() {
    let old = format!(
        r#"[{{"id":"{NV}","title":"NVIDIA - Display - 1","class":"Display","manufacturer":"NVIDIA"}}]"#
    );
    let Search::Found(list) = parse_search(Some(0), old.as_bytes(), &[]) else {
        panic!()
    };
    assert_eq!((list[0].hwid.as_str(), list[0].date.as_str()), ("", ""));
    assert_eq!(list[0].problem, 0);
    let long = "X".repeat(300);
    let new = format!(
        r#"[{{"id":"{NV}","title":"NVIDIA - Display - 1","class":"Display","manufacturer":"NVIDIA","hwid":"PCI\\VEN_10DE&DEV_2504{long}","model":"RTX","date":"2025-01-31","problem":28}},{{"id":"{RT}","title":"t","date":"31/01/2025"}},{{"id":"{FW}","title":"z","date":"1899-12-30"}}]"#
    );
    let Search::Found(list) = parse_search(Some(0), new.as_bytes(), &[]) else {
        panic!()
    };
    assert!(list[0].hwid.starts_with(r"PCI\VEN_10DE&DEV_2504"));
    assert_eq!(list[0].hwid.chars().count(), 200);
    assert_eq!(list[0].model, "RTX");
    assert_eq!(list[0].date, "2025-01-31");
    assert_eq!(list[0].problem, 28);
    assert_eq!(list[1].date, "");
    assert_eq!(list[2].date, "");
}

#[test]
fn without_a_search_missing_drivers_are_listed_without_blaming_windows_update() {
    let mut lost = pnp(
        "Ethernet",
        "Net",
        &[r"PCI\VEN_8086&DEV_15F3", r"PCI\VEN_8086"],
        &[],
    );
    lost.problem = Some(28);
    let mut nameless = pnp("", "Unknown", &[], &[]);
    nameless.problem = Some(1);
    let mut broken = pnp("Cámara", "Camera", &[r"USB\VID_04F2"], &[]);
    broken.problem = Some(43);
    let got = entries(None, &[lost, nameless, broken]);
    assert_eq!(got.len(), 3);
    assert!(got.iter().all(|e| e.info));
    let net = got.iter().find(|e| e.id == "dev:0").expect("net");
    assert_eq!(
        net.detail.replace('\u{200b}', ""),
        r"Sin driver (código 28) · PCI\VEN_8086&DEV_15F3"
    );
    let other = got.iter().find(|e| e.id == "dev:1").expect("unknown");
    assert_eq!(other.detail, "Sin driver (código 1)");
    let cam = got.iter().find(|e| e.id == "dev:2").expect("camera");
    assert_eq!(cam.detail, "Con error (código 43)");
    assert!(got.iter().all(|e| !e.detail.contains("Windows Update")));
}

#[test]
fn firmware_is_flagged_with_a_warning() {
    let list = [pnp("Sistema", "Firmware", &[r"UEFI\RES_{1}"], &[])];
    let bios = update(FW, "Dell - Firmware - 1.2.0", "", "");
    let matched_bios = update(FW, "Dell - Other - 1.2.0", r"uefi\res_{1}", "");
    let driver = update(RT, "Realtek - MEDIA - 6.0", "", "");
    assert!(firmware(&bios, &[]));
    assert!(firmware(&matched_bios, &list));
    assert!(!firmware(&driver, &list));
    let got = entries(Some(&[bios]), &[]);
    assert!(got[0].firmware);
    assert_eq!(got[0].detail, FIRMWARE);
}

#[test]
fn updates_that_are_not_newer_are_hidden() {
    let mut audio = pnp("Audio", "MEDIA", &[r"HDAUDIO\A"], &[]);
    audio.date = "2024-05-01".into();
    audio.version = "6.0.9600.1".into();
    let list = [audio.clone()];
    let at = |date: &str, version: &str| {
        update(
            RT,
            &format!("Realtek - MEDIA - {version}"),
            r"HDAUDIO\A",
            date,
        )
    };
    assert!(newer(&at("2024-06-01", "6.0.9000.1"), &audio));
    assert!(!newer(&at("2024-04-01", "6.0.9700.1"), &audio));
    assert!(newer(&at("2024-05-01", "6.0.9600.2"), &audio));
    assert!(!newer(&at("2024-05-01", "6.0.9600.1"), &audio));
    assert!(newer(&at("2024-05-01", "beta"), &audio));
    assert!(newer(
        &at("2024-05-01", "6.0.9600.1"),
        &PnpDevice {
            version: String::new(),
            ..audio.clone()
        }
    ));
    let mut code43 = audio.clone();
    code43.problem = Some(43);
    assert!(newer(&at("2024-04-01", "6.0.9600.1"), &code43));
    let mut off = audio.clone();
    off.problem = Some(22);
    assert!(!newer(&at("2024-04-01", "6.0.9600.1"), &off));
    let zero = PnpDevice {
        date: "1601-01-01".into(),
        ..audio.clone()
    };
    assert!(newer(&at("2024-04-01", "1.0"), &zero));
    assert!(newer(&at("1899-12-30", "1.0"), &audio));
    assert!(newer(&at("", "6.0.9600.1"), &audio));
    let mut lost = audio.clone();
    lost.problem = Some(28);
    assert!(newer(&at("2020-01-01", "1.0"), &lost));
    let unknown = PnpDevice {
        date: String::new(),
        ..audio
    };
    assert!(newer(&at("2020-01-01", "1.0"), &unknown));

    let other = update(NV, "NVIDIA - Display - 1", r"PCI\NOPE", "2000-01-01");
    let kept = offered(
        vec![
            at("2024-04-01", "6.0.9700.1"),
            other.clone(),
            at("2024-06-01", "7"),
        ],
        &list,
    );
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0], other);
}
