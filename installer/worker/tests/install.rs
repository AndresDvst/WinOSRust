use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot};
use winosrust_core::catalog::Catalog;
use winosrust_core::plan::{Process, Step, StepAction};
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;
use winosrust_core::task::{RESUME_TASK, SELF_INSTALL_SCRIPT, UNINSTALL_KEY};
use winosrust_worker::exec::{Attempt, Executor};
use winosrust_worker::install::{Copied, Install, copy_verified, uninstall_self};
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::resume::TASK_MARK;
use winosrust_worker::system::{SCRIPTS, System};

#[derive(Default)]
struct Script {
    codes: VecDeque<i32>,
    seen: Vec<Cmd>,
}

impl Runner for Script {
    fn run(&mut self, cmd: &Cmd, _timeout: Duration) -> io::Result<CmdResult> {
        self.seen.push(cmd.clone());
        Ok(CmdResult {
            code: Some(self.codes.pop_front().unwrap_or(0)),
            tail: vec!["done".into()],
            timed_out: false,
        })
    }
}

fn folder(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "install-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("dir");
    dir
}

fn root() -> SystemRoot {
    SystemRoot::new(r"C:\Windows").expect("root")
}

fn install_in(dir: &Path) -> Install {
    let source = dir.join("Downloads").join("winosrust.exe");
    fs::create_dir_all(source.parent().expect("parent")).expect("downloads");
    fs::write(&source, b"MZ the exe").expect("source");
    Install {
        source,
        dir: dir.join("Program Files").join("WinOSRust"),
        shortcut: dir.join("Start Menu").join("WinOSRust.lnk"),
        version: "0.1.0".into(),
        secure: |dir| fs::create_dir_all(dir),
    }
}

fn arg<'a>(cmd: &'a Cmd, name: &str) -> Option<&'a str> {
    let at = cmd.args.iter().position(|a| a == name)?;
    cmd.args.get(at + 1).map(String::as_str)
}

fn step() -> Step {
    Step {
        id: "self-install".into(),
        phase: 1,
        process: Process::Worker,
        action: StepAction::SelfInstall,
        deps: vec![],
    }
}

fn system(dir: &Path, codes: &[i32], install: Option<Install>) -> System<Script> {
    fs::create_dir_all(dir.join("machine").join("runs").join("r1")).expect("run");
    let mut s = System::new(
        Catalog::embedded(),
        None,
        root(),
        Script {
            codes: codes.iter().copied().collect(),
            seen: Vec::new(),
        },
        dir.join("machine"),
    );
    s.install = install;
    s
}

fn run(s: &mut System<Script>, dir: &Path) -> winosrust_worker::exec::Outcome {
    let attempt = Attempt::new(dir.join("attempts"), "self-install");
    s.run("r1", &step(), &attempt)
}

#[test]
fn the_copy_is_verified_and_a_second_copy_changes_nothing() {
    let dir = folder("copy");
    let source = dir.join("a.exe");
    let dest = dir.join("pf").join("winosrust.exe");
    fs::create_dir_all(dest.parent().expect("parent")).expect("pf");
    fs::write(&source, b"MZ one").expect("source");
    assert_eq!(copy_verified(&source, &dest).expect("copy"), Copied::New);
    assert_eq!(fs::read(&dest).expect("dest"), b"MZ one");
    assert_eq!(copy_verified(&source, &dest).expect("again"), Copied::Same);
    fs::write(&source, b"MZ two, a newer build").expect("newer");
    assert_eq!(copy_verified(&source, &dest).expect("newer"), Copied::New);
    assert_eq!(fs::read(&dest).expect("dest"), b"MZ two, a newer build");
    let leftovers: Vec<_> = fs::read_dir(dest.parent().expect("parent"))
        .expect("read")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(leftovers, ["winosrust.exe"]);
    assert!(copy_verified(&dir.join("missing.exe"), &dest).is_err());
    assert_eq!(fs::read(&dest).expect("kept"), b"MZ two, a newer build");
}

