use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::Value;
use winosrust_core::args::{Cmd, SystemRoot};
use winosrust_core::catalog::Catalog;
use winosrust_core::plan::{Plan, Process, Step, StepAction};
use winosrust_core::rules::{Selection, TweakLevel};
use winosrust_core::run::{Event, Log, StepStatus};
use winosrust_core::state::{Mode, State, UndoEntry, UndoRecord, apply_event, undo_plan};
use winosrust_core::tweaks::{RESTORE_SCRIPT, TWEAKS_SCRIPT, TweakLevels, WINUTIL_FUNCTIONS};
use winosrust_worker::exec::{Attempt, Executor, Outcome};
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::system::{SCRIPTS, System, TWEAKS_JOB, TWEAKS_RESULT, WINUTIL_USED};

const POWERSHELL: &str = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";

#[derive(Default)]
struct Shell {
    code: Option<i32>,
    timed_out: bool,
    launch_error: bool,
    fail: Vec<String>,
    stop_after: Option<usize>,
    seen: Vec<Cmd>,
}

fn arg<'a>(cmd: &'a Cmd, name: &str) -> Option<&'a str> {
    let at = cmd.args.iter().position(|a| a == name)?;
    cmd.args.get(at + 1).map(String::as_str)
}

impl Runner for Shell {
    fn run(&mut self, cmd: &Cmd, _timeout: Duration) -> io::Result<CmdResult> {
        self.seen.push(cmd.clone());
        if self.launch_error {
            return Err(io::Error::other("no such file"));
        }
        if let (Some(job), Some(result)) = (arg(cmd, "-Job"), arg(cmd, "-Result")) {
            let job: Value = serde_json::from_slice(&fs::read(job)?).map_err(io::Error::other)?;
            let lines: Vec<String> = job["ids"]
                .as_array()
                .expect("ids")
                .iter()
                .filter_map(Value::as_str)
                .take(self.stop_after.unwrap_or(usize::MAX))
                .map(|id| {
                    let word = if self.fail.iter().any(|f| f == id) {
                        "failed"
                    } else {
                        "ok"
                    };
                    format!("{word} {id}\r\n")
                })
                .collect();
            fs::write(result, lines.concat())?;
        }
        Ok(CmdResult {
            code: self.code,
            tail: vec!["done".into()],
            timed_out: self.timed_out,
        })
    }
}

fn machine() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "tweaks-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("undo")).expect("undo");
    fs::create_dir_all(dir.join("runs").join("r1")).expect("run");
    dir
}

fn system(shell: Shell) -> (System<Shell>, PathBuf) {
    let dir = machine();
    let s = System::new(
        Catalog::embedded(),
        None,
        SystemRoot::new(r"C:\Windows").expect("root"),
        shell,
        dir.clone(),
    );
    (s, dir)
}

fn ok_shell() -> Shell {
    Shell {
        code: Some(0),
        ..Shell::default()
    }
}

fn step(id: &str, action: StepAction) -> Step {
    Step {
        id: id.into(),
        phase: 2,
        process: Process::Worker,
        action,
        deps: vec![],
    }
}

fn tweaks(level: TweakLevel) -> Step {
    step("tweaks", StepAction::Tweaks(level))
}

fn run(s: &mut System<Shell>, dir: &Path, step: &Step) -> Outcome {
    let attempt = Attempt::new(dir.join("runs").join("r1").join("attempts"), &step.id);
    s.run("r1", step, &attempt)
}

fn scripts(dir: &Path) -> PathBuf {
    dir.join("runs").join("r1").join(SCRIPTS)
}

fn level_ids(level: TweakLevel) -> Vec<String> {
    TweakLevels::embedded()
        .level(level)
        .iter()
        .map(|t| t.id.clone())
        .collect()
}

