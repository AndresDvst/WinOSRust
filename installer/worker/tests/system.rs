use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot, WinPath};
use winosrust_core::catalog::Catalog;
use winosrust_core::plan::{Process, Step, StepAction};
use winosrust_core::run::StepStatus;
use winosrust_core::winget_codes::codes;
use winosrust_worker::exec::{Attempt, Executor};
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::system::{System, pick_winget, winget_in};

const WINGET: &str = r"C:\Program Files\WindowsApps\Microsoft.DesktopAppInstaller_1.25.390.0_x64__8wekyb3d8bbwe\winget.exe";

#[derive(Default)]
struct Script {
    results: VecDeque<io::Result<CmdResult>>,
    seen: Vec<(Cmd, Duration)>,
}

impl Runner for Script {
    fn run(&mut self, cmd: &Cmd, timeout: Duration) -> io::Result<CmdResult> {
        self.seen.push((cmd.clone(), timeout));
        self.results.pop_front().unwrap_or_else(|| Ok(done(0)))
    }
}

fn done(code: i32) -> CmdResult {
    CmdResult {
        code: Some(code),
        tail: vec![format!("exit {code}")],
        timed_out: false,
    }
}

fn code_of(symbol: &str) -> i32 {
    codes()
        .into_iter()
        .find(|c| c.symbol == Some(symbol))
        .expect(symbol)
        .code
}

fn system(results: Vec<io::Result<CmdResult>>) -> System<Script> {
    System::new(
        Catalog::embedded(),
        Some(WinPath::new(WINGET).expect("winget")),
        SystemRoot::new(r"C:\Windows").expect("root"),
        Script {
            results: results.into(),
            seen: vec![],
        },
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("no-machine"),
    )
}

