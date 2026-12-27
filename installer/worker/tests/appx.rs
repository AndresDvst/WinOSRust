use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::Value;
use winosrust_core::appx::APPX_SCRIPT;
use winosrust_core::args::{Cmd, SystemRoot};
use winosrust_core::catalog::Catalog;
use winosrust_core::plan::{Process, Step, StepAction};
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;
use winosrust_worker::exec::{Attempt, Executor, Outcome};
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::system::System;
use winosrust_worker::system::appx::{APPX_JOB, APPX_RESULT, APPX_TIMEOUT};

const POWERSHELL: &str = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
const NEWS: &str = "Microsoft.BingNews";
const CLIP: &str = "Clipchamp.Clipchamp";
const CALC: &str = "Microsoft.WindowsCalculator";

#[derive(Default)]
struct Shell {
    code: Option<i32>,
    timed_out: bool,
    launch_error: bool,
    write: String,
    silent: bool,
    seen: Vec<(Cmd, Duration)>,
    jobs: Vec<Value>,
}

fn arg<'a>(cmd: &'a Cmd, name: &str) -> Option<&'a str> {
    let at = cmd.args.iter().position(|a| a == name)?;
    cmd.args.get(at + 1).map(String::as_str)
}

impl Runner for Shell {
    fn run(&mut self, cmd: &Cmd, timeout: Duration) -> io::Result<CmdResult> {
        self.seen.push((cmd.clone(), timeout));
        if self.launch_error {
            return Err(io::Error::other("no such file"));
        }
        if let Some(job) = arg(cmd, "-Job") {
            self.jobs
                .push(serde_json::from_slice(&fs::read(job)?).map_err(io::Error::other)?);
        }
        if let Some(result) = arg(cmd, "-Result")
            && !self.silent
        {
            fs::write(result, &self.write)?;
        }
        Ok(CmdResult {
            code: self.code,
            tail: vec!["Remove-AppxPackage: 0x80073CFA".into()],
            timed_out: self.timed_out,
        })
    }
}

fn folder() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "appx-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("runs").join("r1")).expect("run");
    dir
}

fn system(shell: Shell) -> (System<Shell>, PathBuf) {
    let dir = folder();
    let root = SystemRoot::new(r"C:\Windows").expect("root");
    let s = System::new(Catalog::embedded(), None, root, shell, dir.clone());
    (s, dir)
}

fn remove(names: &[&str]) -> Step {
    Step {
        id: "appx-remove".into(),
        phase: 2,
        process: Process::Worker,
        action: StepAction::AppxRemove(names.iter().map(|s| (*s).to_owned()).collect()),
        deps: vec!["restore".into()],
    }
}

fn shell(code: i32, write: &str) -> Shell {
    Shell {
        code: Some(code),
        write: write.into(),
        ..Shell::default()
    }
}

fn go(shell: Shell, names: &[&str]) -> (Outcome, System<Shell>, PathBuf) {
    let (mut s, dir) = system(shell);
    let out = s.run(
        "r1",
        &remove(names),
        &Attempt::new(dir.join("attempt"), "appx-remove"),
    );
    (out, s, dir)
}

fn undo(names: &[&str]) -> Vec<UndoEntry> {
    vec![UndoEntry::Appx {
        run: "r1".into(),
        step: "appx-remove".into(),
        names: names.iter().map(|s| (*s).to_owned()).collect(),
        undoable: false,
    }]
}

#[test]
fn the_worker_removes_through_the_pinned_script() {
    let text = format!("\u{feff}ok {NEWS}\r\nok {CLIP}\r\n");
    let (out, s, dir) = go(shell(0, &text), &[NEWS, CLIP]);
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(out.undo, undo(&[NEWS, CLIP]));
    assert_eq!(
        out.tail.last().map(String::as_str),
        Some("Quitadas: Noticias, Clipchamp.")
    );
    let (cmd, timeout) = &s.runner.seen[0];
    assert_eq!(s.runner.seen.len(), 1);
    assert_eq!(*timeout, APPX_TIMEOUT);
    assert_eq!(cmd.program, POWERSHELL);
    let scripts = dir.join("runs").join("r1").join("scripts");
    let script = scripts.join("appx-remove.ps1");
    assert_eq!(arg(cmd, "-File"), script.to_str());
    assert_eq!(fs::read_to_string(&script).expect("script"), APPX_SCRIPT);
    assert_eq!(arg(cmd, "-Job"), scripts.join(APPX_JOB).to_str());
    assert_eq!(arg(cmd, "-Result"), scripts.join(APPX_RESULT).to_str());
    assert_eq!(
        s.runner.jobs[0],
        serde_json::json!({ "names": [NEWS, CLIP] })
    );
}

