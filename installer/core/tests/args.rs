use winosrust_core::args::{
    Cmd, msiexec, plugin_launcher, powershell, winget_install, winget_list,
};
use winosrust_core::catalog::{Catalog, Format, Source, WinrustComponent};

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

const ROOT: &str = r"C:\Windows";

#[test]
fn winget_installs_exactly_one_id_from_its_source() {
    let winget = Source::Winget {
        id: "Ray-lea.Argus".into(),
    };
    assert_eq!(
        winget_install(&winget),
        Some(Cmd {
            program: "winget.exe".into(),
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
    let cmd = winget_install(&store).expect("msstore");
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
        winget_list(&store),
        Some(Cmd {
            program: "winget.exe".into(),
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
    assert_eq!(winget_install(&github), None);
    assert_eq!(winget_list(&github), None);
}

#[test]
fn msiexec_is_quiet_without_restart_and_logs() {
    assert_eq!(
        msiexec(
            ROOT,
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
            ROOT,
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
    let launcher = r"C:\ProgramData\WinOSRust\work\plugin-launcher.exe";
    let pieces = [WinrustComponent::Topbar, WinrustComponent::RtaskmgrWin32];
    assert_eq!(
        plugin_launcher(launcher, &pieces, true),
        Cmd {
            program: launcher.into(),
            args: strings(&["install", "topbar", "rtaskmgr-win32", "--dry-run", "--json"]),
        }
    );
    assert_eq!(
        plugin_launcher(launcher, &pieces[..1], false).args,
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
        let args = plugin_launcher(launcher, &all, dry_run).args;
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
