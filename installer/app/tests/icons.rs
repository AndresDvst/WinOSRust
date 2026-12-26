mod common;
mod live_host;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread;

use slint::{ComponentHandle, Model};
use winosrust_app::choices::icons::{self, DIR, Found};
use winosrust_app::live::Host;
use winosrust_app::{Card, LogoKind, Wizard, ui};
use winosrust_core::catalog::{App, Catalog, Download};
use winosrust_core::fetch::{Sha256, hex};

use common::*;
use live_host::*;

const URL: &str = "https://avatars.githubusercontent.com/u/1";
const CHROME: &str = "https://www.google.com/chrome/test-logo.png";

fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .expect("header")
        .write_image_data(&[10, 20, 30, 255].repeat(4))
        .expect("pixels");
    bytes
}

fn sha(bytes: &[u8]) -> String {
    let mut sha = Sha256::default();
    sha.update(bytes);
    hex(&sha.finish())
}

fn brave(sha256: &str) -> App {
    let mut app = Catalog::embedded()
        .apps
        .into_iter()
        .find(|a| a.id == "brave")
        .expect("brave");
    app.icon_download = Some(Download {
        url: URL.into(),
        sha256: sha256.into(),
    });
    app
}

fn look_up(host: &TestHost, app: &App) -> Vec<(String, Found)> {
    let (tx, rx) = mpsc::channel();
    icons::look_up(host, std::slice::from_ref(app), &tx);
    drop(tx);
    rx.iter().collect()
}

fn cache(host: &TestHost) -> PathBuf {
    host.user_root().join(DIR)
}

