use std::collections::BTreeMap;
use std::time::Duration;

use winosrust_core::args::{
    ArgError, Cmd, DOWNLOAD_CAPS, ICON_CAPS, MAX_DOWNLOAD, SystemRoot, WinPath, curl,
    curl_response, msiexec, plugin_launcher, powershell, reboot, tar_extract, winget_install,
    winget_install_machine, winget_list, winget_source_update,
};
use winosrust_core::catalog::{Catalog, Format, Scope, Source, WinrustComponent};

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

const WINGET: &str = r"C:\Users\a b\AppData\Local\Microsoft\WindowsApps\winget.exe";

fn root() -> SystemRoot {
    SystemRoot::new(r"C:\Windows").expect("root")
}

fn winget_exe() -> WinPath {
    WinPath::new(WINGET).expect("winget")
}

#[test]
fn the_machine_retry_is_the_same_install_for_the_whole_machine() {
    let winget = Source::Winget {
        id: "Fastfetch-cli.Fastfetch".into(),
    };
    let plain = winget_install(&winget_exe(), &winget).expect("install");
    let machine = winget_install_machine(&winget_exe(), &winget).expect("machine");
    assert_eq!(machine.program, plain.program);
    assert_eq!(machine.args[..plain.args.len()], plain.args[..]);
    assert_eq!(
        machine.args[plain.args.len()..],
        strings(&["--scope", "machine"])[..]
    );
}

#[test]
fn winget_installs_exactly_one_id_from_its_source() {
    let winget = Source::Winget {
        id: "Ray-lea.Argus".into(),
    };
    assert_eq!(
        winget_install(&winget_exe(), &winget),
        Some(Cmd {
            program: WINGET.into(),
            args: strings(&[
                "install",
                "--id",
                "Ray-lea.Argus",
                "--exact",
                "--source",
                "winget",
                "--silent",
                "--no-upgrade",
                "--accept-package-agreements",
                "--accept-source-agreements",
                "--disable-interactivity",
            ]),
        })
    );
    let store = Source::Msstore {
        id: "9NQLRJ3HF1C9".into(),
    };
    let cmd = winget_install(&winget_exe(), &store).expect("msstore");
    assert_eq!(
        &cmd.args[..6],
        strings(&[
            "install",
            "--id",
            "9NQLRJ3HF1C9",
            "--exact",
            "--source",
            "msstore"
        ])
    );
    assert_eq!(
        winget_list(&winget_exe(), &store),
        Some(Cmd {
            program: WINGET.into(),
            args: strings(&[
                "list",
                "--id",
                "9NQLRJ3HF1C9",
                "--exact",
                "--source",
                "msstore",
                "--accept-source-agreements",
                "--disable-interactivity",
            ]),
        })
    );
    let github = Source::Github {
        url: "https://github.com/a/b/releases/download/v1/a.msi".into(),
        sha256: "0".repeat(64),
        format: Format::Msi,
        exe: None,
        args: vec![],
        scope: Scope::Machine,
    };
    assert_eq!(winget_install(&winget_exe(), &github), None);
    assert_eq!(winget_list(&winget_exe(), &github), None);
}

#[test]
fn msiexec_is_quiet_without_restart_and_logs() {
    assert_eq!(
        msiexec(
            &root(),
            r"C:\ProgramData\WinOSRust\work\a b.msi",
            r"C:\ProgramData\WinOSRust\runs\1\logs\a.log"
        ),
        Cmd {
            program: r"C:\Windows\System32\msiexec.exe".into(),
            args: strings(&[
                "/i",
                r"C:\ProgramData\WinOSRust\work\a b.msi",
                "/qn",
                "/norestart",
                "/l*v",
                r"C:\ProgramData\WinOSRust\runs\1\logs\a.log",
            ]),
        }
    );
}

#[test]
fn powershell_runs_a_file_with_the_absolute_path() {
    assert_eq!(
        powershell(
            &root(),
            r"C:\ProgramData\WinOSRust\work\checks.ps1",
            &strings(&["-Json"])
        ),
        Cmd {
            program: r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe".into(),
            args: strings(&[
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                r"C:\ProgramData\WinOSRust\work\checks.ps1",
                "-Json",
            ]),
        }
    );
}

