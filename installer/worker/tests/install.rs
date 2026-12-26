use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot};
use winosrust_core::catalog::Catalog;
use winosrust_core::cli::WorkerTask;
use winosrust_core::plan::{Process, Step, StepAction};
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;
use winosrust_core::task::{RESUME_TASK, SELF_INSTALL_SCRIPT, UNINSTALL_KEY};
use winosrust_worker::exec::{Attempt, Executor};
use winosrust_worker::files::ERROR;
use winosrust_worker::holds_exe;
use winosrust_worker::install::{
    Copied, Install, Removal, Removed, VERSION_FILE, copy_verified, copy_with, uninstall_self,
};
use winosrust_worker::process::{CmdResult, Runner};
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
        held: true,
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
fn a_copy_that_reads_back_wrong_is_refused_and_removed() {
    let dir = folder("corrupt");
    let source = dir.join("a.exe");
    let dest = dir.join("winosrust.exe");
    fs::write(&source, b"MZ right").expect("source");
    let mut corrupt = |path: &Path, _: &[u8]| fs::write(path, b"MZ wrong");
    assert!(copy_with(&source, &dest, &mut corrupt).is_err());
    assert!(!dest.exists());
}

#[test]
fn a_newer_installed_copy_is_never_replaced() {
    let dir = folder("newer");
    let install = install_in(&dir);
    let exe = install.dir.join("winosrust.exe");
    fs::create_dir_all(&install.dir).expect("pf");
    fs::write(&exe, b"MZ newer build").expect("exe");
    fs::write(install.dir.join(VERSION_FILE), "0.10.0").expect("version");
    let mut s = system(&dir, &[], Some(install.clone()));
    let out = run(&mut s, &dir);
    assert_eq!(out.status, StepStatus::Failed);
    assert!(
        out.tail.iter().any(|l| l.contains("0.10.0")),
        "{:?}",
        out.tail
    );
    assert_eq!(fs::read(&exe).expect("kept"), b"MZ newer build");
    assert!(s.runner.seen.is_empty() && out.undo.is_empty());
    fs::write(install.dir.join(VERSION_FILE), "0.0.9").expect("older");
    let mut s = system(&dir, &[0], Some(install.clone()));
    assert_eq!(run(&mut s, &dir).status, StepStatus::Ok);
    assert_eq!(fs::read(&exe).expect("replaced"), b"MZ the exe");
    assert_eq!(
        fs::read_to_string(install.dir.join(VERSION_FILE)).expect("version"),
        "0.1.0"
    );
    fs::write(install.dir.join(VERSION_FILE), "0.10.0").expect("same bytes");
    let mut s = system(&dir, &[0], Some(install));
    assert_eq!(run(&mut s, &dir).status, StepStatus::Ok);
}

#[test]
fn without_a_hold_on_its_own_exe_the_step_fails() {
    let dir = folder("unheld");
    let mut install = install_in(&dir);
    install.held = false;
    let mut s = system(&dir, &[], Some(install.clone()));
    let out = run(&mut s, &dir);
    assert_eq!(out.status, StepStatus::Failed);
    assert!(!install.dir.exists());
    assert!(s.runner.seen.is_empty());
}

#[derive(Default)]
struct Files {
    busy: bool,
    stuck: bool,
    later: Vec<PathBuf>,
}

impl Removal for Files {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        if self.stuck {
            return Err(io::Error::other("sharing violation"));
        }
        fs::rename(from, to)
    }

    fn delete(&mut self, path: &Path) -> io::Result<()> {
        if self.busy {
            return Err(io::Error::other("in use"));
        }
        fs::remove_file(path)
    }

    fn later(&mut self, path: &Path) -> io::Result<()> {
        self.later.push(path.to_path_buf());
        Ok(())
    }
}

fn installed(name: &str) -> (PathBuf, Install, PathBuf) {
    let dir = folder(name);
    let install = install_in(&dir);
    let machine = dir.join("machine");
    fs::create_dir_all(&machine).expect("machine");
    fs::create_dir_all(&install.dir).expect("pf");
    fs::write(install.dir.join("winosrust.exe"), b"MZ").expect("exe");
    fs::write(install.dir.join(VERSION_FILE), "0.1.0").expect("version");
    (dir, install, machine)
}

#[test]
fn uninstalling_unregisters_drops_the_task_even_without_a_mark_and_removes_the_files() {
    let (_, install, machine) = installed("uninstall");
    let mut runner = Script::default();
    let mut files = Files::default();
    let removed =
        uninstall_self(&mut runner, &root(), &install, &machine, &mut files).expect("uninstall");
    assert_eq!(removed, Removed::Now);
    let [query, delete, script] = runner.seen.as_slice() else {
        panic!("{:?}", runner.seen);
    };
    assert!(script.args.iter().any(|a| a == "-Remove"), "{script:?}");
    assert_eq!(arg(script, "-Shortcut"), install.shortcut.to_str());
    assert_eq!(query.args, ["/Query", "/TN", RESUME_TASK]);
    assert_eq!(delete.args, ["/Delete", "/TN", RESUME_TASK, "/F"]);
    assert!(!install.dir.exists());
    assert!(files.later.is_empty());
}

