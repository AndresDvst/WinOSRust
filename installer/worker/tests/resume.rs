use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot, WinPath};
use winosrust_core::task::{resume_task_xml, utf16};
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::resume::{TASK_MARK, TASK_XML, Target, after_run, remove_task};

struct Schtasks {
    exists: bool,
    query: i32,
    create: i32,
    delete: i32,
    mark: PathBuf,
    seen: Vec<(String, bool)>,
}

impl Schtasks {
    fn new(machine: &std::path::Path, exists: bool) -> Schtasks {
        Schtasks {
            exists,
            query: 0,
            create: 0,
            delete: 0,
            mark: machine.join(TASK_MARK),
            seen: Vec::new(),
        }
    }

    fn verbs(&self) -> Vec<&str> {
        self.seen.iter().map(|(v, _)| v.as_str()).collect()
    }
}

impl Runner for Schtasks {
    fn run(&mut self, cmd: &Cmd, _timeout: Duration) -> io::Result<CmdResult> {
        let verb = cmd.args.first().cloned().unwrap_or_default();
        self.seen.push((verb.clone(), self.mark.exists()));
        let code = match verb.as_str() {
            "/Query" if self.query != 0 => self.query,
            "/Query" => i32::from(!self.exists),
            "/Delete" if self.delete == 0 => {
                self.exists = false;
                0
            }
            "/Delete" => self.delete,
            "/Create" if self.create == 0 => {
                self.exists = true;
                0
            }
            "/Create" => self.create,
            _ => 0,
        };
        Ok(CmdResult {
            code: Some(code),
            tail: vec!["schtasks said no".into()],
            timed_out: false,
        })
    }
}

fn folder() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "resume-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("runs").join("r1")).expect("run");
    dir
}

fn root() -> SystemRoot {
    SystemRoot::new(r"C:\Windows").expect("root")
}

fn target() -> Target {
    Target {
        exe: WinPath::new(r"C:\Program Files\WinOSRust\winosrust.exe").expect("exe"),
        selection: WinPath::new(r"C:\Users\ana\AppData\Local\WinOSRust\runs\r1\selection.json")
            .expect("selection"),
        user: "S-1-5-21-1-2-3-1001".into(),
    }
}

#[test]
fn a_worker_reboot_marks_first_then_replaces_any_old_task_from_a_protected_xml() {
    let machine = folder();
    let mut runner = Schtasks::new(&machine, true);
    after_run(&mut runner, &root(), &machine, "r1", Some(&target())).expect("task");
    assert_eq!(runner.verbs(), ["/Query", "/Delete", "/Create"]);
    assert!(runner.seen[2].1, "the mark is written before /Create");
    let xml = machine.join("runs").join("r1").join(TASK_XML);
    let t = target();
    assert_eq!(
        fs::read(&xml).expect("xml"),
        utf16(&resume_task_xml(&t.user, &t.exe, &t.selection))
    );
    assert!(machine.join(TASK_MARK).exists());
    assert!(runner.exists);
}

#[test]
fn a_finished_run_removes_the_task_and_only_then_the_mark() {
    let machine = folder();
    let mut runner = Schtasks::new(&machine, false);
    after_run(&mut runner, &root(), &machine, "r1", Some(&target())).expect("task");
    after_run(&mut runner, &root(), &machine, "r1", None).expect("done");
    assert_eq!(runner.verbs(), ["/Query", "/Create", "/Query", "/Delete"]);
    assert!(!runner.exists);
    assert!(!machine.join(TASK_MARK).exists());
    after_run(&mut runner, &root(), &machine, "r1", None).expect("nothing");
    assert_eq!(runner.seen.len(), 4);
}

#[test]
fn a_failed_delete_keeps_the_mark_so_the_next_run_tries_again() {
    let machine = folder();
    fs::write(machine.join(TASK_MARK), b"").expect("mark");
    let mut runner = Schtasks::new(&machine, true);
    runner.delete = 1;
    let err = after_run(&mut runner, &root(), &machine, "r1", None).expect_err("kept");
    assert!(err.contains("schtasks said no"), "{err}");
    assert!(machine.join(TASK_MARK).exists());
    runner.delete = 0;
    after_run(&mut runner, &root(), &machine, "r1", None).expect("again");
    assert!(!machine.join(TASK_MARK).exists() && !runner.exists);
}

#[test]
fn a_mark_without_a_task_is_just_dropped() {
    let machine = folder();
    fs::write(machine.join(TASK_MARK), b"").expect("mark");
    let mut runner = Schtasks::new(&machine, false);
    after_run(&mut runner, &root(), &machine, "r1", None).expect("gone");
    assert_eq!(runner.verbs(), ["/Query"]);
    assert!(!machine.join(TASK_MARK).exists());
}

#[test]
fn a_refused_task_is_reported_and_its_mark_stays_for_the_cleanup() {
    let machine = folder();
    let mut runner = Schtasks::new(&machine, false);
    runner.create = 1;
    let err =
        after_run(&mut runner, &root(), &machine, "r1", Some(&target())).expect_err("refused");
    assert!(err.contains("schtasks said no"), "{err}");
    assert!(machine.join(TASK_MARK).exists());
}

#[test]
fn forced_removal_ignores_the_mark() {
    let machine = folder();
    let mut runner = Schtasks::new(&machine, true);
    remove_task(&mut runner, &root(), &machine, true).expect("forced");
    assert_eq!(runner.verbs(), ["/Query", "/Delete"]);
    assert!(!runner.exists);
    let mut absent = Schtasks::new(&machine, false);
    remove_task(&mut absent, &root(), &machine, false).expect("no mark");
    assert!(absent.seen.is_empty());
}

#[test]
fn a_query_that_fails_for_another_reason_keeps_the_mark() {
    let machine = folder();
    fs::write(machine.join(TASK_MARK), b"").expect("mark");
    let mut runner = Schtasks::new(&machine, true);
    runner.query = 5;
    let err = after_run(&mut runner, &root(), &machine, "r1", None).expect_err("unknown");
    assert!(err.contains("schtasks said no"), "{err}");
    assert_eq!(runner.verbs(), ["/Query"]);
    assert!(machine.join(TASK_MARK).exists());
    let err = remove_task(&mut runner, &root(), &machine, true).expect_err("forced too");
    assert!(err.contains("5"), "{err}");
    assert!(machine.join(TASK_MARK).exists());
}
