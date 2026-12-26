use winosrust_core::args::{
    ArgError, Cmd, SystemRoot, WinPath, icacls, msiexec, plugin_launcher, powershell,
    winget_install, winget_list, winget_source_update,
};
use winosrust_core::catalog::{Catalog, Format, Source, WinrustComponent};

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
    let launcher = &WinPath::new(path).expect("launcher");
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
        plugin_launcher(
            &WinPath::new(r"C:\x\plugin-launcher.exe").expect("path"),
            &[],
            false
        ),
        None
    );
    assert_eq!(
        plugin_launcher(
            &WinPath::new(r"C:\x\plugin-launcher.exe").expect("path"),
            &[],
            true
        ),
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
fn icacls_gives_the_worker_folder_to_administrators_and_system() {
    let dir = WinPath::new(r"C:\ProgramData\WinOSRust").expect("dir");
    let program = r"C:\Windows\System32\icacls.exe".to_string();
    assert_eq!(
        icacls(&root(), &dir),
        vec![
            Cmd {
                program: program.clone(),
                args: strings(&[
                    r"C:\ProgramData\WinOSRust",
                    "/setowner",
                    "*S-1-5-32-544",
                    "/Q"
                ]),
            },
            Cmd {
                program,
                args: strings(&[
                    r"C:\ProgramData\WinOSRust",
                    "/inheritance:r",
                    "/grant:r",
                    "*S-1-5-32-544:(OI)(CI)F",
                    "*S-1-5-18:(OI)(CI)F",
                    "*S-1-5-32-545:(OI)(CI)RX",
                    "/Q",
                ]),
            },
        ]
    );
}