#[test]
fn an_exe_in_use_is_renamed_and_queued_so_a_reinstall_survives_the_reboot() {
    let (_, install, machine) = installed("in-use");
    let mut files = Files {
        busy: true,
        ..Files::default()
    };
    let removed = uninstall_self(
        &mut Script::default(),
        &root(),
        &install,
        &machine,
        &mut files,
    )
    .expect("uninstall");
    assert_eq!(removed, Removed::AtReboot);
    let exe = install.dir.join("winosrust.exe");
    assert!(!exe.exists());
    let [old, folder] = files.later.as_slice() else {
        panic!("{:?}", files.later);
    };
    assert_ne!(old, &exe);
    assert!(
        old.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("winosrust.exe.old-")),
        "{old:?}"
    );
    assert!(old.exists());
    assert_eq!(folder, &install.dir);
    fs::write(&exe, b"MZ reinstalled").expect("reinstall");
    assert!(!files.later.contains(&exe));
}

#[test]
fn a_folder_that_holds_more_than_us_is_left_in_place() {
    let (_, install, machine) = installed("apps");
    fs::create_dir_all(install.dir.join("apps").join("argus")).expect("apps");
    let mut files = Files {
        busy: true,
        ..Files::default()
    };
    uninstall_self(
        &mut Script::default(),
        &root(),
        &install,
        &machine,
        &mut files,
    )
    .expect("uninstall");
    assert_eq!(files.later.len(), 1);
    assert!(install.dir.join("apps").join("argus").exists());
    let mut files = Files::default();
    let (_, install, machine) = installed("apps-free");
    fs::create_dir_all(install.dir.join("apps")).expect("apps");
    uninstall_self(
        &mut Script::default(),
        &root(),
        &install,
        &machine,
        &mut files,
    )
    .expect("uninstall");
    assert!(install.dir.join("apps").exists());
    assert!(!install.dir.join("winosrust.exe").exists());
    assert!(files.later.is_empty());
}

#[test]
fn a_failed_unregistration_keeps_the_exe() {
    let (_, install, machine) = installed("uninstall-fails");
    let mut runner = Script {
        codes: VecDeque::from([1, 1]),
        seen: Vec::new(),
    };
    let mut files = Files::default();
    let result = uninstall_self(&mut runner, &root(), &install, &machine, &mut files);
    assert!(result.is_err());
    assert!(install.dir.join("winosrust.exe").exists());
    let left: Vec<String> = fs::read_dir(&install.dir)
        .expect("dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert!(left.iter().all(|n| !n.contains(".old-")), "{left:?}");
    assert!(install.dir.join(VERSION_FILE).exists());
    assert!(files.later.is_empty());
}

#[test]
fn a_task_that_cannot_be_dropped_puts_the_exe_back_still_registered() {
    let (_, install, machine) = installed("task-stuck");
    let mut runner = Script {
        codes: VecDeque::from([0, 1]),
        seen: Vec::new(),
    };
    let mut files = Files::default();
    let result = uninstall_self(&mut runner, &root(), &install, &machine, &mut files);
    assert!(result.is_err());
    let [query, delete] = runner.seen.as_slice() else {
        panic!("{:?}", runner.seen);
    };
    assert_eq!(query.args, ["/Query", "/TN", RESUME_TASK]);
    assert_eq!(delete.args, ["/Delete", "/TN", RESUME_TASK, "/F"]);
    assert!(install.dir.join("winosrust.exe").exists());
    assert!(install.dir.join(VERSION_FILE).exists());
    assert!(files.later.is_empty());
}

#[test]
fn a_version_file_that_cannot_be_removed_only_adds_a_note() {
    let (_, install, machine) = installed("version-stuck");
    let version = install.dir.join(VERSION_FILE);
    fs::remove_file(&version).expect("version");
    fs::create_dir_all(version.join("busy")).expect("version as a folder");
    let removed = uninstall_self(
        &mut Script::default(),
        &root(),
        &install,
        &machine,
        &mut Files::default(),
    )
    .expect("uninstall");
    assert_eq!(removed, Removed::Now);
    assert!(!install.dir.join("winosrust.exe").exists());
    let noted = fs::read_to_string(machine.join(ERROR)).expect("note");
    assert!(noted.contains(VERSION_FILE), "{noted}");
}

#[test]
fn an_exe_that_cannot_be_moved_keeps_the_registration_and_says_it_is_in_use() {
    let (_, install, machine) = installed("stuck");
    let mut runner = Script::default();
    let mut files = Files {
        busy: true,
        stuck: true,
        ..Files::default()
    };
    let err =
        uninstall_self(&mut runner, &root(), &install, &machine, &mut files).expect_err("in use");
    assert!(err.contains("en uso"), "{err}");
    assert!(runner.seen.is_empty(), "{:?}", runner.seen);
    assert!(install.dir.join("winosrust.exe").exists());
    assert!(install.dir.join(VERSION_FILE).exists());
    assert!(files.later.is_empty());
}

#[test]
fn only_apply_and_resume_hold_the_worker_exe() {
    let selection = PathBuf::from("selection.json");
    assert!(holds_exe(&WorkerTask::Apply(selection.clone())));
    assert!(holds_exe(&WorkerTask::Resume(selection)));
    assert!(!holds_exe(&WorkerTask::UninstallSelf));
    assert!(!holds_exe(&WorkerTask::Undo));
}
