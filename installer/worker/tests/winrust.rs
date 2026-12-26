use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot};
use winosrust_core::catalog::{Catalog, Source, WinrustComponent};
use winosrust_core::fetch::{Sha256, hex};
use winosrust_core::plan::{Process, Step, StepAction};
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;
use winosrust_worker::exec::{Attempt, Executor, Outcome};
use winosrust_worker::installers::{Dirs, MISMATCH};
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::system::System;

const LAUNCHER: &[u8] = b"plugin launcher";

#[derive(Default)]
struct Fake {
    seen: Vec<(Cmd, Duration)>,
    body: Vec<u8>,
    dry_run_code: i32,
    install_code: i32,
}

fn ok(code: i32, line: &str) -> io::Result<CmdResult> {
    Ok(CmdResult {
        code: Some(code),
        tail: vec![line.to_owned()],
        timed_out: false,
    })
}

fn name(cmd: &Cmd) -> String {
    cmd.program
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn arg(cmd: &Cmd, flag: &str) -> PathBuf {
    let at = cmd.args.iter().position(|a| a == flag).expect(flag);
    PathBuf::from(&cmd.args[at + 1])
}

impl Runner for Fake {
    fn run(&mut self, cmd: &Cmd, timeout: Duration) -> io::Result<CmdResult> {
        self.seen.push((cmd.clone(), timeout));
        match name(cmd).as_str() {
            "curl.exe" => {
                fs::write(arg(cmd, "--output"), &self.body)?;
                fs::write(arg(cmd, "--dump-header"), "HTTP/1.1 200 OK\r\n\r\n")?;
                ok(0, "")
            }
            "plugin-launcher.exe" if cmd.args.iter().any(|a| a == "--dry-run") => {
                ok(self.dry_run_code, r#"{"plan":["rust-search"]}"#)
            }
            "plugin-launcher.exe" => ok(self.install_code, "installed"),
            other => panic!("unexpected program {other}"),
        }
    }
}

struct Case {
    sys: System<Fake>,
    dirs: Dirs,
}

fn sha(bytes: &[u8]) -> String {
    let mut sha = Sha256::default();
    sha.update(bytes);
    hex(&sha.finish())
}

fn case(tag: &str) -> Case {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("winrust")
        .join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let _ = fs::remove_dir_all(&base);
    let dirs = Dirs {
        machine: base.join("machine"),
        apps: base.join("apps"),
        programs: base.join("programs"),
        startup: base.join("startup"),
        fonts: base.join("fonts"),
    };
    let mut catalog = Catalog::embedded();
    catalog.winrust.launcher.sha256 = sha(LAUNCHER);
    let mut sys = System::new(
        catalog,
        None,
        SystemRoot::new(r"C:\Windows").expect("root"),
        Fake {
            body: LAUNCHER.to_vec(),
            ..Fake::default()
        },
        dirs.machine.clone(),
    );
    sys.dirs = Some(dirs.clone());
    Case { sys, dirs }
}

fn piece(id: &str) -> Step {
    Step {
        id: format!("winrust:{id}"),
        phase: 7,
        process: Process::Worker,
        action: StepAction::Install(id.into()),
        deps: vec![],
    }
}

impl Case {
    fn run(&mut self, id: &str) -> Outcome {
        let step = piece(id);
        let attempt = Attempt::new(
            self.dirs.machine.parent().unwrap().join("attempts"),
            &step.id,
        );
        self.sys.run("r1", &step, &attempt)
    }

    fn calls(&self) -> Vec<Vec<String>> {
        self.sys
            .runner
            .seen
            .iter()
            .filter(|(c, _)| name(c) == "plugin-launcher.exe")
            .map(|(c, _)| c.args.clone())
            .collect()
    }

    fn curls(&self) -> usize {
        self.sys
            .runner
            .seen
            .iter()
            .filter(|(c, _)| name(c) == "curl.exe")
            .count()
    }
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_piece_is_dry_run_then_installed_with_the_pinned_launcher() {
    let mut c = case("piece");
    let out = c.run("rust-search");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(
        c.calls(),
        [
            strings(&["install", "rust-search", "--dry-run", "--json"]),
            strings(&["install", "rust-search", "--yes"]),
        ]
    );
    assert!(
        out.tail.iter().any(|l| l.contains(r#""plan""#)),
        "{:?}",
        out.tail
    );
    assert_eq!(
        out.undo,
        vec![UndoEntry::Winrust {
            run: "r1".into(),
            step: "winrust:rust-search".into(),
            component: WinrustComponent::RustSearch,
        }]
    );
    assert_eq!(
        fs::read(c.dirs.machine.join("undo").join("plugin-launcher.exe")).expect("pinned copy"),
        LAUNCHER
    );
    assert_eq!(c.run("topbar").status, StepStatus::Ok);
    assert_eq!(c.curls(), 1);
}

#[test]
fn a_failing_dry_run_skips_the_piece() {
    let mut c = case("dry");
    c.sys.runner.dry_run_code = 2;
    let out = c.run("rust-search");
    assert_eq!(out.status, StepStatus::Skipped);
    assert!(
        out.tail.iter().any(|l| l.contains("--dry-run")),
        "{:?}",
        out.tail
    );
    assert_eq!(c.calls().len(), 1);
    assert!(out.undo.is_empty());
}

#[test]
fn a_tampered_launcher_runs_nothing() {
    let mut c = case("tampered");
    c.sys.runner.body = b"other launcher".to_vec();
    let out = c.run("rust-search");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.tail.iter().any(|l| l == MISMATCH));
    assert!(c.calls().is_empty());
}

#[test]
fn a_failed_install_records_nothing() {
    let mut c = case("failed");
    c.sys.runner.install_code = 1;
    let out = c.run("rust-search");
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(out.code, Some(1));
    assert!(out.undo.is_empty());
}

#[test]
fn the_launcher_never_gets_debloat_or_purge() {
    let mut c = case("all");
    let ids: Vec<String> = Catalog::embedded()
        .apps
        .into_iter()
        .filter(|a| matches!(a.source, Some(Source::Winrust { .. })))
        .map(|a| a.id)
        .collect();
    assert!(ids.len() >= 8);
    for id in ids
        .iter()
        .map(String::as_str)
        .chain(["debloat", "purge", "--all"])
    {
        let _ = c.run(id);
    }
    let calls = c.calls();
    assert_eq!(calls.len(), ids.len() * 2);
    for args in calls {
        assert!(
            args.iter()
                .all(|a| !a.contains("debloat") && !a.contains("purge") && a != "--all"),
            "{args:?}"
        );
    }
    let mut d = case("forged");
    for forged in ["debloat", "purge"] {
        assert_eq!(d.run(forged).status, StepStatus::Failed);
    }
    assert!(d.sys.runner.seen.is_empty());
}

#[test]
fn without_its_folders_a_piece_fails_clearly() {
    let mut c = case("nodirs");
    c.sys.dirs = None;
    let out = c.run("rust-search");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(c.sys.runner.seen.is_empty());
}
