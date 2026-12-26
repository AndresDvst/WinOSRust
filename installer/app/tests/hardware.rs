mod common;
mod live_host;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use slint::{ComponentHandle, Model};
use winosrust_app::choices::{ALL_DRIVERS, SEARCH_CRASHED};
use winosrust_app::live::ELEVATED;
use winosrust_app::{CardState, DriverScan, Wizard, ui};
use winosrust_core::catalog::Hardware;
use winosrust_core::drivers::{BY_HAND, DriverUpdate, FIRMWARE, Search};
use winosrust_core::hw::{Device, DeviceKind, PnpDevice};
use winosrust_core::run::StepStatus;
use winosrust_worker::exec::Outcome;

use common::*;
use live_host::*;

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

fn amd() -> Vec<Device> {
    vec![
        Device {
            kind: DeviceKind::Gpu,
            name: "AMD Radeon RX 7800 XT".into(),
            vendor: Some(Hardware::Amd),
        },
        Device {
            kind: DeviceKind::Cpu,
            name: "AMD Ryzen 7 7800X3D".into(),
            vendor: None,
        },
    ]
}

#[test]
fn the_drivers_screen_shows_the_hardware_and_updates_the_host_found() {
    let h = harness();
    let host = TestHost::new("hw-amd", vec![]);
    *host.devices.lock().expect("devices") = amd();
    *host.search.lock().expect("search") =
        Search::Found(vec![update(RT, "Realtek - MEDIA - 6.0.9600.1", "MEDIA")]);
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(4);
    h.render();

    let hardware: Vec<(String, String, String)> = wizard
        .get_hardware()
        .iter()
        .map(|hw| {
            (
                hw.kind.to_string(),
                hw.name.to_string(),
                hw.mono.to_string(),
            )
        })
        .collect();
    assert_eq!(
        hardware,
        [
            ("gpu".into(), "AMD Radeon RX 7800 XT".into(), "Am".into()),
            ("cpu".into(), "AMD Ryzen 7 7800X3D".into(), "Am".into()),
        ]
    );
    assert_eq!(wizard.get_driver_scan(), DriverScan::Found);
    let audio = card(wizard.get_updates(), RT);
    assert!(audio.checked);
    assert_eq!(audio.name, "Realtek · MEDIA");
    assert_eq!(audio.desc, "Nuevo: 6.0.9600.1 · Realtek");
    assert_eq!(audio.mono, "Re");
    assert_eq!(ids(wizard.get_vendor_apps()), ["amd-software"]);
    assert_eq!(host.searches.load(Ordering::SeqCst), 1);
}

