use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot, WinPath};
use winosrust_core::task::{RESUME_TASK, resume_task_xml, utf16};
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::resume::{TASK_MARK, TASK_XML, Target, after_run};

#[derive(Default)]
struct Script {
    code: i32,
    seen: Vec<Cmd>,
}

impl Runner for Script {
    fn run(&mut self, cmd: &Cmd, _timeout: Duration) -> io::Result<CmdResult> {
        self.seen.push(cmd.clone());
        Ok(CmdResult {
            code: Some(self.code),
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
fn a_pending_reboot_registers_the_task_from_a_protected_xml() {
    let machine = folder();
    let mut runner = Script::default();
    after_run(&mut runner, &root(), &machine, "r1", true, Some(&target())).expect("task");
    let xml = machine.join("runs").join("r1").join(TASK_XML);
    let t = target();
    assert_eq!(
        fs::read(&xml).expect("xml"),
        utf16(&resume_task_xml(&t.user, &t.exe, &t.selection))
    );
    let [create] = runner.seen.as_slice() else {
        panic!("{:?}", runner.seen);
    };
    assert_eq!(create.program, r"C:\Windows\System32\schtasks.exe");
    assert_eq!(
        create.args,
        [
            "/Create",
            "/TN",
            RESUME_TASK,
            "/XML",
            xml.to_str().expect("utf-8"),
            "/F"
        ]
    );
    assert!(machine.join(TASK_MARK).exists());
}

#[test]
fn a_finished_run_removes_the_task_it_registered() {
    let machine = folder();
    let mut runner = Script::default();
    after_run(&mut runner, &root(), &machine, "r1", true, Some(&target())).expect("task");
    after_run(&mut runner, &root(), &machine, "r1", false, Some(&target())).expect("done");
    assert_eq!(runner.seen.len(), 2);
    assert_eq!(runner.seen[1].args, ["/Delete", "/TN", RESUME_TASK, "/F"]);
    assert!(!machine.join(TASK_MARK).exists());
    after_run(&mut runner, &root(), &machine, "r1", false, None).expect("nothing");
    assert_eq!(runner.seen.len(), 2);
}

#[test]
fn without_the_installed_copy_no_task_is_made_and_an_old_one_goes() {
    let machine = folder();
    fs::write(machine.join(TASK_MARK), b"").expect("mark");
    let mut runner = Script::default();
    after_run(&mut runner, &root(), &machine, "r1", true, None).expect("no target");
    let [delete] = runner.seen.as_slice() else {
        panic!("{:?}", runner.seen);
    };
    assert_eq!(delete.args, ["/Delete", "/TN", RESUME_TASK, "/F"]);
    assert!(!machine.join(TASK_MARK).exists());
    assert!(!machine.join("runs").join("r1").join(TASK_XML).exists());
}

#[test]
fn a_refused_task_is_reported_and_leaves_no_mark() {
    let machine = folder();
    let mut runner = Script {
        code: 1,
        ..Script::default()
    };
    let err = after_run(&mut runner, &root(), &machine, "r1", true, Some(&target()))
        .expect_err("refused");
    assert!(err.contains("schtasks said no"), "{err}");
    assert!(!machine.join(TASK_MARK).exists());
}
