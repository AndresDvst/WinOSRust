use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::Value;
use winosrust_core::args::{Cmd, SystemRoot, WinPath};
use winosrust_core::catalog::Catalog;
use winosrust_core::plan::{Plan, Process, Step, StepAction};
use winosrust_core::rules::{Selection, TweakLevel};
use winosrust_core::run::{Event, Log, StepStatus};
use winosrust_core::state::{Mode, State, UndoEntry, UndoRecord, apply_event, undo_plan};
use winosrust_core::tweaks::{
    Pass, RESTORE_SCRIPT, TWEAKS_SCRIPT, TweakLevels, WINUTIL_FUNCTIONS, WINUTIL_TWEAKS,
    definitions,
};
use winosrust_worker::exec::{Attempt, Executor, Outcome};
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::system::{SCRIPTS, System, TWEAKS_JOB, TWEAKS_RESULT, WINUTIL_USED};

const POWERSHELL: &str = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
const WINGET: &str = r"C:\Program Files\WindowsApps\Microsoft.DesktopAppInstaller_1.25.390.0_x64__8wekyb3d8bbwe\winget.exe";
const MODULES: &str = "$env:PSModulePath = \"$PSHOME\\Modules\"";

#[derive(Default)]
struct Shell {
    code: Option<i32>,
    timed_out: bool,
    launch_error: bool,
    fail: Vec<String>,
    stop_after: Option<usize>,
    result_dir: bool,
    no_defender: Vec<String>,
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
            let mut lines = String::new();
            for (n, id) in job["ids"]
                .as_array()
                .expect("ids")
                .iter()
                .filter_map(Value::as_str)
                .enumerate()
            {
                lines.push_str(&format!("start {id}\r\n"));
                if self.no_defender.iter().any(|f| f == id) {
                    lines.push_str(&format!("nodefender {id}\r\nnodefender {id}\r\n"));
                }
                if self.stop_after.is_some_and(|stop| n >= stop) {
                    break;
                }
                let word = if self.fail.iter().any(|f| f == id) {
                    "failed"
                } else {
                    "ok"
                };
                lines.push_str(&format!("{word} {id}\r\n"));
            }
            if self.result_dir {
                fs::create_dir_all(result)?;
            } else {
                fs::write(result, lines)?;
            }
        }
        Ok(CmdResult {
            code: self.code,
            tail: vec!["done".into()],
            timed_out: self.timed_out,
        })
    }
}

fn folder() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "tweaks-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("runs").join("r1")).expect("run");
    dir
}

fn machine() -> PathBuf {
    let dir = folder();
    fs::create_dir_all(dir.join("undo")).expect("undo");
    dir
}

fn system_in(shell: Shell, dir: PathBuf) -> System<Shell> {
    System::new(
        Catalog::embedded(),
        Some(WinPath::new(WINGET).expect("winget")),
        SystemRoot::new(r"C:\Windows").expect("root"),
        shell,
        dir,
    )
}

fn system(shell: Shell) -> (System<Shell>, PathBuf) {
    let dir = machine();
    (system_in(shell, dir.clone()), dir)
}

fn ok_shell() -> Shell {
    Shell {
        code: Some(0),
        ..Shell::default()
    }
}

fn step(id: &str, process: Process, action: StepAction) -> Step {
    Step {
        id: id.into(),
        phase: 2,
        process,
        action,
        deps: vec![],
    }
}

fn tweaks(level: TweakLevel) -> Step {
    step("tweaks", Process::Worker, StepAction::Tweaks(level))
}

fn user_tweaks(level: TweakLevel) -> Step {
    step("tweaks-user", Process::User, StepAction::TweaksUser(level))
}

fn restore() -> Step {
    step("restore", Process::Worker, StepAction::RestorePoint)
}

fn run(s: &mut System<Shell>, dir: &Path, step: &Step) -> Outcome {
    let attempt = Attempt::new(dir.join("runs").join("r1").join("attempts"), &step.id);
    s.run("r1", step, &attempt)
}

fn scripts(dir: &Path) -> PathBuf {
    dir.join("runs").join("r1").join(SCRIPTS)
}