#[test]
fn a_driver_windows_update_installs_only_by_hand_is_shown_and_never_ticked() {
    let h = harness();
    let host = TestHost::new("hw-manual", vec![]);
    *host.search.lock().expect("search") = Search::Found(vec![
        update(RT, "Realtek - MEDIA - 6.0.9600.1", "MEDIA"),
        DriverUpdate {
            manual: "input".into(),
            ..update(NV, "TP-LINK - Android Bootloader Interface - 1.0", "")
        },
    ]);
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(4);
    h.render();
    assert_eq!(ids(wizard.get_updates()), [RT]);
    let cards = wizard
        .get_driver_groups()
        .iter()
        .flat_map(|g| g.cards.iter().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let manual = cards
        .iter()
        .find(|c| c.id == NV)
        .expect("the by-hand driver is listed");
    assert_eq!(manual.reason, BY_HAND);
    assert_eq!(manual.state, CardState::Off);
    assert!(!manual.checked);
    wizard.invoke_driver_toggled(NV.into());
    let still = wizard
        .get_driver_groups()
        .iter()
        .flat_map(|g| g.cards.iter().collect::<Vec<_>>())
        .find(|c| c.id == NV)
        .expect("still listed");
    assert!(!still.checked);
    assert_eq!(
        wizard.get_driver_status(),
        "Búsqueda hecha: 1 driver disponible"
    );
}

#[test]
fn intel_hardware_turns_on_the_intel_assistant() {
    let h = harness();
    let host = Arc::new(TestHost::new("hw-intel", vec![]));
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(
        card(wizard.get_vendor_apps(), "intel-dsa").state,
        CardState::On
    );
}

#[test]
fn the_screen_says_searching_until_the_search_ends() {
    let h = harness();
    let gate = Gate::new();
    let mut host = TestHost::new("hw-wait", vec![]);
    host.search_gate = Some(gate.clone());
    *host.search.lock().expect("search") = Search::Found(vec![update(
        NV,
        "NVIDIA - Display - 32.0.15.6094",
        "Display",
    )]);
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(4);
    h.render();
    assert_eq!(wizard.get_driver_scan(), DriverScan::Searching);
    assert_eq!(wizard.get_updates().row_count(), 0);
    gate.wait_entered();
    wizard.invoke_rescan();
    gate.open();
    searched(&h, &wizard);
    assert_eq!(wizard.get_driver_scan(), DriverScan::Found);
    assert!(card(wizard.get_updates(), NV).checked);
    assert_eq!(host.searches.load(Ordering::SeqCst), 1);
}

#[test]
fn a_search_that_needs_admin_or_fails_says_so() {
    let h = harness();
    let host = TestHost::new("hw-admin", vec![]);
    *host.search.lock().expect("search") = Search::NeedsAdmin;
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_driver_scan(), DriverScan::Later);
    assert_eq!(ids(wizard.get_updates()), [ALL_DRIVERS]);

    *host.search.lock().expect("search") = Search::Failed("0x8024402c sin red".into());
    wizard.invoke_rescan();
    searched(&h, &wizard);
    assert_eq!(wizard.get_driver_scan(), DriverScan::Failed);
    assert_eq!(wizard.get_driver_error(), "0x8024402c sin red");
    wizard.invoke_go_to(4);
    h.render();
}

#[test]
fn a_rescan_searches_again_and_keeps_what_was_unchecked() {
    let h = harness();
    let host = TestHost::new("hw-rescan", vec![]);
    *host.search.lock().expect("search") = Search::Found(vec![
        update(NV, "NVIDIA - Display - 32.0.15.6094", "Display"),
        update(RT, "Realtek - MEDIA - 6.0.9600.1", "MEDIA"),
    ]);
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_driver_toggled(RT.into());
    *host.devices.lock().expect("devices") = amd();
    wizard.invoke_rescan();
    assert_eq!(wizard.get_driver_scan(), DriverScan::Searching);
    searched(&h, &wizard);
    assert_eq!(host.searches.load(Ordering::SeqCst), 2);
    assert!(card(wizard.get_updates(), NV).checked);
    assert!(!card(wizard.get_updates(), RT).checked);
    assert_eq!(wizard.get_hardware().row_count(), 2);
    assert_eq!(ids(wizard.get_vendor_apps()), ["amd-software"]);
}

fn device(name: &str, class: &str, id: &str, problem: Option<u32>, date: &str) -> PnpDevice {
    PnpDevice {
        name: name.into(),
        class: class.into(),
        hardware: vec![id.into()],
        problem,
        date: date.into(),
        version: "1.0".into(),
        ..PnpDevice::default()
    }
}

fn found_on(id: &str, title: &str, hwid: &str, date: &str) -> DriverUpdate {
    DriverUpdate {
        hwid: hwid.into(),
        date: date.into(),
        ..update(id, title, title.split(" - ").nth(1).unwrap_or_default())
    }
}

