use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::Value;
use winosrust_core::args::{Cmd, SystemRoot};
use winosrust_core::catalog::Catalog;
use winosrust_core::drivers::{DriverUpdate, INSTALL_SCRIPT, SEARCH_SCRIPT, Search};
use winosrust_core::plan::{Process, Step, StepAction};
use winosrust_core::run::StepStatus;
use winosrust_worker::exec::{Attempt, Executor};
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::system::System;
use winosrust_worker::system::drivers::{
    DRIVERS_JOB, DRIVERS_RESULT, DRIVERS_TIMEOUT, SEARCH_RESULT, SEARCH_TIMEOUT, search_drivers,
};

const POWERSHELL: &str = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
const NV: &str = "6f1b0c1e-7d2a-4a8e-9a55-0c9d9a1b2c3d";
const RT: &str = "0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9";
const GONE: &str = "c0ffee00-0000-0000-0000-000000000000";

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
            tail: vec!["0x8024402c no network".into()],
            timed_out: self.timed_out,
        })
    }
}

fn folder() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "drivers-{}-{}",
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

fn system(shell: Shell) -> (System<Shell>, PathBuf) {
    let dir = folder();
    let s = System::new(Catalog::embedded(), None, root(), shell, dir.clone());
    (s, dir)
}

fn drivers(ids: &[&str]) -> Step {
    Step {
        id: "drivers".into(),
        phase: 3,
        process: Process::Worker,
        action: StepAction::Drivers(ids.iter().map(|s| (*s).to_owned()).collect()),
        deps: vec![],
    }
}

fn attempt(dir: &std::path::Path) -> Attempt {
    Attempt::new(dir.join("attempt"), "drivers")
}

fn shell(code: i32, write: &str) -> Shell {
    Shell {
        code: Some(code),
        write: write.into(),
        ..Shell::default()
    }
}