fn undo_ids(out: &Outcome, want: bool) -> Vec<String> {
    out.undo
        .iter()
        .filter_map(|e| match e {
            UndoEntry::Tweaks { ids, undoable, .. } if *undoable == want => Some(ids.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

#[test]
fn the_restore_point_runs_the_embedded_script_from_the_run_folder() {
    let (mut s, dir) = system(ok_shell());
    let out = run(&mut s, &dir, &step("restore", StepAction::RestorePoint));
    assert_eq!((out.status, out.code), (StepStatus::Ok, Some(0)));
    assert!(out.undo.is_empty());
    let cmd = &s.runner.seen[0];
    assert_eq!(cmd.program, POWERSHELL);
    let script = scripts(&dir).join("restore.ps1");
    assert_eq!(arg(cmd, "-File"), script.to_str());
    assert_eq!(fs::read_to_string(&script).expect("script"), RESTORE_SCRIPT);
    assert!(cmd.args.iter().any(|a| a == "-NoProfile"));
}

#[test]
fn a_restore_point_that_cannot_be_made_fails_with_a_reason() {
    let (mut s, dir) = system(Shell {
        code: Some(1),
        ..Shell::default()
    });
    let out = run(&mut s, &dir, &step("restore", StepAction::RestorePoint));
    assert_eq!((out.status, out.code), (StepStatus::Failed, Some(1)));
    assert!(
        out.tail
            .iter()
            .any(|l| l.contains("Protección del sistema")),
        "{:?}",
        out.tail
    );
    let (mut s, dir) = system(Shell {
        launch_error: true,
        ..Shell::default()
    });
    let out = run(&mut s, &dir, &step("restore", StepAction::RestorePoint));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.tail.iter().any(|l| l.contains("no such file")));
}

#[test]
fn tweaks_apply_the_level_with_the_copied_winutil_functions() {
    let (mut s, dir) = system(ok_shell());
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Medio));
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    let cmd = &s.runner.seen[0];
    assert_eq!(cmd.program, POWERSHELL);
    let folder = scripts(&dir);
    assert_eq!(arg(cmd, "-File"), folder.join("tweaks.ps1").to_str());
    assert_eq!(arg(cmd, "-Job"), folder.join(TWEAKS_JOB).to_str());
    assert_eq!(arg(cmd, "-Result"), folder.join(TWEAKS_RESULT).to_str());
    assert_eq!(arg(cmd, "-Logs"), dir.join("runs").join("r1").to_str());
    assert!(!cmd.args.iter().any(|a| a == "-Undo"));
    assert_eq!(
        fs::read_to_string(folder.join("tweaks.ps1")).expect("tweaks.ps1"),
        TWEAKS_SCRIPT
    );
    for (name, text) in WINUTIL_FUNCTIONS {
        let copied = fs::read_to_string(folder.join("winutil").join(name)).expect(name);
        assert_eq!(&copied, text, "{name}");
    }
    let job: Value =
        serde_json::from_slice(&fs::read(folder.join(TWEAKS_JOB)).expect("job")).expect("json");
    let ids: Vec<&str> = job["ids"]
        .as_array()
        .expect("ids")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(ids, level_ids(TweakLevel::Medio));
    assert_eq!(ids.len(), 10);
    let services = job["tweaks"]["WPFTweaksServices"]["service"].to_string();
    assert!(!services.contains("SharedAccess"), "{services}");
}

#[test]
fn applied_tweaks_leave_undo_entries_and_the_winutil_definitions() {
    let (mut s, dir) = system(ok_shell());
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Medio));
    let mut undoable = level_ids(TweakLevel::Medio);
    undoable.retain(|id| id != "WPFTweaksDeleteTempFiles");
    assert_eq!(undo_ids(&out, true), undoable);
    assert_eq!(undo_ids(&out, false), ["WPFTweaksDeleteTempFiles"]);
    assert!(out.undo.iter().all(|e| matches!(
        e,
        UndoEntry::Tweaks { run, step, winutil, .. }
            if run == "r1" && step == "tweaks" && winutil == "26.12.13"
    )));
    let used: Value = serde_json::from_slice(
        &fs::read(dir.join("undo").join(WINUTIL_USED)).expect("winutil-used.json"),
    )
    .expect("json");
    let kept = used["26.12.13"].as_object().expect("version");
    assert_eq!(kept.len(), 10);
    assert!(kept["WPFTweaksDisableExplorerAutoDiscovery"]["UndoScript"].is_array());

    let medio = Selection {
        tweak_level: Some(TweakLevel::Medio),
        ..Selection::default()
    };
    let plan = Plan {
        steps: vec![tweaks(TweakLevel::Medio)],
        ..Plan::default()
    };
    let event = Event {
        t: 1,
        boot: "b1".into(),
        step: "tweaks".into(),
        status: out.status,
        code: out.code,
        ms: 1,
        tail: out.tail.clone(),
        undo: out.undo.clone(),
    };
    let mut state = State::new(Mode::Installed, "0.1.0", medio);
    let mut record = UndoRecord::new();
    let log = Log::from_events(std::slice::from_ref(&event));
    apply_event(
        &mut state,
        &mut record,
        &Catalog::embedded(),
        &plan,
        &log,
        Process::Worker,
        "r1",
        &event,
    )
    .expect("apply");
    assert_eq!(state.applied.tweak_level, Some(TweakLevel::Medio));
    assert_eq!(state.tweaks.len(), 10);
    let undo = undo_plan(&record);
    assert_eq!((undo.steps.len(), undo.cannot.len()), (1, 1));
}