#[test]
fn drivers_are_grouped_by_device_and_only_what_needs_something_shows() {
    let h = harness();
    let host = TestHost::new("hw-groups", vec![]);
    *host.pnp.lock().expect("pnp") = vec![
        device(
            "Realtek High Definition Audio",
            "MEDIA",
            r"HDAUDIO\FUNC_01&VEN_10EC",
            None,
            "2023-01-01",
        ),
        device(
            "RTX 3060",
            "Display",
            r"PCI\VEN_10DE&DEV_2504",
            None,
            "2024-06-01",
        ),
        device("Controladora PCI", "", r"PCI\VEN_1B21", Some(28), ""),
        device("Wi-Fi", "Net", r"PCI\VEN_14E4", Some(22), ""),
        device("Teclado", "Keyboard", r"HID\VID_1", None, "2020-01-01"),
    ];
    let fw = "f1f2f3f4-0000-4000-8000-000000000001";
    *host.search.lock().expect("search") = Search::Found(vec![
        found_on(
            RT,
            "Realtek - MEDIA - 6.0.9600.1",
            r"hdaudio\func_01&ven_10ec",
            "2024-01-01",
        ),
        found_on(
            NV,
            "NVIDIA - Display - 31.0.1",
            r"PCI\VEN_10DE&DEV_2504",
            "2024-01-01",
        ),
        found_on(fw, "Dell - Firmware - 1.2.0", "", "2024-01-01"),
    ]);
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(4);
    h.render();

    let groups: Vec<(String, Vec<String>)> = wizard
        .get_driver_groups()
        .iter()
        .map(|g| (g.title.to_string(), ids(g.cards)))
        .collect();
    assert_eq!(
        groups,
        [
            ("Sonido".to_owned(), vec![RT.to_owned()]),
            ("Otros".to_owned(), vec![fw.to_owned(), "dev:2".to_owned()]),
        ]
    );
    assert_eq!(ids(wizard.get_updates()), [RT, fw]);
    assert_eq!(
        wizard.get_driver_status(),
        "Búsqueda hecha: 2 drivers disponibles"
    );
    let audio = card(wizard.get_updates(), RT);
    assert_eq!(audio.name, "Realtek High Definition Audio");
    assert!(audio.checked);
    let firmware = card(wizard.get_updates(), fw);
    assert!(!firmware.checked);
    assert!(firmware.warn);
    assert_eq!(firmware.desc, FIRMWARE);

    let groups = wizard.get_driver_groups();
    let info = card(groups.row_data(1).expect("otros").cards, "dev:2");
    assert_eq!(info.state, CardState::Off);
    assert!(!info.checked);
    assert_eq!(
        info.reason.replace('\u{200b}', ""),
        r"Windows Update no tiene driver (código 28) · PCI\VEN_1B21"
    );
    wizard.invoke_driver_toggled("dev:2".into());
    wizard.invoke_driver_toggled("c0ffee00-0000-0000-0000-000000000000".into());
    assert!(!card(groups.row_data(1).expect("otros").cards, "dev:2").checked);
    wizard.invoke_go_to(ui::PREVIEW);
    let names: Vec<String> = wizard
        .get_phases()
        .iter()
        .flat_map(|p| p.rows.iter().collect::<Vec<_>>())
        .filter(|s| s.id == "drivers")
        .map(|s| s.name.to_string())
        .collect();
    assert_eq!(names, ["Realtek · MEDIA"]);

    wizard.invoke_driver_toggled(fw.into());
    assert!(card(wizard.get_updates(), fw).checked);
    *host.search.lock().expect("search") = Search::Found(vec![]);
    wizard.invoke_rescan();
    searched(&h, &wizard);
    let groups: Vec<String> = wizard
        .get_driver_groups()
        .iter()
        .map(|g| g.title.to_string())
        .collect();
    assert_eq!(groups, ["Otros"]);
    assert_eq!(
        wizard.get_driver_status(),
        "Búsqueda hecha: sin drivers nuevos"
    );
    host.pnp.lock().expect("pnp").truncate(2);
    wizard.invoke_rescan();
    searched(&h, &wizard);
    assert_eq!(wizard.get_driver_groups().row_count(), 0);
    assert_eq!(wizard.get_driver_status(), "Búsqueda hecha: todo al día");
    wizard.invoke_go_to(4);
    h.render();
}

