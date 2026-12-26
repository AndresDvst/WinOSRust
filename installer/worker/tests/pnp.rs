#![cfg(windows)]

use winosrust_worker::windows::pnp_devices;

#[test]
fn present_devices_are_read_with_their_class_and_ids() {
    let found = pnp_devices().expect("devices");
    assert!(!found.is_empty());
    assert!(
        found
            .iter()
            .any(|d| !d.date.is_empty() && !d.version.is_empty()),
        "{found:?}"
    );
    assert!(found.iter().any(|d| !d.hardware.is_empty()));
    assert!(
        found
            .iter()
            .all(|d| d.date.is_empty() || d.date.len() == 10)
    );
}