fn pass_ids(level: TweakLevel, pass: Pass) -> Vec<String> {
    let defs = definitions(WINUTIL_TWEAKS).expect("tweaks.json");
    let job = TweakLevels::embedded()
        .job(&defs, level, pass)
        .expect("job");
    job["ids"]
        .as_array()
        .expect("ids")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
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

fn read_job(dir: &Path) -> Value {
    serde_json::from_slice(&fs::read(scripts(dir).join(TWEAKS_JOB)).expect("job")).expect("json")
}

#[test]
fn both_scripts_first_reset_the_module_path_to_the_system_one() {
    let first = |text: &str| {
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .find(|l| {
                !(l.starts_with("param(")
                    || l.starts_with("[Parameter")
                    || l.starts_with("[switch]")
                    || *l == ")")
            })
            .map(str::to_owned)
    };
    assert_eq!(first(RESTORE_SCRIPT).as_deref(), Some(MODULES));
    assert_eq!(first(TWEAKS_SCRIPT).as_deref(), Some(MODULES));
    assert!(TWEAKS_SCRIPT.contains("function winget"));
}

#[test]
fn a_missing_defender_cmdlet_is_a_warning_and_not_a_failed_tweak() {
    let hook = TWEAKS_SCRIPT
        .split("$ExecutionContext.InvokeCommand.CommandNotFoundAction = {")
        .nth(1)
        .and_then(|rest| rest.split("\n$sync").next())
        .expect("the script answers commands that are not found");
    assert!(hook.contains("$Name -match '^(Get|Set|Add|Remove|Update|Start)-Mp[A-Z]'"));
    assert!(hook.contains("-not (Get-Service -Name 'WinDefend' -ErrorAction SilentlyContinue)"));
    assert!(hook.contains("\"nodefender $global:WinOSRustTweak\""));
    assert!(hook.contains("$Lookup.CommandScriptBlock"));
    assert!(hook.contains("Write-WinUtilLog -Level 'WARN'"));
    assert!(!hook.contains("'ERROR'"));
    let loop_at = TWEAKS_SCRIPT.find("foreach ($id in $ids)").expect("loop");
    let hook_at = TWEAKS_SCRIPT.find("CommandNotFoundAction").expect("hook");
    assert!(hook_at < loop_at);
    assert!(TWEAKS_SCRIPT[loop_at..].contains("$global:WinOSRustTweak = $id"));
}

#[test]
fn a_tweak_whose_defender_part_was_skipped_says_so_in_the_tail() {
    let levels = TweakLevels::embedded();
    let machine = pass_ids(TweakLevel::Medio, Pass::Machine);
    let name = |id: &str| {
        levels
            .level(TweakLevel::Medio)
            .into_iter()
            .find(|t| t.id == id)
            .map(|t| t.name.clone())
            .expect("name")
    };
    let note = format!(
        "Defender no está en este PC: se saltó su parte de «{}».",
        name(&machine[0])
    );
    let (mut s, dir) = system(Shell {
        code: Some(0),
        no_defender: vec![machine[0].clone()],
        ..Shell::default()
    });
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Medio));
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(out.tail, ["done".to_owned(), note.clone()]);

    let (mut s, dir) = system(Shell {
        code: Some(1),
        no_defender: vec![machine[0].clone()],
        fail: vec![machine[1].clone()],
        ..Shell::default()
    });
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Medio));
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(out.tail.iter().filter(|l| **l == note).count(), 1);
    assert_eq!(
        out.tail.last(),
        Some(&format!("No se aplicaron: {}.", name(&machine[1])))
    );
}

#[test]
fn the_restore_point_runs_the_embedded_script_from_the_run_folder() {
    let (mut s, dir) = system(ok_shell());
    let out = run(&mut s, &dir, &restore());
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
    let out = run(&mut s, &dir, &restore());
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
    let out = run(&mut s, &dir, &restore());
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.tail.iter().any(|l| l.contains("no such file")));
}

#[test]
fn the_elevated_pass_runs_only_its_part_with_the_resolved_winget() {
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
    let job = read_job(&dir);
    assert_eq!(job["pass"], "machine");
    assert_eq!(job["winget"], WINGET);
    let ids: Vec<&str> = job["ids"]
        .as_array()
        .expect("ids")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(ids, pass_ids(TweakLevel::Medio, Pass::Machine));
    assert_eq!(ids.len(), 7);
    let text = job["tweaks"].to_string();
    assert!(!text.contains("HKCU"), "{text}");
    assert!(!text.contains("SharedAccess"), "{text}");
}

#[test]
fn the_user_pass_runs_from_the_user_folder_and_keeps_no_machine_files() {
    let (mut admin, machine_dir) = system(ok_shell());
    run(&mut admin, &machine_dir, &tweaks(TweakLevel::Medio));
    let dir = folder();
    let mut s = system_in(ok_shell(), dir.clone());
    s.machine = Some(machine_dir);
    let out = run(&mut s, &dir, &user_tweaks(TweakLevel::Medio));
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    let cmd = &s.runner.seen[0];
    assert_eq!(arg(cmd, "-File"), scripts(&dir).join("tweaks.ps1").to_str());
    let job = read_job(&dir);
    assert_eq!(job["pass"], "user");
    let ids: Vec<&str> = job["ids"]
        .as_array()
        .expect("ids")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(ids, pass_ids(TweakLevel::Medio, Pass::User));
    assert!(!dir.join("undo").exists());
    assert!(out.undo.iter().all(|e| e.step() == "tweaks-user"));
    assert_eq!(undo_ids(&out, false), ["WPFTweaksDeleteTempFiles"]);
}