fn files(host: &TestHost) -> Vec<String> {
    fs::read_dir(cache(host))
        .map(|dir| {
            dir.map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn file(found: &[(String, Found)]) -> PathBuf {
    match found {
        [(id, Found::File(path))] if id == "brave" => path.clone(),
        _ => panic!("expected one cached file for brave"),
    }
}

#[test]
fn a_cached_logo_is_used_without_downloading() {
    let host = TestHost::new("icon-cached", vec![]);
    let bytes = png();
    let sha = sha(&bytes);
    fs::create_dir_all(cache(&host)).expect("cache");
    let cached = cache(&host).join(format!("{sha}.png"));
    fs::write(&cached, &bytes).expect("cached logo");

    let found = look_up(&host, &brave(&sha));
    assert_eq!(file(&found), cached);
    assert!(host.fetched.lock().expect("fetched").is_empty());
    let image = icons::image(&found[0].1).expect("decodes");
    assert_eq!((image.size().width, image.size().height), (2, 2));
}

#[test]
fn a_missing_logo_is_downloaded_once_and_kept() {
    let host = TestHost::new("icon-download", vec![]);
    let bytes = png();
    let sha = sha(&bytes);
    host.served
        .lock()
        .expect("served")
        .insert(URL.into(), bytes.clone());

    let found = look_up(&host, &brave(&sha));
    assert_eq!(file(&found), cache(&host).join(format!("{sha}.png")));
    assert_eq!(fs::read(file(&found)).expect("kept"), bytes);
    assert_eq!(files(&host), [format!("{sha}.png")]);

    host.served.lock().expect("served").clear();
    let again = look_up(&host, &brave(&sha));
    assert_eq!(file(&again), file(&found));
    assert_eq!(*host.fetched.lock().expect("fetched"), [URL]);
}

#[test]
fn a_logo_with_another_hash_is_not_kept() {
    let host = TestHost::new("icon-mismatch", vec![]);
    let mut bytes = png();
    let sha = sha(&bytes);
    bytes.push(0);
    host.served
        .lock()
        .expect("served")
        .insert(URL.into(), bytes);

    assert!(look_up(&host, &brave(&sha)).is_empty());
    assert!(files(&host).is_empty(), "{:?}", files(&host));
}

#[test]
fn a_changed_cached_logo_is_dropped() {
    let host = TestHost::new("icon-stale", vec![]);
    let bytes = png();
    let sha = sha(&bytes);
    fs::create_dir_all(cache(&host)).expect("cache");
    fs::write(cache(&host).join(format!("{sha}.png")), b"not a logo").expect("stale");

    assert!(look_up(&host, &brave(&sha)).is_empty());
    assert!(files(&host).is_empty(), "{:?}", files(&host));
}

#[test]
fn offline_leaves_the_monogram_and_tries_a_shared_logo_once() {
    let host = TestHost::new("icon-offline", vec![]);
    let sha = sha(&png());
    let twin = App {
        id: "brave-twin".into(),
        ..brave(&sha)
    };
    let (tx, rx) = mpsc::channel();
    icons::look_up(&host, &[brave(&sha), twin], &tx);
    drop(tx);
    assert_eq!(rx.iter().count(), 0);
    assert_eq!(*host.fetched.lock().expect("fetched"), [URL]);
    assert!(files(&host).is_empty(), "{:?}", files(&host));
}

#[test]
fn the_download_goes_to_a_temp_name_of_this_process() {
    let host = TestHost::new("icon-part", vec![]);
    let bytes = png();
    let sha = sha(&bytes);
    let other = cache(&host).join(format!("{sha}.part"));
    fs::create_dir_all(cache(&host)).expect("cache");
    fs::write(&other, b"another window").expect("other part");
    host.served
        .lock()
        .expect("served")
        .insert(URL.into(), bytes.clone());

    let found = look_up(&host, &brave(&sha));
    assert_eq!(fs::read(file(&found)).expect("kept"), bytes);
    assert_eq!(fs::read(&other).expect("untouched"), b"another window");
    let mut names = files(&host);
    names.sort();
    assert_eq!(names, [format!("{sha}.part"), format!("{sha}.png")]);
}

#[test]
fn pinned_svg_and_png_logos_decode_through_the_same_path() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for (name, kind, size) in [("logo.svg", "svg", (24, 16)), ("logo.png", "png", (4, 4))] {
        let host = TestHost::new(&format!("icon-decode-{kind}"), vec![]);
        let bytes = fs::read(fixtures.join(name)).expect(name);
        let sha = sha(&bytes);
        host.served
            .lock()
            .expect("served")
            .insert(URL.into(), bytes);

        let found = look_up(&host, &brave(&sha));
        assert_eq!(file(&found), cache(&host).join(format!("{sha}.{kind}")));
        let image = icons::image(&found[0].1).expect(name);
        assert_eq!((image.size().width, image.size().height), size, "{name}");
    }
}

fn personal(wizard: &Wizard, id: &str) -> Card {
    wizard
        .get_personal()
        .iter()
        .flat_map(|s| s.cards.iter().collect::<Vec<_>>())
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("{id}"))
}

fn pin(host: &mut TestHost, id: &str, url: &str, bytes: Vec<u8>) {
    let app = host.catalog.apps.iter_mut().find(|a| a.id == id).expect(id);
    app.icon_download = Some(Download {
        url: url.into(),
        sha256: sha(&bytes),
    });
    host.served
        .lock()
        .expect("served")
        .insert(url.into(), bytes);
}

fn fetched(host: &TestHost, url: &str) -> usize {
    host.fetched
        .lock()
        .expect("fetched")
        .iter()
        .filter(|u| *u == url)
        .count()
}

#[test]
fn installed_icons_and_downloaded_logos_replace_the_monograms() {
    let h = harness();
    let mut host = TestHost::new("icon-installed", vec![]);
    host.installed
        .lock()
        .expect("installed")
        .push("brave".into());
    pin(&mut host, "chrome", CHROME, png());
    let brave_url = host
        .catalog
        .apps
        .iter()
        .find(|a| a.id == "brave")
        .and_then(|a| a.icon_download.clone())
        .expect("brave logo")
        .url;
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    h.advance(ui::ICON_POLL);
    assert!(host.fetched.lock().expect("fetched").is_empty());

    wizard.invoke_go_to(ui::PERSONAL);
    h.render();
    assert_eq!(personal(&wizard, "brave").logo, LogoKind::Mono);
    assert_eq!(personal(&wizard, "chrome").logo, LogoKind::Mono);
    assert_eq!(personal(&wizard, "vivaldi").logo, LogoKind::Image);
    wait_for("the brave icon and the chrome logo", || {
        h.advance(ui::ICON_POLL);
        personal(&wizard, "brave").logo == LogoKind::Image
            && personal(&wizard, "chrome").logo == LogoKind::Image
    });
    for id in ["brave", "chrome"] {
        let icon = personal(&wizard, id).icon;
        assert_eq!((icon.size().width, icon.size().height), (2, 2), "{id}");
    }
    assert_eq!(fetched(&host, CHROME), 1);
    assert_eq!(fetched(&host, &brave_url), 0);
}

#[test]
fn logos_are_looked_up_once_per_session() {
    let h = harness();
    let host = Arc::new(TestHost::new("icon-once", vec![]));
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    let git = host
        .catalog
        .apps
        .iter()
        .find(|a| a.id == "git")
        .and_then(|a| a.icon_download.clone())
        .expect("git logo")
        .url;
    wizard.invoke_go_to(ui::PERSONAL);
    wait_for("the failed git logo", || {
        h.advance(ui::ICON_POLL);
        fetched(&host, &git) == 1
    });
    for screen in [
        ui::PREVIEW,
        ui::PERSONAL,
        ui::QUESTIONS,
        ui::PERSONAL,
        ui::PREVIEW,
    ] {
        wizard.invoke_go_to(screen);
        h.advance(ui::ICON_POLL);
    }
    thread::sleep(ms(100));
    h.advance(ui::ICON_POLL);
    assert_eq!(host.icon_lookups.load(Ordering::SeqCst), 1);
    assert_eq!(fetched(&host, &git), 1);
}

#[test]
fn an_elevated_window_keeps_bundled_logos_and_monograms_only() {
    let h = harness();
    let host = TestHost {
        elevated: true,
        ..TestHost::new("icon-elevated", vec![])
    };
    host.installed
        .lock()
        .expect("installed")
        .push("brave".into());
    let host = Arc::new(host);
    let app = open(&h, &host, quiet());
    let wizard = app.global::<Wizard>();
    for screen in [ui::PERSONAL, ui::PREVIEW, ui::PERSONAL] {
        wizard.invoke_go_to(screen);
        h.advance(ui::ICON_POLL);
    }
    thread::sleep(ms(100));
    h.advance(ui::ICON_POLL);
    assert_eq!(host.icon_lookups.load(Ordering::SeqCst), 0);
    assert!(host.fetched.lock().expect("fetched").is_empty());
    assert!(!cache(&host).exists());
    assert_eq!(personal(&wizard, "brave").logo, LogoKind::Mono);
    assert_eq!(personal(&wizard, "vivaldi").logo, LogoKind::Image);
}

#[test]
fn a_logo_that_arrives_during_the_run_reaches_its_progress_row() {
    let h = harness();
    let gate = Gate::new();
    let host = TestHost {
        icon_gate: Some(gate.clone()),
        ..TestHost::new("icon-late", vec![])
    };
    host.installed
        .lock()
        .expect("installed")
        .push("brave".into());
    let host = Arc::new(host);
    let app = install(&h, &host);
    let wizard = app.global::<Wizard>();
    gate.wait_entered();
    let row = || {
        wizard
            .get_steps()
            .iter()
            .find(|s| s.item == "brave")
            .expect("brave row")
    };
    assert_eq!(row().logo, LogoKind::Mono);

    gate.open();
    wait_for("the late brave icon", || {
        h.advance(ui::ICON_POLL);
        row().logo == LogoKind::Image
    });
    assert_eq!((row().icon.size().width, row().icon.size().height), (2, 2));
    finish(&h, &host, &wizard);
    assert_eq!(row().logo, LogoKind::Image);
}