fn step_ids(wizard: &Wizard) -> Vec<String> {
    wizard
        .get_phases()
        .iter()
        .flat_map(|p| p.rows.iter().map(|s| s.id.to_string()).collect::<Vec<_>>())
        .collect()
}

fn host_with(name: &str, search: Search) -> TestHost {
    let host = TestHost::new(name, vec![]);
    *host.search.lock().expect("search") = search;
    host
}

#[test]
fn without_a_search_one_checkbox_installs_whatever_windows_update_offers() {
    let h = harness();
    let host = Arc::new(host_with("hw-all", Search::NeedsAdmin));
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    let all = card(wizard.get_updates(), ALL_DRIVERS);
    assert!(all.checked);
    assert_eq!(all.name, "Instalar los drivers que ofrezca Windows Update");
    assert_eq!(
        all.desc,
        "Se buscan con permiso de administrador. Sin firmware ni BIOS."
    );
    assert_eq!(wizard.get_driver_status(), "Se buscarán al instalar");
    wizard.invoke_go_to(ui::PREVIEW);
    assert!(step_ids(&wizard).contains(&"drivers".to_owned()));
    wizard.invoke_driver_toggled(ALL_DRIVERS.into());
    assert!(!card(wizard.get_updates(), ALL_DRIVERS).checked);
    wizard.invoke_go_to(ui::PREVIEW);
    assert!(!step_ids(&wizard).contains(&"drivers".to_owned()));
}

#[test]
fn an_elevated_window_never_searches() {
    let h = harness();
    let mut host = TestHost::new("hw-elevated", vec![]);
    host.elevated = true;
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_driver_scan(), DriverScan::Failed);
    assert_eq!(wizard.get_driver_error(), ELEVATED);
    assert!(!wizard.get_can_rescan());
    wizard.invoke_rescan();
    h.advance(ui::DRIVER_POLL);
    assert_eq!(host.searches.load(Ordering::SeqCst), 0);
    assert_eq!(wizard.get_driver_scan(), DriverScan::Failed);
}

#[test]
fn a_failed_rescan_keeps_the_picks_and_new_drivers_arrive_checked() {
    let h = harness();
    let both = vec![
        update(NV, "NVIDIA - Display - 32.0.15.6094", "Display"),
        update(RT, "Realtek - MEDIA - 6.0.9600.1", "MEDIA"),
    ];
    let host = Arc::new(host_with("hw-keep", Search::Found(both.clone())));
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert!(wizard.get_can_rescan());
    wizard.invoke_driver_toggled(RT.into());

    *host.search.lock().expect("search") = Search::Failed("sin red".into());
    wizard.invoke_rescan();
    searched(&h, &wizard);
    assert_eq!(wizard.get_driver_scan(), DriverScan::Failed);
    assert!(card(wizard.get_updates(), NV).checked);
    assert!(!card(wizard.get_updates(), RT).checked);

    let new = "c0ffee00-0000-0000-0000-000000000000";
    let mut three = both;
    three.push(update(new, "Intel - System - 10.1.19.5", "System"));
    *host.search.lock().expect("search") = Search::Found(three);
    wizard.invoke_rescan();
    searched(&h, &wizard);
    assert!(card(wizard.get_updates(), NV).checked);
    assert!(!card(wizard.get_updates(), RT).checked);
    assert!(card(wizard.get_updates(), new).checked);
}

#[test]
fn a_first_search_that_fails_still_checks_everything_found_later() {
    let h = harness();
    let host = Arc::new(host_with("hw-later", Search::Failed("sin red".into())));
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_updates().row_count(), 0);
    *host.search.lock().expect("search") = Search::Found(vec![update(
        NV,
        "NVIDIA - Display - 32.0.15.6094",
        "Display",
    )]);
    wizard.invoke_rescan();
    searched(&h, &wizard);
    assert!(card(wizard.get_updates(), NV).checked);
}

