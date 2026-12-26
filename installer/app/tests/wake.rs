mod common;
mod live_host;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

use slint::{ComponentHandle, Model};
use winosrust_app::{Wizard, ui};

use common::*;
use live_host::*;

#[test]
fn the_session_wakes_the_window_without_the_timer() {
    WAKE.store(true, Ordering::SeqCst);
    let h = harness();
    let host = Arc::new(TestHost::new("wake", vec![]));
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    let mut woken = 0;
    for _ in 0..4000 {
        if wizard.get_screen() != ui::PROGRESS {
            break;
        }
        woken += h.wake();
        thread::sleep(ms(5));
    }
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    assert!(woken > 0);
    assert_eq!(wizard.get_done(), wizard.get_steps().row_count() as i32);
}
