#![cfg(windows)]

use std::path::PathBuf;

use winosrust_worker::icon::exe_icon;

#[test]
fn explorer_lends_a_visible_icon() {
    let root = std::env::var_os("SystemRoot").expect("SystemRoot");
    let explorer = PathBuf::from(root).join("explorer.exe");
    let (width, height, rgba) = exe_icon(&explorer, 0, 64).expect("explorer icon");
    assert!(width > 0 && height > 0, "{width}x{height}");
    assert_eq!(rgba.len() as u64, u64::from(width) * u64::from(height) * 4);
    assert!(rgba.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
}