#[test]
fn names_outside_the_list_never_reach_the_script() {
    let (out, s, _) = go(shell(0, ""), &["Microsoft.WindowsStore"]);
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
    assert!(s.runner.seen.is_empty());

    let (out, s, _) = go(
        shell(0, &format!("ok {NEWS}\r\n")),
        &[NEWS, "Microsoft.DesktopAppInstaller"],
    );
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(s.runner.jobs[0], serde_json::json!({ "names": [NEWS] }));
}

#[test]
fn a_failed_app_fails_the_step_and_keeps_only_the_removed() {
    let text = format!(
        "ok {NEWS}\r\nfailed {CLIP} Acceso denegado.\r\nmissing {CALC}\r\nok Microsoft.WindowsStore\r\n"
    );
    let (out, _, _) = go(shell(0, &text), &[NEWS, CLIP, CALC]);
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(out.undo, undo(&[NEWS]));
    assert_eq!(
        out.tail,
        [
            "Quitadas: Noticias. No estaban: Calculadora. No se pudo quitar Clipchamp (Acceso denegado.)."
        ]
    );
}

#[test]
fn an_app_left_in_the_image_still_counts_as_removed() {
    let text = format!("partial {NEWS} Acceso denegado.\r\n");
    let (out, _, _) = go(shell(0, &text), &[NEWS]);
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(out.undo, undo(&[NEWS]));
    assert_eq!(
        out.tail,
        [
            "Quitadas: Noticias. No se pudo quitar Noticias (se quitó para las cuentas actuales, pero no de la imagen: Acceso denegado.)."
        ]
    );
}

#[test]
fn apps_that_were_already_gone_need_no_undo() {
    let text = format!("missing {NEWS}\r\nmissing {CLIP}\r\n");
    let (out, _, _) = go(shell(0, &text), &[NEWS, CLIP]);
    assert_eq!(out.status, StepStatus::AlreadyDone, "{:?}", out.tail);
    assert!(out.undo.is_empty());
    assert_eq!(out.tail, ["No estaban: Noticias, Clipchamp."]);
}

#[test]
fn a_launch_error_fails_without_undo() {
    let (out, _, _) = go(
        Shell {
            launch_error: true,
            ..Shell::default()
        },
        &[NEWS],
    );
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
    assert!(out.tail[0].contains("powershell"), "{:?}", out.tail);
}

#[test]
fn a_timeout_still_keeps_what_was_removed() {
    let (out, _, _) = go(
        Shell {
            timed_out: true,
            write: format!("ok {NEWS}\r\n"),
            ..Shell::default()
        },
        &[NEWS, CLIP],
    );
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(out.undo, undo(&[NEWS]));
    let tail = out.tail.join("\n");
    assert!(tail.contains("min"), "{tail}");
    assert!(tail.contains("Quitadas: Noticias."), "{tail}");
    assert!(
        out.tail.last().is_some_and(|l| l.contains("Clipchamp")),
        "{tail}"
    );

    let (out, _, _) = go(shell(1, &format!("ok {CLIP}\r\n")), &[NEWS, CLIP]);
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(out.code, Some(1));
    assert_eq!(out.undo, undo(&[CLIP]));
    assert!(
        out.tail.iter().any(|l| l.contains("0x80073CFA")),
        "{:?}",
        out.tail
    );
}

#[test]
fn no_result_file_removes_nothing() {
    let (out, _, _) = go(
        Shell {
            silent: true,
            ..shell(0, "")
        },
        &[NEWS],
    );
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
    assert!(
        out.tail.last().is_some_and(|l| l.contains("Noticias")),
        "{:?}",
        out.tail
    );
}