#[test]
fn the_worker_installs_through_the_pinned_script_with_only_valid_ids() {
    let text = format!("found {NV}\r\nfound {RT}\r\nok {NV}\r\nok {RT}\r\n");
    let (mut s, dir) = system(shell(0, &text));
    let out = s.run("r1", &drivers(&[NV, "bad'id", RT]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert!(out.undo.is_empty());
    let (cmd, timeout) = &s.runner.seen[0];
    assert_eq!(s.runner.seen.len(), 1);
    assert_eq!(*timeout, DRIVERS_TIMEOUT);
    assert_eq!(cmd.program, POWERSHELL);
    let scripts = dir.join("runs").join("r1").join("scripts");
    let script = scripts.join("drivers-install.ps1");
    assert_eq!(arg(cmd, "-File"), script.to_str());
    assert_eq!(fs::read_to_string(&script).expect("script"), INSTALL_SCRIPT);
    assert_eq!(arg(cmd, "-Job"), scripts.join(DRIVERS_JOB).to_str());
    assert_eq!(arg(cmd, "-Result"), scripts.join(DRIVERS_RESULT).to_str());
    assert_eq!(s.runner.jobs[0], serde_json::json!({ "ids": [NV, RT] }));
}

#[test]
fn a_driver_that_asks_for_a_reboot_marks_the_step() {
    let text = format!("found {NV}\r\nok {NV}\r\nreboot\r\n");
    let (mut s, dir) = system(shell(0, &text));
    let out = s.run("r1", &drivers(&[NV]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::RebootNeeded);
}

#[test]
fn failed_and_vanished_drivers_are_reported() {
    let text = format!("found {NV}\r\nfound {RT}\r\nok {NV}\r\nfailed {RT} 0x80240022\r\n");
    let (mut s, dir) = system(shell(0, &text));
    let out = s.run("r1", &drivers(&[NV, RT, GONE]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Failed);
    let tail = out.tail.join("\n");
    assert!(tail.contains("0x80240022"), "{tail}");
    assert!(tail.contains("1 de 3"), "{tail}");

    let text = format!("found {NV}\r\nok {NV}\r\n");
    let (mut s, dir) = system(shell(0, &text));
    let out = s.run("r1", &drivers(&[NV, GONE]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Ok);
    assert!(
        out.tail.join("\n").contains("ya no ofrece 1"),
        "{:?}",
        out.tail
    );
}

#[test]
fn failed_drivers_are_named_by_title_with_a_reason_a_person_reads() {
    let text = format!(
        "found {NV}\r\ntitle {NV} TP-LINK - Android Bootloader Interface\r\nfound {RT}\r\ntitle {RT} MediaTek - Ports\r\nfailed {NV} input\r\nfailed {RT} eula\r\n"
    );
    let (mut s, dir) = system(shell(0, &text));
    let out = s.run("r1", &drivers(&[NV, RT]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(
        out.tail.last().map(String::as_str),
        Some(
            "No se instaló 2 de 2 drivers: TP-LINK - Android Bootloader Interface (necesita que lo instales a mano desde Windows Update), MediaTek - Ports (hay que aceptar su licencia)."
        )
    );
}

#[test]
fn a_script_that_breaks_fails_the_step_with_its_reason() {
    let (mut s, dir) = system(shell(1, ""));
    let out = s.run("r1", &drivers(&[NV]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(out.code, Some(1));
    assert!(out.tail.join("\n").contains("0x8024402c"));

    let (mut s, dir) = system(Shell {
        timed_out: true,
        ..Shell::default()
    });
    let out = s.run("r1", &drivers(&[NV]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.tail.join("\n").contains("min"));

    let (mut s, dir) = system(Shell {
        launch_error: true,
        ..Shell::default()
    });
    let out = s.run("r1", &drivers(&[NV]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.tail[0].contains("powershell"), "{:?}", out.tail);

    let (mut s, dir) = system(shell(0, &format!("found {NV}\r\n")));
    let out = s.run("r1", &drivers(&[NV]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Failed);
}

#[test]
fn ids_that_are_not_windows_update_ids_never_reach_powershell() {
    let (mut s, dir) = system(shell(0, ""));
    let out = s.run("r1", &drivers(&["d1", "x; rm"]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(s.runner.seen.is_empty());
}

#[test]
fn the_search_runs_the_pinned_script_and_reads_its_json() {
    let dir = folder().join("search");
    fs::create_dir_all(&dir).expect("dir");
    let json = format!(
        "[{{\"id\":\"{NV}\",\"title\":\"NVIDIA - Display - 32.0.15.6094\",\"class\":\"Display\",\"manufacturer\":\"NVIDIA\"}}]"
    );
    let mut sh = shell(0, &json);
    let found = search_drivers(&mut sh, &root(), &dir);
    assert_eq!(
        found,
        Search::Found(vec![DriverUpdate {
            id: NV.into(),
            title: "NVIDIA - Display - 32.0.15.6094".into(),
            class: "Display".into(),
            manufacturer: "NVIDIA".into(),
            ..DriverUpdate::default()
        }])
    );
    let (cmd, timeout) = &sh.seen[0];
    assert_eq!(*timeout, SEARCH_TIMEOUT);
    assert_eq!(arg(cmd, "-File"), dir.join("drivers-search.ps1").to_str());
    assert_eq!(arg(cmd, "-Result"), dir.join(SEARCH_RESULT).to_str());
    assert_eq!(
        fs::read_to_string(dir.join("drivers-search.ps1")).expect("script"),
        SEARCH_SCRIPT
    );

    let mut sh = shell(5, "");
    assert_eq!(search_drivers(&mut sh, &root(), &dir), Search::NeedsAdmin);
    let mut sh = Shell {
        timed_out: true,
        write: "[]".into(),
        ..Shell::default()
    };
    assert!(matches!(
        search_drivers(&mut sh, &root(), &dir),
        Search::Failed(_)
    ));
    let mut sh = Shell {
        launch_error: true,
        ..Shell::default()
    };
    assert!(matches!(
        search_drivers(&mut sh, &root(), &dir),
        Search::Failed(_)
    ));
    let mut sh = shell(0, "[]");
    assert_eq!(
        search_drivers(&mut sh, &root(), &dir),
        Search::Found(vec![])
    );
    let mut sh = Shell {
        silent: true,
        ..shell(0, "")
    };
    assert!(matches!(
        search_drivers(&mut sh, &root(), &dir),
        Search::Failed(_)
    ));
}

fn all() -> Step {
    Step {
        action: StepAction::DriversAll,
        ..drivers(&[])
    }
}

#[test]
fn installing_everything_sends_no_ids_and_names_what_went_in() {
    let text = format!(
        "\u{feff}found {NV}\r\ntitle {NV} NVIDIA - Display - 32.0.15.6094\r\nfound {RT}\r\ntitle {RT} Realtek - MEDIA - 6.0.9600.1\r\nok {NV}\r\nok {RT}\r\n"
    );
    let (mut s, dir) = system(shell(0, &text));
    let out = s.run("r1", &all(), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(
        s.runner.jobs[0],
        serde_json::json!({ "all": true, "ids": [] })
    );
    assert_eq!(
        out.tail.last().map(String::as_str),
        Some("Instalados: NVIDIA - Display - 32.0.15.6094, Realtek - MEDIA - 6.0.9600.1.")
    );

    let (mut s, dir) = system(shell(0, ""));
    let out = s.run("r1", &all(), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Ok);
    assert_eq!(
        out.tail.last().map(String::as_str),
        Some("Windows Update no ofrece ningún driver nuevo.")
    );

    let (mut s, dir) = system(shell(0, &format!("firmware {NV}\r\n")));
    let out = s.run("r1", &all(), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Ok);
    assert_eq!(
        out.tail.last().map(String::as_str),
        Some("Windows Update no ofrece ningún driver nuevo (el firmware no se instala aquí).")
    );
}

#[test]
fn installing_everything_lists_drivers_to_install_by_hand_without_failing() {
    let text = format!(
        "found {NV}\r\ntitle {NV} TP-LINK - Android Bootloader Interface\r\nfound {RT}\r\ntitle {RT} MediaTek - Ports\r\nmanual {NV} input\r\nmanual {RT} eula\r\n"
    );
    let (mut s, dir) = system(shell(0, &text));
    let out = s.run("r1", &all(), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(
        out.tail,
        [
            "Sin instalar, instálalos a mano: TP-LINK - Android Bootloader Interface (necesita que lo instales a mano desde Windows Update), MediaTek - Ports (hay que aceptar su licencia)."
        ]
    );
}

#[test]
fn drivers_windows_update_no_longer_offers_end_ok_with_a_clear_note() {
    let (mut s, dir) = system(shell(0, &format!("found {RT}\r\n")));
    let out = s.run("r1", &drivers(&[NV, GONE]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Ok);
    assert_eq!(
        out.tail.last().map(String::as_str),
        Some(
            "Windows Update ya no ofrece ninguno de los 2 drivers elegidos; puede que ya estén instalados."
        )
    );
}

#[test]
fn a_cut_short_install_keeps_what_it_managed() {
    let text = format!("found {NV}\r\ntitle {NV} NVIDIA - Display\r\nok {NV}\r\nreboot\r\n");
    let (mut s, dir) = system(Shell {
        timed_out: true,
        write: text.clone(),
        ..Shell::default()
    });
    let out = s.run("r1", &drivers(&[NV, RT]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Failed);
    let tail = out.tail.join("\n");
    assert!(tail.contains("min"), "{tail}");
    assert!(tail.contains("Instalados: NVIDIA - Display."), "{tail}");
    assert!(tail.contains("reiniciar"), "{tail}");

    let (mut s, dir) = system(shell(1, &text));
    let out = s.run("r1", &drivers(&[NV]), &attempt(&dir));
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(out.code, Some(1));
    let tail = out.tail.join("\n");
    assert!(tail.contains("Instalados: NVIDIA - Display."), "{tail}");
    assert!(tail.contains("reiniciar"), "{tail}");
}
