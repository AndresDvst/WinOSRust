use winosrust_core::catalog::{Format, Scope, Source};
use winosrust_core::fetch::{Sha256, hex, icon_allowed, redirect_allowed, version};

fn digest(parts: &[&[u8]]) -> String {
    let mut sha = Sha256::default();
    for part in parts {
        sha.update(part);
    }
    hex(&sha.finish())
}

#[test]
fn sha256_matches_the_published_test_vectors() {
    assert_eq!(
        digest(&[b""]),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        digest(&[b"abc"]),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        digest(&[b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"]),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        digest(&[b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"]),
        "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
    );
    let million = vec![b'a'; 1_000_000];
    assert_eq!(
        digest(&[&million]),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn sha256_gives_the_same_digest_however_the_input_is_split() {
    let data: Vec<u8> = (0..300u32).map(|i| (i * 7 % 251) as u8).collect();
    let whole = digest(&[&data]);
    for cut in [1, 55, 56, 63, 64, 65, 128, 299] {
        let (a, b) = data.split_at(cut);
        assert_eq!(digest(&[a, b]), whole, "{cut}");
    }
    let bytes: Vec<&[u8]> = data.chunks(1).collect();
    assert_eq!(digest(&bytes), whole);
}

fn github() -> Source {
    Source::Github {
        url: "https://github.com/a/b/releases/download/v1/a.msi".into(),
        sha256: "0".repeat(64),
        format: Format::Msi,
        exe: None,
        args: vec![],
        scope: Scope::Machine,
    }
}

fn vendor() -> Source {
    Source::Vendor {
        url: "https://us.download.nvidia.com/a/b.exe".into(),
        publisher: "NVIDIA Corporation".into(),
        sha256: None,
        min_version: Some("1.0".into()),
        args: vec![],
        headers: Default::default(),
    }
}

#[test]
fn github_downloads_only_redirect_to_github_hosts() {
    for good in [
        "https://github.com/a/b/releases/download/v1/a.msi",
        "https://objects.githubusercontent.com/github-production-release-asset/1?x=y",
        "https://release-assets.githubusercontent.com/a",
        "https://Objects.GitHubUserContent.com/a",
    ] {
        assert!(redirect_allowed(&github(), good), "{good}");
    }
    for bad in [
        "http://objects.githubusercontent.com/a",
        "https://githubusercontent.com.evil.com/a",
        "https://evilgithubusercontent.com/a",
        "https://githubusercontent.com/a",
        "https://user@objects.githubusercontent.com/a",
        "https://objects.githubusercontent.com:8443/a",
        "https://objects.githubusercontent.com",
        "https://us.download.nvidia.com/a",
        "https://evil.com/?objects.githubusercontent.com/",
        "https://evil.com#.githubusercontent.com/",
        "",
    ] {
        assert!(!redirect_allowed(&github(), bad), "{bad}");
    }
}

#[test]
fn logo_downloads_stay_on_the_logo_hosts() {
    for good in [
        "https://avatars.githubusercontent.com/u/191904",
        "https://Claude.ai/images/claude_app_icon.png",
        "https://raw.githubusercontent.com/a/b/c",
    ] {
        assert!(icon_allowed(good), "{good}");
    }
    for bad in [
        "http://avatars.githubusercontent.com/u/191904",
        "https://objects.githubusercontent.com/a",
        "https://claude.ai.evil.com/a",
        "https://user@claude.ai/a",
        "https://claude.ai",
        "",
    ] {
        assert!(!icon_allowed(bad), "{bad}");
    }
}

#[test]
fn vendor_downloads_stay_on_the_vendor_hosts() {
    assert!(redirect_allowed(
        &vendor(),
        "https://us.download.nvidia.com/x/y.exe"
    ));
    assert!(redirect_allowed(&vendor(), "https://drivers.amd.com/x.exe"));
    for bad in [
        "https://objects.githubusercontent.com/a",
        "https://download.nvidia.com.evil.com/a",
        "http://us.download.nvidia.com/a",
    ] {
        assert!(!redirect_allowed(&vendor(), bad), "{bad}");
    }
    let script = Source::Script {
        url: "https://raw.githubusercontent.com/a/b/0123/install.ps1".into(),
        sha256: "0".repeat(64),
        args: vec![],
    };
    assert!(redirect_allowed(
        &script,
        "https://raw.githubusercontent.com/a/b/0123/install.ps1"
    ));
    for bad in [
        "https://github.com/a/b/raw/0123/install.ps1",
        "https://objects.githubusercontent.com/a",
        "http://raw.githubusercontent.com/a",
        "https://raw.githubusercontent.com.evil.com/a",
        "https://evil.com/raw.githubusercontent.com/a",
    ] {
        assert!(!redirect_allowed(&script, bad), "{bad}");
    }
    assert!(!redirect_allowed(
        &Source::Winget { id: "a.b".into() },
        "https://github.com/a"
    ));
}

#[test]
fn product_versions_of_the_real_vendor_installers_parse() {
    assert_eq!(version("11.0.9.603"), Some(vec![11, 0, 9, 603]));
    assert_eq!(version("26.12.1.0"), Some(vec![26, 12, 1, 0]));
    assert_eq!(version("26.12.1"), Some(vec![26, 12, 1]));
    for bad in ["", "26", " 26.12.1.0", "26.12.1.0 beta", "1, 0, 0, 1"] {
        assert_eq!(version(bad), None, "{bad:?}");
    }
}