fn fresh() -> Attempt {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("attempts");
    fs::create_dir_all(&dir).expect("attempts dir");
    let file = dir.join(format!(
        "{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_file(&file);
    Attempt::new(file, "install:argus")
}

fn install(id: &str) -> Step {
    Step {
        id: format!("install:{id}"),
        phase: 6,
        process: Process::Worker,
        action: StepAction::Install(id.into()),
        deps: vec![],
    }
}

fn verbs(s: &System<Script>) -> Vec<String> {
    s.runner
        .seen
        .iter()
        .map(|(c, _)| c.args[..2].join(" "))
        .collect()
}

#[test]
fn an_app_winget_already_lists_is_left_alone() {
    let mut s = system(vec![Ok(done(0)), Ok(done(0))]);
    let out = s.run("r1", &install("argus"), &fresh());
    assert_eq!(out.status, StepStatus::AlreadyDone);
    assert_eq!(verbs(&s), ["source update", "list --id"]);
    assert!(s.runner.seen.iter().all(|(c, _)| c.program == WINGET));
}

#[test]
fn winget_exit_codes_become_step_statuses() {
    let missing = code_of("APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND");
    let reboot = code_of("APPINSTALLER_CLI_ERROR_INSTALL_REBOOT_REQUIRED_TO_FINISH");
    let already = code_of("APPINSTALLER_CLI_ERROR_PACKAGE_ALREADY_INSTALLED");
    let hash = code_of("APPINSTALLER_CLI_ERROR_INSTALLER_HASH_MISMATCH");
    for (code, status) in [
        (0, StepStatus::Ok),
        (reboot, StepStatus::RebootNeeded),
        (already, StepStatus::AlreadyDone),
        (hash, StepStatus::Failed),
    ] {
        let mut s = system(vec![Ok(done(0)), Ok(done(missing)), Ok(done(code))]);
        let out = s.run("r1", &install("argus"), &fresh());
        assert_eq!(out.status, status, "{code:#x}");
        assert_eq!(out.code, Some(i64::from(code)));
        assert_eq!(verbs(&s), ["source update", "list --id", "install --id"]);
        if status == StepStatus::Failed {
            assert!(
                out.tail.iter().any(|l| l.contains("hash")),
                "{:?}",
                out.tail
            );
        }
    }
}

#[test]
fn a_user_scope_refusal_from_the_admin_side_retries_once_for_the_whole_machine() {
    let missing = code_of("APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND");
    let refused = code_of("APPINSTALLER_CLI_ERROR_ADMIN_CONTEXT_ACTION_PROHIBITED");
    assert_eq!(refused, 0x8A15007D_u32 as i32);
    let scopes = |s: &System<Script>| -> Vec<bool> {
        s.runner
            .seen
            .iter()
            .filter(|(c, _)| c.args[0] == "install")
            .map(|(c, _)| {
                c.args
                    .ends_with(&["--scope".to_owned(), "machine".to_owned()])
            })
            .collect()
    };
    let mut s = system(vec![
        Ok(done(0)),
        Ok(done(missing)),
        Ok(done(refused)),
        Ok(done(0)),
    ]);
    let out = s.run("r1", &install("argus"), &fresh());
    assert_eq!((out.status, out.code), (StepStatus::Ok, Some(0)));
    assert_eq!(scopes(&s), [false, true]);

    let mut s = system(vec![
        Ok(done(0)),
        Ok(done(missing)),
        Ok(done(refused)),
        Ok(done(refused)),
    ]);
    let out = s.run("r1", &install("argus"), &fresh());
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(scopes(&s), [false, true]);
    let note = "Winget no deja instalarlo solo para tu usuario desde administrador; se reintentó para todo el equipo.";
    let exit = format!("exit {refused}");
    assert_eq!(out.tail[..3], [exit.as_str(), note, exit.as_str()]);

    let mut s = system(vec![
        Ok(done(0)),
        Ok(done(missing)),
        Ok(done(refused)),
        Err(io::Error::other("no such file")),
    ]);
    let out = s.run("r1", &install("argus"), &fresh());
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(out.tail[..2], [exit.as_str(), note]);
    assert!(out.tail[2].contains("no such file"), "{:?}", out.tail);

    let hash = code_of("APPINSTALLER_CLI_ERROR_INSTALLER_HASH_MISMATCH");
    let mut s = system(vec![Ok(done(0)), Ok(done(missing)), Ok(done(hash))]);
    let out = s.run("r1", &install("argus"), &fresh());
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(scopes(&s), [false]);
}

#[test]
fn sources_are_refreshed_once_and_installs_get_a_long_timeout() {
    let missing = code_of("APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND");
    let mut s = system(vec![
        Ok(done(1)),
        Ok(done(missing)),
        Ok(done(0)),
        Ok(done(missing)),
        Ok(done(0)),
    ]);
    assert_eq!(
        s.run("r1", &install("argus"), &fresh()).status,
        StepStatus::Ok
    );
    assert_eq!(
        s.run("r1", &install("glint"), &fresh()).status,
        StepStatus::Ok
    );
    assert_eq!(
        verbs(&s),
        [
            "source update",
            "list --id",
            "install --id",
            "list --id",
            "install --id"
        ]
    );
    let install_timeout = s.runner.seen[2].1;
    let list_timeout = s.runner.seen[1].1;
    assert!(
        install_timeout >= Duration::from_secs(20 * 60),
        "{install_timeout:?}"
    );
    assert!(list_timeout < install_timeout);
}

#[test]
fn timeouts_and_launch_errors_fail_the_step_with_a_reason() {
    let missing = code_of("APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND");
    let slow = CmdResult {
        code: None,
        tail: vec!["50%".into()],
        timed_out: true,
    };
    let mut s = system(vec![Ok(done(0)), Ok(done(missing)), Ok(slow)]);
    let out = s.run("r1", &install("argus"), &fresh());
    assert_eq!((out.status, out.code), (StepStatus::Failed, None));
    assert!(
        out.tail.last().is_some_and(|l| l.contains("tiempo")),
        "{:?}",
        out.tail
    );
    let mut s = system(vec![
        Ok(done(0)),
        Ok(done(missing)),
        Err(io::Error::other("no such file")),
    ]);
    let out = s.run("r1", &install("argus"), &fresh());
    assert_eq!(out.status, StepStatus::Failed);
    assert!(
        out.tail.iter().any(|l| l.contains("no such file")),
        "{:?}",
        out.tail
    );
}

#[test]
fn steps_this_version_cannot_run_yet_fail_clearly() {
    let mut s = system(vec![]);
    let scoop = Catalog::embedded()
        .apps
        .into_iter()
        .find(|a| {
            matches!(
                a.source,
                Some(winosrust_core::catalog::Source::Scoop { .. })
            )
        })
        .expect("a scoop app");
    for step in [
        install(&scoop.id),
        install("no-such-app"),
        Step {
            id: "drivers".into(),
            phase: 3,
            process: Process::Worker,
            action: StepAction::Drivers(vec!["d1".into()]),
            deps: vec![],
        },
    ] {
        let out = s.run("r1", &step, &fresh());
        assert_eq!(out.status, StepStatus::Failed, "{}", step.id);
        assert!(!out.tail.is_empty());
    }
    assert!(s.runner.seen.is_empty());
    let mut none = System::new(
        Catalog::embedded(),
        None,
        SystemRoot::new(r"C:\Windows").expect("root"),
        Script::default(),
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("no-machine"),
    );
    let out = none.run("r1", &install("argus"), &fresh());
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.tail[0].contains("winget"));
}

#[test]
fn msi_exit_codes_map_to_reboots_and_failures() {
    for (code, status) in [
        (0, StepStatus::Ok),
        (3010, StepStatus::RebootNeeded),
        (1641, StepStatus::RebootNeeded),
        (1603, StepStatus::Failed),
    ] {
        let mut s = system(vec![Ok(done(code))]);
        let out = s.msi(
            r"C:\ProgramData\WinOSRust\work\a.msi",
            r"C:\ProgramData\WinOSRust\logs\a.log",
        );
        assert_eq!(out.status, status, "{code}");
        assert_eq!(
            s.runner.seen[0].0.program,
            r"C:\Windows\System32\msiexec.exe"
        );
    }
}

#[test]
fn winget_comes_only_from_the_windowsapps_folder() {
    let pf = r"C:\Program Files";
    let dir =
        r"C:\Program Files\WindowsApps\Microsoft.DesktopAppInstaller_1.25.390.0_x64__8wekyb3d8bbwe";
    assert_eq!(
        winget_in(dir, pf).map(|p| p.as_str().to_owned()).as_deref(),
        Some(WINGET)
    );
    assert!(winget_in(&dir.to_lowercase(), pf).is_some());
    for bad in [
        r"C:\Users\a\AppData\Local\Microsoft\WindowsApps\Microsoft.DesktopAppInstaller_8wekyb3d8bbwe",
        r"C:\Program Files\WindowsApps\Evil.Package_1.0.0.0_x64__8wekyb3d8bbwe",
        r"C:\Program Files\WindowsApps\Microsoft.DesktopAppInstaller_1.0.0.0_x64__other",
        r"C:\Program Files\WindowsApps\..\Microsoft.DesktopAppInstaller_1.0.0.0_x64__8wekyb3d8bbwe",
        r"C:\Program Files\WindowsApps\Microsoft.DesktopAppInstaller_1.0.0.0_x64__8wekyb3d8bbwe\sub",
        r"D:\Program Files\WindowsApps\Microsoft.DesktopAppInstaller_1.0.0.0_x64__8wekyb3d8bbwe",
    ] {
        assert_eq!(winget_in(bad, pf), None, "{bad}");
    }
}

#[test]
fn the_newest_app_installer_inside_windowsapps_wins() {
    let pf = r"C:\Program Files";
    let dir = |name: &str| format!(r"C:\Program Files\WindowsApps\{name}");
    let pkg = |v: &str| format!("Microsoft.DesktopAppInstaller_{v}_x64__8wekyb3d8bbwe");
    let packages = vec![
        (pkg("1.9.25200.0"), dir(&pkg("1.9.25200.0"))),
        (pkg("1.25.390.0"), dir(&pkg("1.25.390.0"))),
        (pkg("1.25.40.0"), dir(&pkg("1.25.40.0"))),
        (pkg("9.0.0.0"), format!(r"D:\Evil\{}", pkg("9.0.0.0"))),
        ("garbage".to_string(), dir("garbage")),
    ];
    assert_eq!(
        pick_winget(&packages, pf)
            .map(|p| p.as_str().to_owned())
            .as_deref(),
        Some(WINGET)
    );
    assert_eq!(pick_winget(&packages[3..], pf), None);
    assert_eq!(pick_winget(&[], pf), None);
}

#[test]
fn winget_never_upgrades_and_an_installed_app_is_already_done() {
    let missing = code_of("APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND");
    for symbol in [
        "APPINSTALLER_CLI_ERROR_PACKAGE_ALREADY_INSTALLED",
        "APPINSTALLER_CLI_ERROR_UPDATE_NOT_APPLICABLE",
    ] {
        let mut s = system(vec![
            Ok(done(0)),
            Ok(done(missing)),
            Ok(done(code_of(symbol))),
        ]);
        assert_eq!(
            s.run("r1", &install("argus"), &fresh()).status,
            StepStatus::AlreadyDone,
            "{symbol}"
        );
        let install_cmd = &s.runner.seen[2].0;
        assert_eq!(install_cmd.args[0], "install");
        assert!(
            install_cmd.args.iter().any(|a| a == "--no-upgrade"),
            "{:?}",
            install_cmd.args
        );
    }
}

#[test]
fn an_install_cut_short_is_not_counted_as_preexisting() {
    let earlier = fresh();
    earlier.mark().expect("mark");
    let mut s = system(vec![Ok(done(0)), Ok(done(0))]);
    assert_eq!(
        s.run("r1", &install("argus"), &earlier).status,
        StepStatus::Ok
    );
    let missing = code_of("APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND");
    let already = code_of("APPINSTALLER_CLI_ERROR_PACKAGE_ALREADY_INSTALLED");
    let mut s = system(vec![Ok(done(0)), Ok(done(missing)), Ok(done(already))]);
    assert_eq!(
        s.run("r1", &install("argus"), &earlier).status,
        StepStatus::Ok
    );
}

#[test]
fn the_marker_is_written_only_once_list_says_the_app_is_absent() {
    let found = fresh();
    let mut s = system(vec![Ok(done(0)), Ok(done(0))]);
    assert_eq!(
        s.run("r1", &install("argus"), &found).status,
        StepStatus::AlreadyDone
    );
    assert!(!found.earlier().expect("read"));
    let missing = code_of("APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND");
    let absent = fresh();
    let mut s = system(vec![Ok(done(0)), Ok(done(missing)), Ok(done(0))]);
    assert_eq!(
        s.run("r1", &install("argus"), &absent).status,
        StepStatus::Ok
    );
    assert!(absent.earlier().expect("read"));
}