#[test]
fn applied_tweaks_leave_undo_entries_and_the_definitions_of_both_passes() {
    let (mut s, dir) = system(ok_shell());
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Medio));
    assert_eq!(
        undo_ids(&out, true),
        pass_ids(TweakLevel::Medio, Pass::Machine)
    );
    assert!(undo_ids(&out, false).is_empty());
    assert!(out.undo.iter().all(|e| matches!(
        e,
        UndoEntry::Tweaks { run, step, winutil, .. }
            if run == "r1" && step == "tweaks" && winutil == "26.12.13"
    )));
    let used: Value = serde_json::from_slice(
        &fs::read(dir.join("undo").join(WINUTIL_USED)).expect("winutil-used.json"),
    )
    .expect("json");
    let kept = &used["26.12.13"];
    assert_eq!(kept["machine"].as_object().map(|m| m.len()), Some(7));
    assert_eq!(kept["user"].as_object().map(|m| m.len()), Some(4));
    assert!(kept["user"]["WPFTweaksDisableExplorerAutoDiscovery"]["UndoScript"].is_array());

    let user_dir = folder();
    let mut gui = system_in(ok_shell(), user_dir.clone());
    gui.machine = Some(dir.clone());
    let user_out = run(&mut gui, &user_dir, &user_tweaks(TweakLevel::Medio));

    let medio = Selection {
        tweak_level: Some(TweakLevel::Medio),
        ..Selection::default()
    };
    let plan = Plan {
        steps: vec![tweaks(TweakLevel::Medio), user_tweaks(TweakLevel::Medio)],
        ..Plan::default()
    };
    let event = |step: &str, out: &Outcome| Event {
        t: 1,
        boot: "b1".into(),
        step: step.into(),
        status: out.status,
        code: out.code,
        ms: 1,
        tail: out.tail.clone(),
        undo: out.undo.clone(),
    };
    let events = [event("tweaks", &out), event("tweaks-user", &user_out)];
    let mut state = State::new(Mode::Installed, "0.1.0", medio);
    let mut record = UndoRecord::new();
    let log = Log::from_events(events.iter());
    for (e, from) in events.iter().zip([Process::Worker, Process::User]) {
        apply_event(
            &mut state,
            &mut record,
            &Catalog::embedded(),
            &plan,
            &log,
            from,
            "r1",
            e,
        )
        .expect("apply");
    }
    assert_eq!(state.applied.tweak_level, Some(TweakLevel::Medio));
    assert_eq!(state.tweaks.len(), 10);
    let from: Vec<Process> = record.recorded().iter().map(|r| r.from).collect();
    assert_eq!(from, [Process::Worker, Process::User, Process::User]);
    record.sign(0, "S-1-5-21-1000");
    let undo = undo_plan(&record, Some("S-1-5-21-1000"));
    assert_eq!((undo.steps.len(), undo.cannot.len()), (2, 1));
}

#[test]
fn a_tweak_that_fails_fails_the_step_but_stays_undoable() {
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
    assert_eq!(
        undo_ids(&out, true),
        pass_ids(TweakLevel::Medio, Pass::Machine)
    );
}

#[test]
fn a_run_cut_short_records_every_tweak_that_started() {
    let machine = pass_ids(TweakLevel::Basico, Pass::Machine);
    let (mut s, dir) = system(Shell {
        code: Some(0),
        stop_after: Some(2),
        ..Shell::default()
    });
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Basico));
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(undo_ids(&out, true), machine[..3]);
    let (mut s, dir) = system(Shell {
        timed_out: true,
        stop_after: Some(1),
        ..Shell::default()
    });
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Basico));
    assert_eq!((out.status, out.code), (StepStatus::Failed, None));
    assert!(out.tail.iter().any(|l| l.contains("tiempo")));
    assert_eq!(undo_ids(&out, true), machine[..2]);
}

