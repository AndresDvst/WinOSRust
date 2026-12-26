use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use winosrust_core::catalog::App;
use winosrust_worker::download::{discard, sha256_file};

use crate::live::{Host, Pixels};

pub const DIR: &str = "icons";
const KINDS: [&str; 3] = ["png", "jpg", "svg"];

pub enum Found {
    Pixels(Pixels),
    File(PathBuf),
}

fn kind(bytes: &[u8]) -> Option<&'static str> {
    let text = bytes.trim_ascii_start();
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if text.starts_with(b"<svg") || text.starts_with(b"<?xml") {
        Some("svg")
    } else {
        None
    }
}

fn verified(path: &Path, sha256: &str) -> bool {
    let good = sha256_file(path).is_ok_and(|found| found == sha256);
    if !good {
        discard(path);
    }
    good
}

fn cached(dir: &Path, sha256: &str) -> Option<PathBuf> {
    KINDS
        .iter()
        .map(|k| dir.join(format!("{sha256}.{k}")))
        .find(|p| p.is_file())
        .filter(|p| verified(p, sha256))
}

fn download(host: &dyn Host, dir: &Path, url: &str, sha256: &str) -> Option<PathBuf> {
    fs::create_dir_all(dir).ok()?;
    let part = dir.join(format!("{sha256}.{}.part", std::process::id()));
    let kept = host.fetch_icon(url, &part) && verified(&part, sha256);
    let path = kept
        .then(|| fs::read(&part).ok())
        .flatten()
        .and_then(|bytes| kind(&bytes))
        .map(|k| dir.join(format!("{sha256}.{k}")))
        .filter(|path| fs::rename(&part, path).is_ok());
    discard(&part);
    path
}

pub fn look_up(host: &dyn Host, apps: &[App], tx: &Sender<(String, Found)>) {
    let mut done = Vec::new();
    for (id, pixels) in host.installed_icons(apps) {
        done.push(id.clone());
        let _ = tx.send((id, Found::Pixels(pixels)));
    }
    let dir = host.user_root().join(DIR);
    let mut files: BTreeMap<&str, Option<PathBuf>> = BTreeMap::new();
    for app in apps.iter().filter(|a| !done.contains(&a.id)) {
        let Some(icon) = &app.icon_download else {
            continue;
        };
        let file = files.entry(&icon.sha256).or_insert_with(|| {
            cached(&dir, &icon.sha256).or_else(|| download(host, &dir, &icon.url, &icon.sha256))
        });
        if let Some(path) = file {
            let _ = tx.send((app.id.clone(), Found::File(path.clone())));
        }
    }
}

pub fn image(found: &Found) -> Option<Image> {
    match found {
        Found::Pixels(p) => (p.rgba.len() as u64 == u64::from(p.width) * u64::from(p.height) * 4)
            .then(|| {
                Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    &p.rgba, p.width, p.height,
                ))
            }),
        Found::File(path) => Image::load_from_path(path).ok(),
    }
}
