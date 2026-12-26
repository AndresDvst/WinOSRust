mod common;
mod live_host;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use slint::{ComponentHandle, Model};
use winosrust_app::{CardState, DriverScan, Wizard};
use winosrust_core::catalog::Hardware;
use winosrust_core::drivers::{DriverUpdate, Search};
use winosrust_core::hw::{Device, DeviceKind};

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
    assert_eq!(audio.desc, "Audio · 6.0.9600.1");
    assert_eq!(audio.mono, "Re");
    assert_eq!(
        card(wizard.get_vendor_apps(), "intel-dsa").state,
        CardState::Off
    );
    assert_eq!(host.searches.load(Ordering::SeqCst), 1);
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
    wait_for("the search to start", || gate.entered());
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
    assert_eq!(wizard.get_updates().row_count(), 0);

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
    assert_eq!(
        card(wizard.get_vendor_apps(), "intel-dsa").state,
        CardState::Off
    );
}