#[test]
fn plugin_launcher_installs_pieces_and_never_debloats() {
    let path = r"C:\ProgramData\WinOSRust\work\plugin-launcher.exe";
    let launcher = path;
    let pieces = [WinrustComponent::Topbar, WinrustComponent::RtaskmgrWin32];
    assert_eq!(
        plugin_launcher(launcher, &pieces, true).expect("pieces"),
        Cmd {
            program: path.into(),
            args: strings(&["install", "topbar", "rtaskmgr-win32", "--dry-run", "--json"]),
        }
    );
    assert_eq!(
        plugin_launcher(launcher, &pieces[..1], false)
            .expect("pieces")
            .args,
        strings(&["install", "topbar", "--yes"])
    );
    let cat = Catalog::embedded();
    let all: Vec<WinrustComponent> = cat
        .apps
        .iter()
        .filter_map(|a| match a.source {
            Some(Source::Winrust { component }) => Some(component),
            _ => None,
        })
        .collect();
    assert!(all.len() >= 8);
    for dry_run in [true, false] {
        let args = plugin_launcher(launcher, &all, dry_run)
            .expect("pieces")
            .args;
        assert!(
            args.iter()
                .all(|a| !a.contains("debloat") && !a.contains("purge")),
            "{args:?}"
        );
    }
}

#[test]
fn component_ids_match_the_catalogue_spelling() {
    let cat = Catalog::embedded();
    for app in &cat.apps {
        if let Some(Source::Winrust { component }) = app.source {
            assert_eq!(
                toml::Value::try_from(component).ok(),
                Some(toml::Value::String(component.id().to_owned()))
            );
        }
    }
}

#[test]
fn plugin_launcher_needs_at_least_one_piece() {
    assert_eq!(
        plugin_launcher(r"C:\x\plugin-launcher.exe", &[], false),
        None
    );
    assert_eq!(
        plugin_launcher(r"C:\x\plugin-launcher.exe", &[], true),
        None
    );
}

#[test]
fn windows_paths_must_be_absolute_and_clean() {
    for good in [
        r"C:\Windows",
        r"d:\",
        r"C:\Program Files\WinOSRust\winosrust.exe",
        WINGET,
    ] {
        assert_eq!(
            WinPath::new(good).map(|p| p.as_str().to_owned()),
            Ok(good.to_owned()),
            "{good}"
        );
    }
    for bad in [
        "",
        "Windows",
        r"\Windows",
        r"\\server\share",
        r"C:Windows",
        r"C:\Windows\..\Temp",
        r"C:\..",
        "C:/Windows",
        r"1:\Windows",
        "C:\\Win\"dows",
        "C:\\Win\ndows",
    ] {
        assert_eq!(
            WinPath::new(bad),
            Err(ArgError::NotAbsolute(bad.to_owned())),
            "{bad:?}"
        );
        assert!(SystemRoot::new(bad).is_err(), "{bad:?}");
    }
    assert_eq!(root().as_str(), r"C:\Windows");
    assert_eq!(
        ArgError::NotAbsolute("x".into()).to_string(),
        "\"x\" is not an absolute Windows path"
    );
}

#[test]
fn winget_sources_are_refreshed_without_prompts() {
    assert_eq!(
        winget_source_update(&winget_exe()),
        Cmd {
            program: WINGET.into(),
            args: strings(&["source", "update", "--disable-interactivity"]),
        }
    );
}

#[test]
fn reboot_runs_shutdown_from_system32_at_once() {
    assert_eq!(
        reboot(&root()),
        Cmd {
            program: r"C:\Windows\System32\shutdown.exe".into(),
            args: strings(&["/r", "/t", "0"]),
        }
    );
}

