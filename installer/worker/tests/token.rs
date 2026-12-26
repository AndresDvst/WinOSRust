#![cfg(windows)]

use winosrust_worker::windows::elevated;

#[test]
fn the_elevation_of_the_current_process_is_readable() {
    elevated().expect("elevation");
}