#[test]
fn a_tweak_that_fails_fails_the_step_and_keeps_undo_for_the_rest() {
    let (mut s, dir) = system(Shell {
        code: Some(1),
        fail: vec!["WPFTweaksLocation".into()],
        ..Shell::default()
    });
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Medio));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(
        out.tail.iter().any(|l| l.contains("Ubicación apagada")),
        "{:?}",
        out.tail
    );
    let undone = undo_ids(&out, true);
    assert_eq!(undone.len(), 8);
    assert!(!undone.contains(&"WPFTweaksLocation".to_owned()));
}

#[test]
fn a_run_cut_short_only_records_what_finished() {
    let (mut s, dir) = system(Shell {
        code: Some(0),
        stop_after: Some(2),
        ..Shell::default()
    });
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Basico));
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(
        undo_ids(&out, true),
        ["WPFTweaksConsumerFeatures", "WPFTweaksWPBT"]
    );
    let (mut s, dir) = system(Shell {
        timed_out: true,
        stop_after: Some(1),
        ..Shell::default()
    });
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Basico));
    assert_eq!((out.status, out.code), (StepStatus::Failed, None));
    assert!(out.tail.iter().any(|l| l.contains("tiempo")));
    assert_eq!(undo_ids(&out, true), ["WPFTweaksConsumerFeatures"]);
}

#[test]
fn a_result_left_by_an_earlier_attempt_is_not_trusted() {
    let (mut s, dir) = system(Shell {
        launch_error: true,
        ..Shell::default()
    });
    let folder = scripts(&dir);
    fs::create_dir_all(&folder).expect("scripts");
    let stale: String = level_ids(TweakLevel::Basico)
        .iter()
        .map(|id| format!("ok {id}\n"))
        .collect();
    fs::write(folder.join(TWEAKS_RESULT), stale).expect("stale");
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Basico));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
}

#[test]
fn earlier_winutil_definitions_are_kept_and_a_damaged_file_stops_the_step() {
    let (mut s, dir) = system(ok_shell());
    let used = dir.join("undo").join(WINUTIL_USED);
    fs::write(
        &used,
        r#"{"25.01.01": {"WPFTweaksOld": {"UndoScript": ["x"]}}}"#,
    )
    .expect("old");
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Basico));
    assert_eq!(out.status, StepStatus::Ok);
    let kept: Value = serde_json::from_slice(&fs::read(&used).expect("used")).expect("json");
    assert!(kept["25.01.01"]["WPFTweaksOld"].is_object());
    assert_eq!(kept["26.12.13"].as_object().expect("new").len(), 4);

    let (mut s, dir) = system(ok_shell());
    fs::write(dir.join("undo").join(WINUTIL_USED), "{not json").expect("damaged");
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Basico));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(s.runner.seen.is_empty());
}