#[test]
fn a_result_left_by_an_earlier_attempt_is_not_trusted() {
    let (mut s, dir) = system(Shell {
        launch_error: true,
        ..Shell::default()
    });
    let folder = scripts(&dir);
    fs::create_dir_all(&folder).expect("scripts");
    let stale: String = pass_ids(TweakLevel::Basico, Pass::Machine)
        .iter()
        .map(|id| format!("start {id}\nok {id}\n"))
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
        r#"{"25.01.01": {"machine": {"WPFTweaksOld": {"UndoScript": ["x"]}}, "user": {}}}"#,
    )
    .expect("old");
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Basico));
    assert_eq!(out.status, StepStatus::Ok);
    let kept: Value = serde_json::from_slice(&fs::read(&used).expect("used")).expect("json");
    assert!(kept["25.01.01"]["machine"]["WPFTweaksOld"].is_object());
    assert_eq!(
        kept["26.12.13"]["machine"].as_object().expect("new").len(),
        4
    );

    for damaged in [
        "{not json",
        r#"{"26.12.13": []}"#,
        r#"{"26.12.13": {"machine": 1}}"#,
    ] {
        let (mut s, dir) = system(ok_shell());
        fs::write(dir.join("undo").join(WINUTIL_USED), damaged).expect("damaged");
        let out = run(&mut s, &dir, &tweaks(TweakLevel::Basico));
        assert_eq!(out.status, StepStatus::Failed, "{damaged}");
        assert!(s.runner.seen.is_empty(), "{damaged}");
    }
}

#[test]
fn an_unreadable_result_still_leaves_every_id_for_undo() {
    let (mut s, dir) = system(Shell {
        code: Some(0),
        result_dir: true,
        ..Shell::default()
    });
    let out = run(&mut s, &dir, &tweaks(TweakLevel::Medio));
    assert_eq!(out.status, StepStatus::Failed);
    let mut want = pass_ids(TweakLevel::Medio, Pass::Machine);
    let mut kept = undo_ids(&out, true);
    kept.extend(undo_ids(&out, false));
    want.sort();
    kept.sort();
    assert_eq!(kept, want);
    assert!(
        out.tail
            .iter()
            .any(|l| l.contains("No se pudo leer el resultado") && l.contains("deshacer")),
        "{:?}",
        out.tail
    );
}

#[test]
fn the_user_pass_applies_nothing_when_the_admin_pass_did_not_keep_its_undo() {
    let saved_only_machine = r#"{"26.12.13": {"machine": {}}}"#;
    for used in [None, Some("{not json"), Some(saved_only_machine)] {
        let machine_dir = machine();
        if let Some(text) = used {
            fs::write(machine_dir.join("undo").join(WINUTIL_USED), text).expect("used");
        }
        let dir = folder();
        let mut s = system_in(ok_shell(), dir.clone());
        s.machine = Some(machine_dir);
        let out = run(&mut s, &dir, &user_tweaks(TweakLevel::Medio));
        assert_eq!(out.status, StepStatus::Failed, "{used:?}");
        assert!(s.runner.seen.is_empty(), "{used:?}");
        assert!(out.undo.is_empty(), "{used:?}");
        assert!(!scripts(&dir).join(TWEAKS_JOB).exists(), "{used:?}");
        assert_eq!(
            out.tail,
            [
                "No se aplicaron los ajustes de tu usuario: la parte de administrador no guardó cómo deshacerlos."
            ]
        );
    }
    let dir = folder();
    let mut s = system_in(ok_shell(), dir.clone());
    let out = run(&mut s, &dir, &user_tweaks(TweakLevel::Medio));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(s.runner.seen.is_empty());
}

#[test]
fn the_user_pass_applies_nothing_when_only_an_earlier_run_kept_the_undo() {
    let (mut admin, machine_dir) = system(ok_shell());
    let earlier = machine_dir.join("runs").join("r0");
    fs::create_dir_all(&earlier).expect("r0");
    let attempt = Attempt::new(earlier.join("attempts"), "tweaks");
    let first = admin.run("r0", &tweaks(TweakLevel::Medio), &attempt);
    assert_eq!(first.status, StepStatus::Ok, "{:?}", first.tail);
    assert!(machine_dir.join("undo").join(WINUTIL_USED).is_file());
    assert!(!scripts(&machine_dir).join(TWEAKS_RESULT).exists());

    let dir = folder();
    let mut s = system_in(ok_shell(), dir.clone());
    s.machine = Some(machine_dir);
    let out = run(&mut s, &dir, &user_tweaks(TweakLevel::Medio));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(s.runner.seen.is_empty());
    assert!(out.undo.is_empty());
    assert!(!scripts(&dir).join(TWEAKS_JOB).exists());
    assert_eq!(
        out.tail,
        [
            "No se aplicaron los ajustes de tu usuario: la parte de administrador no guardó cómo deshacerlos."
        ]
    );
}