#[test]
fn the_step_copies_the_exe_registers_it_and_records_all_of_it() {
    let dir = folder("step");
    let install = install_in(&dir);
    let exe = install.dir.join("winosrust.exe");
    let mut s = system(&dir, &[0], Some(install.clone()));
    let out = run(&mut s, &dir);
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(fs::read(&exe).expect("installed"), b"MZ the exe");
    let script = dir
        .join("machine")
        .join("runs")
        .join("r1")
        .join(SCRIPTS)
        .join("selfinstall.ps1");
    assert_eq!(
        fs::read_to_string(&script).expect("script"),
        SELF_INSTALL_SCRIPT
    );
    let [cmd] = s.runner.seen.as_slice() else {
        panic!("{:?}", s.runner.seen);
    };
    assert_eq!(
        cmd.program,
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
    );
    assert_eq!(arg(cmd, "-File"), script.to_str());
    assert_eq!(arg(cmd, "-Exe"), exe.to_str());
    assert_eq!(arg(cmd, "-Shortcut"), install.shortcut.to_str());
    assert_eq!(arg(cmd, "-Version"), Some("0.1.0"));
    assert!(!cmd.args.iter().any(|a| a == "-Remove"));
    assert_eq!(
        out.undo,
        [UndoEntry::SelfInstall {
            run: "r1".into(),
            step: "self-install".into(),
            exe: exe.to_string_lossy().into_owned(),
            shortcut: install.shortcut.to_string_lossy().into_owned(),
            key: format!(r"HKLM\{UNINSTALL_KEY}"),
        }]
    );
}

#[test]
fn a_failed_registration_fails_the_step_but_keeps_the_record() {
    let dir = folder("register-fails");
    let install = install_in(&dir);
    let mut s = system(&dir, &[1], Some(install));
    let out = run(&mut s, &dir);
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(out.undo.len(), 1);
    assert!(
        out.tail.iter().any(|l| l.contains("menú Inicio")),
        "{:?}",
        out.tail
    );
}

#[test]
fn without_a_place_to_install_the_step_fails_and_runs_nothing() {
    let dir = folder("nowhere");
    let mut s = system(&dir, &[], None);
    let out = run(&mut s, &dir);
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
    assert!(s.runner.seen.is_empty());
}

#[test]
fn a_missing_source_fails_before_touching_program_files() {
    let dir = folder("no-source");
    let mut install = install_in(&dir);
    install.source = dir.join("gone.exe");
    let mut s = system(&dir, &[], Some(install.clone()));
    let out = run(&mut s, &dir);
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
    assert!(!install.dir.join("winosrust.exe").exists());
    assert!(s.runner.seen.is_empty());
}

#[test]
fn uninstalling_removes_the_entries_the_task_and_the_exe() {
    let dir = folder("uninstall");
    let install = install_in(&dir);
    let machine = dir.join("machine");
    fs::create_dir_all(&machine).expect("machine");
    fs::create_dir_all(&install.dir).expect("pf");
    fs::write(install.dir.join("winosrust.exe"), b"MZ").expect("exe");
    fs::write(machine.join(TASK_MARK), b"").expect("mark");
    let mut runner = Script::default();
    let mut removed = Vec::new();
    uninstall_self(&mut runner, &root(), &install, &machine, &mut |p: &Path| {
        removed.push(p.to_path_buf());
        Ok(())
    })
    .expect("uninstall");
    let [script, delete] = runner.seen.as_slice() else {
        panic!("{:?}", runner.seen);
    };
    assert!(script.args.iter().any(|a| a == "-Remove"), "{script:?}");
    assert_eq!(arg(script, "-Shortcut"), install.shortcut.to_str());
    assert_eq!(delete.args, ["/Delete", "/TN", RESUME_TASK, "/F"]);
    assert!(!machine.join(TASK_MARK).exists());
    assert_eq!(
        removed,
        [install.dir.join("winosrust.exe"), install.dir.clone()]
    );
}

#[test]
fn a_failed_unregistration_keeps_the_exe() {
    let dir = folder("uninstall-fails");
    let install = install_in(&dir);
    let machine = dir.join("machine");
    fs::create_dir_all(&machine).expect("machine");
    let mut runner = Script {
        codes: VecDeque::from([1]),
        seen: Vec::new(),
    };
    let mut removed = Vec::new();
    let result = uninstall_self(&mut runner, &root(), &install, &machine, &mut |p: &Path| {
        removed.push(p.to_path_buf());
        Ok(())
    });
    assert!(result.is_err());
    assert!(removed.is_empty());
}