#[test]
fn logos_download_with_their_own_small_caps() {
    let cmd = curl(
        &root(),
        "https://avatars.githubusercontent.com/u/1",
        r"C:\Users\a\AppData\Local\WinOSRust\icons\x.1.part",
        r"C:\Users\a\AppData\Local\WinOSRust\icons\x.1.headers",
        &BTreeMap::new(),
        &ICON_CAPS,
        ICON_CAPS.budget,
    );
    let has = |pair: &[&str]| cmd.args.windows(pair.len()).any(|w| w == pair);
    assert!(has(&["--max-filesize", "2097152"]), "{:?}", cmd.args);
    assert!(has(&["--max-time", "30"]));
    assert!(has(&["--connect-timeout", "10"]));
    assert!(has(&["--proto", "=https"]));
    assert!(!cmd.args.iter().any(|a| a == "--header"));
}

#[test]
fn curl_downloads_one_hop_over_https_without_a_config_file() {
    let headers = BTreeMap::from([("Referer".to_string(), "https://www.amd.com/".to_string())]);
    let cmd = curl(
        &root(),
        "https://github.com/a/b/releases/download/v1/a.msi",
        r"C:\ProgramData\WinOSRust\runs\1\downloads\a.msi",
        r"C:\ProgramData\WinOSRust\runs\1\downloads\a.headers",
        &headers,
        &DOWNLOAD_CAPS,
        Duration::from_secs(600),
    );
    assert_eq!(cmd.program, r"C:\Windows\System32\curl.exe");
    assert_eq!(cmd.args[0], "--disable");
    let has = |pair: &[&str]| cmd.args.windows(pair.len()).any(|w| w == pair);
    assert!(has(&["--proto", "=https"]), "{:?}", cmd.args);
    assert!(has(&["--max-time", "600"]));
    assert!(has(&["--globoff"]));
    assert!(has(&["--max-filesize", &MAX_DOWNLOAD.to_string()]));
    assert!(has(&["--connect-timeout", "30"]));
    assert_eq!(MAX_DOWNLOAD, 2 << 30);
    assert!(has(&["--header", "Referer: https://www.amd.com/"]));
    assert!(has(&[
        "--output",
        r"C:\ProgramData\WinOSRust\runs\1\downloads\a.msi"
    ]));
    assert!(has(&[
        "--dump-header",
        r"C:\ProgramData\WinOSRust\runs\1\downloads\a.headers"
    ]));
    assert!(has(&[
        "--url",
        "https://github.com/a/b/releases/download/v1/a.msi"
    ]));
    assert!(!cmd.args.iter().any(|a| matches!(
        a.as_str(),
        "-L" | "--location" | "--insecure" | "-k" | "--write-out" | "-w"
    )));
}

#[test]
fn the_dumped_headers_give_the_last_status_and_its_location() {
    let long = format!(
        "https://objects.githubusercontent.com/github-production-release-asset/{}",
        "a".repeat(950)
    );
    assert_eq!(
        curl_response(&format!(
            "HTTP/1.1 302 Found\r\nServer: x\r\nLocation: {long}\r\n\r\n"
        )),
        Some((302, Some(long.clone())))
    );
    assert_eq!(
        curl_response("HTTP/1.1 100 Continue\r\n\r\nHTTP/2 200\r\ncontent-type: a\r\n\r\n"),
        Some((200, None))
    );
    assert_eq!(
        curl_response("HTTP/2 301\r\nlocation:   https://github.com/x  \r\n\r\n"),
        Some((301, Some("https://github.com/x".to_string())))
    );
    assert_eq!(curl_response(""), None);
    assert_eq!(curl_response("HTTP/1.1 2x0 OK\r\n"), None);
    assert_eq!(curl_response("garbage\r\n"), None);
}

#[test]
fn tar_extracts_into_one_folder_by_its_absolute_path() {
    assert_eq!(
        tar_extract(
            &root(),
            r"C:\a\b.zip",
            r"C:\Program Files\WinOSRust\apps\x.part"
        ),
        Cmd {
            program: r"C:\Windows\System32\tar.exe".into(),
            args: strings(&[
                "-x",
                "-f",
                r"C:\a\b.zip",
                "-C",
                r"C:\Program Files\WinOSRust\apps\x.part",
            ]),
        }
    );
}