#[test]
fn without_a_successful_search_devices_with_no_driver_still_show() {
    let h = harness();
    let offline = host_with("hw-offline", Search::Failed("sin red".into()));
    let admin = host_with("hw-admin-local", Search::NeedsAdmin);
    let mut elevated = TestHost::new("hw-elevated-local", vec![]);
    elevated.elevated = true;
    for (host, scan) in [
        (offline, DriverScan::Failed),
        (admin, DriverScan::Later),
        (elevated, DriverScan::Failed),
    ] {
        *host.pnp.lock().expect("pnp") = vec![
            device("Ethernet", "Net", r"PCI\VEN_8086&DEV_15F3", Some(28), ""),
            device("Teclado", "Keyboard", r"HID\VID_1", None, "2020-01-01"),
        ];
        let host = Arc::new(host);
        let app = open(&h, &host, quiet());
        let wizard = app.global::<Wizard>();
        assert_eq!(wizard.get_driver_scan(), scan);
        let groups = wizard.get_driver_groups();
        assert_eq!(groups.row_count(), 1);
        let info = card(groups.row_data(0).expect("red").cards, "dev:0");
        assert_eq!(info.state, CardState::Off);
        assert_eq!(
            info.reason.replace('\u{200b}', ""),
            r"Sin driver (código 28) · PCI\VEN_8086&DEV_15F3"
        );
        let all: Vec<String> = ids(wizard.get_updates());
        if scan == DriverScan::Later {
            assert_eq!(all, [ALL_DRIVERS]);
        } else {
            assert!(all.is_empty());
        }
        wizard.invoke_go_to(4);
        h.render();
    }
}

#[test]
fn a_search_thread_that_dies_says_so() {
    let h = harness();
    let host = TestHost::new("hw-crash", vec![]);
    host.search_panics.store(true, Ordering::SeqCst);
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_driver_scan(), DriverScan::Failed);
    assert_eq!(wizard.get_driver_error(), SEARCH_CRASHED);
}

#[test]
fn a_hardware_read_error_is_shown() {
    let h = harness();
    let host = TestHost::new("hw-error", vec![]);
    *host.hardware_error.lock().expect("error") = Some("No se pudo leer el hardware: 5".into());
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    assert_eq!(
        wizard.get_hardware_error(),
        "No se pudo leer el hardware: 5"
    );
    wizard.invoke_go_to(4);
    h.render();
}

#[test]
fn install_waits_for_the_search_and_the_preview_follows_it() {
    let h = harness();
    let gate = Gate::new();
    let mut host = host_with(
        "hw-preview",
        Search::Found(vec![update(
            NV,
            "NVIDIA - Display - 32.0.15.6094",
            "Display",
        )]),
    );
    host.search_gate = Some(gate.clone());
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(ui::PREVIEW);
    h.render();
    assert!(!step_ids(&wizard).contains(&"drivers".to_owned()));
    wizard.invoke_install();
    assert_eq!(wizard.get_screen(), ui::PREVIEW);
    assert_eq!(host.launched(), 0);
    assert!(
        wizard.get_note().contains("Buscando drivers"),
        "{}",
        wizard.get_note()
    );
    gate.open();
    searched(&h, &wizard);
    assert!(step_ids(&wizard).contains(&"drivers".to_owned()));
    wizard.invoke_install();
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
}

#[test]
fn the_summary_says_which_drivers_went_in() {
    let h = harness();
    let worker = Fake::new().on(
        "drivers",
        Outcome {
            tail: vec!["Instalados: NVIDIA - Display - 32.0.15.6094.".into()],
            ..Outcome::new(StepStatus::Ok)
        },
    );
    let host = Arc::new(TestHost::new("hw-summary", vec![worker]));
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    finish(&h, &host, &wizard);
    let row = wizard
        .get_steps()
        .iter()
        .find(|s| s.id == "drivers")
        .expect("drivers row");
    assert_eq!(row.detail, "Instalados: NVIDIA - Display - 32.0.15.6094.");
}
