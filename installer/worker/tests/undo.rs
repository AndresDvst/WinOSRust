use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use winosrust_core::args::{Cmd, SystemRoot};
use winosrust_core::catalog::{Hive, RegType, WinrustComponent};
use winosrust_core::plan::Process;
use winosrust_core::rules::{Selection, TweakLevel};
use winosrust_core::state::{Mode, State, UndoEntry, UndoRecord};
use winosrust_core::undo::{ASSOC_POLICY_KEY, ASSOC_POLICY_VALUE, UndoResult};
use winosrust_worker::WorkerError;
use winosrust_worker::files::{record_path, state_path};
use winosrust_worker::lock::Lock;
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::undo::{
    LAUNCHER, UNDO_RESULT, USER_RESULT, Undoer, Values, undo_machine, undo_user,
};

const WINUTIL: &str = "26.12.13";
const IFEO: &str =
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";
const RT: &str = "rtaskmgr-win32";

#[derive(Default)]
struct Shell {
    rollback: i32,
    fail: Vec<String>,
    seen: Vec<Cmd>,
}

fn arg<'a>(cmd: &'a Cmd, name: &str) -> Option<&'a str> {
    let at = cmd.args.iter().position(|a| a == name)?;
    cmd.args.get(at + 1).map(String::as_str)
}

impl Runner for Shell {
    fn run(&mut self, cmd: &Cmd, _timeout: Duration) -> io::Result<CmdResult> {
        self.seen.push(cmd.clone());
        let mut code = 0;
        if let (Some(job), Some(result)) = (arg(cmd, "-Job"), arg(cmd, "-Result")) {
            let job: Value = serde_json::from_slice(&fs::read(job)?).map_err(io::Error::other)?;
            let mut lines = String::new();
            for id in job["ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let word = if self.fail.iter().any(|f| f == id) {
                    code = 1;
                    "failed"
                } else {
                    "ok"
                };
                lines.push_str(&format!("start {id}\r\n{word} {id}\r\n"));
            }
            fs::write(result, lines)?;
        } else if cmd.args.first().is_some_and(|a| a == "rollback") {
            code = self.rollback;
        }
        Ok(CmdResult {
            code: Some(code),
            tail: vec![format!("exit {code}")],
            timed_out: false,
        })
    }
}

type Key = (String, String, String);

#[derive(Default)]
struct Hives {
    values: BTreeMap<Key, String>,
    writes: Vec<(Key, Option<String>)>,
}

fn key(hive: Hive, key: &str, name: &str) -> Key {
    (
        format!("{hive:?}"),
        key.to_ascii_lowercase(),
        name.to_ascii_lowercase(),
    )
}

impl Values for Hives {
    fn read(&self, hive: Hive, k: &str, name: &str) -> io::Result<Option<String>> {
        Ok(self.values.get(&key(hive, k, name)).cloned())
    }

    fn write(
        &mut self,
        hive: Hive,
        k: &str,
        name: &str,
        _: RegType,
        value: &str,
    ) -> io::Result<()> {
        self.values.insert(key(hive, k, name), value.to_owned());
        self.writes
            .push((key(hive, k, name), Some(value.to_owned())));
        Ok(())
    }

    fn delete(&mut self, hive: Hive, k: &str, name: &str) -> io::Result<()> {
        self.values.remove(&key(hive, k, name));
        self.writes.push((key(hive, k, name), None));
        Ok(())
    }
}

fn folder(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "undo-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("dir");
    dir
}

struct Machine {
    machine: PathBuf,
    user: PathBuf,
    appdata: PathBuf,
}

fn machine(name: &str) -> Machine {
    let dir = folder(name);
    let m = Machine {
        machine: dir.join("ProgramData"),
        user: dir.join("Local").join("WinOSRust"),
        appdata: dir.join("Roaming"),
    };
    let undo = m.machine.join("undo");
    fs::create_dir_all(&undo).expect("undo");
    fs::create_dir_all(&m.user).expect("user");
    fs::create_dir_all(&m.appdata).expect("appdata");
    let def = |id: &str| json!({ "Content": id, "registry": [] });
    let used = json!({ WINUTIL: {
        "machine": { "WPFTweaksTele": def("tele"), "WPFTweaksLocation": def("loc") },
        "user": { "WPFTweaksEndTaskOnTaskbar": def("end") },
    }});
    fs::write(undo.join("winutil-used.json"), used.to_string()).expect("used");
    fs::write(undo.join(LAUNCHER), b"MZ").expect("launcher");
    fs::write(undo.join("assoc-before.xml"), "<DefaultAssociations/>").expect("xml");
    m
}

fn tweaks(step: &str, ids: &[&str]) -> UndoEntry {
    UndoEntry::Tweaks {
        run: "r1".into(),
        step: step.into(),
        ids: ids.iter().map(|id| (*id).to_owned()).collect(),
        winutil: WINUTIL.into(),
        undoable: true,
    }
}

fn piece() -> UndoEntry {
    UndoEntry::Winrust {
        run: "r1".into(),
        step: format!("winrust:{RT}"),
        component: WinrustComponent::RtaskmgrWin32,
    }
}

fn reg(hive: Hive, k: &str, before: Option<&str>) -> UndoEntry {
    UndoEntry::Registry {
        run: "r1".into(),
        step: format!("claim:{RT}"),
        hive,
        key: k.into(),
        name: "Debugger".into(),
        value_type: RegType::Sz,
        before: before.map(str::to_owned),
        after: Some("rtaskmgr.exe".into()),
        owner: RT.into(),
        target: None,
    }
}

fn file(path: &str, before: Option<&str>) -> UndoEntry {
    UndoEntry::File {
        run: "r1".into(),
        step: format!("post:{RT}"),
        path: path.into(),
        before: before.map(str::to_owned),
        owner: RT.into(),
        target: None,
    }
}

fn assoc() -> UndoEntry {
    UndoEntry::Assoc {
        run: "r1".into(),
        step: "assoc".into(),
        before: "assoc-before.xml".into(),
    }
}

fn save(m: &Machine, entries: &[(Process, UndoEntry)]) {
    let mut record = UndoRecord::new();
    for (from, entry) in entries {
        record.push(*from, entry.clone());
    }
    fs::write(record_path(&m.machine), record.to_bytes().expect("record")).expect("write");
    let mut state = State::new(Mode::Installed, "0.1.0", Selection::default());
    state.tweaks = vec!["WPFTweaksTele".into(), "WPFTweaksEndTaskOnTaskbar".into()];
    state.applied.tweak_level = Some(TweakLevel::Basico);
    state.winrust = [RT.to_owned()].into();
    fs::write(state_path(&m.machine), state.to_bytes().expect("state")).expect("write");
}

fn root() -> SystemRoot {
    SystemRoot::new(r"C:\Windows").expect("root")
}

fn undoer(m: &Machine, pass: Process, shell: Shell, hives: Hives) -> Undoer<Shell, Hives> {
    let work = match pass {
        Process::Worker => m.machine.join("undo-run"),
        Process::User => m.user.join("undo"),
    };
    Undoer {
        runner: shell,
        values: hives,
        root: root(),
        winget: None,
        machine: m.machine.clone(),
        work,
        pass,
        roots: vec![("%APPDATA%\\", m.appdata.clone())],
    }
}

fn record(m: &Machine) -> Vec<UndoEntry> {
    UndoRecord::from_bytes(&fs::read(record_path(&m.machine)).expect("record"))
        .expect("record")
        .entries()
}

fn state(m: &Machine) -> State {
    State::from_bytes(&fs::read(state_path(&m.machine)).expect("state")).expect("state")
}

fn oks(results: &[UndoResult]) -> Vec<(&str, bool)> {
    results
        .iter()
        .map(|r| (r.entry.entry.step(), r.ok))
        .collect()
}

#[test]
fn the_elevated_pass_goes_in_reverse_and_keeps_going_after_a_failure() {
    let m = machine("elevated");
    save(
        &m,
        &[
            (Process::Worker, tweaks("tweaks", &["WPFTweaksTele"])),
            (Process::Worker, piece()),
            (Process::Worker, reg(Hive::Hklm, IFEO, None)),
            (Process::Worker, assoc()),
        ],
    );
    let mut hives = Hives::default();
    hives
        .values
        .insert(key(Hive::Hklm, IFEO, "Debugger"), "rtaskmgr.exe".into());
    let shell = Shell {
        rollback: 1,
        ..Shell::default()
    };
    let mut u = undoer(&m, Process::Worker, shell, hives);
    let results = undo_machine(&m.machine, &m.user, &mut u).expect("undo");
    assert_eq!(
        oks(&results),
        [
            ("assoc", true),
            ("claim:rtaskmgr-win32", true),
            ("winrust:rtaskmgr-win32", false),
            ("tweaks", true),
        ]
    );
    let xml = m.machine.join("undo").join("assoc-before.xml");
    assert_eq!(
        u.values.writes,
        [
            (
                key(Hive::Hklm, ASSOC_POLICY_KEY, ASSOC_POLICY_VALUE),
                Some(xml.to_string_lossy().into_owned())
            ),
            (key(Hive::Hklm, IFEO, "Debugger"), None),
        ]
    );
    let [rollback, script] = u.runner.seen.as_slice() else {
        panic!("{:?}", u.runner.seen);
    };
    assert_eq!(
        rollback.program,
        m.machine.join("undo").join(LAUNCHER).to_string_lossy()
    );
    assert_eq!(rollback.args, ["rollback", "--yes"]);
    assert!(script.args.iter().any(|a| a == "-Undo"), "{script:?}");
    let job: Value =
        serde_json::from_slice(&fs::read(arg(script, "-Job").expect("job")).expect("job"))
            .expect("job");
    assert_eq!(job["ids"], json!(["WPFTweaksTele"]));
    assert_eq!(job["tweaks"]["WPFTweaksTele"]["Content"], "tele");
    assert_eq!(record(&m), [piece()]);
    let s = state(&m);
    assert_eq!(s.tweaks, ["WPFTweaksEndTaskOnTaskbar"]);
    assert_eq!(s.applied.tweak_level, None);
    assert_eq!(s.winrust, [RT.to_owned()].into());
    let written: Vec<UndoResult> =
        serde_json::from_slice(&fs::read(m.machine.join(UNDO_RESULT)).expect("result"))
            .expect("result");
    assert_eq!(written, results);
}

#[test]
fn the_elevated_pass_only_takes_ids_kept_for_its_own_pass() {
    let m = machine("ids");
    save(
        &m,
        &[(
            Process::Worker,
            tweaks("tweaks", &["WPFTweaksEndTaskOnTaskbar"]),
        )],
    );
    let mut u = undoer(&m, Process::Worker, Shell::default(), Hives::default());
    let results = undo_machine(&m.machine, &m.user, &mut u).expect("undo");
    assert_eq!(oks(&results), [("tweaks", false)]);
    assert!(u.runner.seen.is_empty());
    assert_eq!(record(&m).len(), 1);
}

#[test]
fn a_value_changed_since_is_left_alone_and_undoing_twice_changes_nothing() {
    let m = machine("twice");
    save(
        &m,
        &[
            (Process::Worker, piece()),
            (Process::Worker, reg(Hive::Hklm, IFEO, Some("old.exe"))),
        ],
    );
    let mut hives = Hives::default();
    hives
        .values
        .insert(key(Hive::Hklm, IFEO, "Debugger"), "someone-else.exe".into());
    let mut u = undoer(&m, Process::Worker, Shell::default(), hives);
    let results = undo_machine(&m.machine, &m.user, &mut u).expect("undo");
    assert!(results.iter().all(|r| r.ok), "{results:?}");
    assert!(u.values.writes.is_empty());
    assert!(
        results[0]
            .tail
            .iter()
            .any(|l| l.contains("se deja como está")),
        "{:?}",
        results[0].tail
    );
    let mut hives = Hives::default();
    hives
        .values
        .insert(key(Hive::Hklm, IFEO, "Debugger"), "old.exe".into());
    let mut again = undoer(&m, Process::Worker, Shell::default(), hives);
    let entry = reg(Hive::Hklm, IFEO, Some("old.exe"));
    let results = winosrust_worker::undo::Revert::revert(&mut again, &[entry]);
    assert!(results[0].ok);
    assert!(again.values.writes.is_empty());
}

#[test]
fn everything_undone_clears_the_record_folder() {
    let m = machine("clear");
    save(
        &m,
        &[(Process::Worker, tweaks("tweaks", &["WPFTweaksTele"]))],
    );
    let mut u = undoer(&m, Process::Worker, Shell::default(), Hives::default());
    let results = undo_machine(&m.machine, &m.user, &mut u).expect("undo");
    assert!(results.iter().all(|r| r.ok));
    assert!(!m.machine.join("undo").exists());
    assert!(m.machine.join(UNDO_RESULT).exists());
    assert_eq!(state(&m).tweaks, ["WPFTweaksEndTaskOnTaskbar"]);
}

#[test]
fn the_user_pass_restores_its_own_entries_and_the_worker_drops_them_after() {
    let m = machine("user");
    let settings = m.appdata.join("WinRust").join("settings.json");
    let made = m.appdata.join("WinRust").join("made.txt");
    fs::create_dir_all(settings.parent().expect("parent")).expect("dir");
    fs::write(&settings, "new").expect("settings");
    fs::write(&made, "ours").expect("made");
    let hkcu = reg(Hive::Hkcu, r"Software\rtaskmgr", Some("old.exe"));
    let entries = [
        (Process::Worker, piece()),
        (
            Process::User,
            tweaks("tweaks-user", &["WPFTweaksEndTaskOnTaskbar"]),
        ),
        (Process::User, hkcu.clone()),
        (
            Process::User,
            file(r"%APPDATA%\WinRust\settings.json", Some("old")),
        ),
        (Process::User, file(r"%APPDATA%\WinRust\made.txt", None)),
    ];
    save(&m, &entries);
    let mut hives = Hives::default();
    hives.values.insert(
        key(Hive::Hkcu, r"Software\rtaskmgr", "Debugger"),
        "rtaskmgr.exe".into(),
    );
    let mut u = undoer(&m, Process::User, Shell::default(), hives);
    let results = undo_user(&m.machine, &m.user, &mut u).expect("user");
    assert!(results.iter().all(|r| r.ok), "{results:?}");
    assert_eq!(results.len(), 4);
    assert_eq!(fs::read_to_string(&settings).expect("settings"), "old");
    assert!(!made.exists());
    assert_eq!(
        u.values.values[&key(Hive::Hkcu, r"Software\rtaskmgr", "Debugger")],
        "old.exe"
    );
    let [script] = u.runner.seen.as_slice() else {
        panic!("{:?}", u.runner.seen);
    };
    let job: Value =
        serde_json::from_slice(&fs::read(arg(script, "-Job").expect("job")).expect("job"))
            .expect("job");
    assert_eq!(job["tweaks"]["WPFTweaksEndTaskOnTaskbar"]["Content"], "end");
    assert!(m.user.join("undo").join(USER_RESULT).exists());
    assert_eq!(record(&m).len(), 5);
    let mut w = undoer(&m, Process::Worker, Shell::default(), Hives::default());
    let worker = undo_machine(&m.machine, &m.user, &mut w).expect("worker");
    assert_eq!(oks(&worker), [("winrust:rtaskmgr-win32", true)]);
    assert!(!m.machine.join("undo").exists());
}

#[test]
fn the_user_pass_never_touches_what_the_worker_recorded() {
    let m = machine("user-only");
    save(
        &m,
        &[
            (Process::Worker, piece()),
            (Process::Worker, reg(Hive::Hklm, IFEO, None)),
            (Process::Worker, tweaks("tweaks", &["WPFTweaksTele"])),
        ],
    );
    let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
    let results = undo_user(&m.machine, &m.user, &mut u).expect("user");
    assert!(results.is_empty());
    assert!(u.runner.seen.is_empty() && u.values.writes.is_empty());
}

#[test]
fn a_forged_user_result_cannot_drop_worker_entries() {
    let m = machine("forged");
    save(
        &m,
        &[(Process::Worker, tweaks("tweaks", &["WPFTweaksTele"]))],
    );
    let forged = vec![UndoResult {
        entry: winosrust_core::state::Recorded {
            from: Process::Worker,
            entry: tweaks("tweaks", &["WPFTweaksTele"]),
        },
        ok: true,
        tail: vec![],
    }];
    fs::create_dir_all(m.user.join("undo")).expect("dir");
    fs::write(
        m.user.join("undo").join(USER_RESULT),
        serde_json::to_vec(&forged).expect("json"),
    )
    .expect("forged");
    let shell = Shell {
        fail: vec!["WPFTweaksTele".into()],
        ..Shell::default()
    };
    let mut u = undoer(&m, Process::Worker, shell, Hives::default());
    let results = undo_machine(&m.machine, &m.user, &mut u).expect("undo");
    assert_eq!(oks(&results), [("tweaks", false)]);
    assert_eq!(record(&m).len(), 1);
}

#[cfg(unix)]
#[test]
fn a_link_inside_a_user_path_is_not_followed() {
    let m = machine("link");
    let outside = m.machine.join("outside");
    fs::create_dir_all(&outside).expect("outside");
    fs::write(outside.join("settings.json"), "keep").expect("keep");
    std::os::unix::fs::symlink(&outside, m.appdata.join("WinRust")).expect("link");
    save(
        &m,
        &[
            (Process::Worker, piece()),
            (
                Process::User,
                file(r"%APPDATA%\WinRust\settings.json", Some("old")),
            ),
        ],
    );
    let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
    let results = undo_user(&m.machine, &m.user, &mut u).expect("user");
    assert_eq!(oks(&results), [("post:rtaskmgr-win32", false)]);
    assert_eq!(
        fs::read_to_string(outside.join("settings.json")).expect("kept"),
        "keep"
    );
}

#[test]
fn a_running_worker_blocks_the_undo() {
    let m = machine("locked");
    save(
        &m,
        &[(Process::Worker, tweaks("tweaks", &["WPFTweaksTele"]))],
    );
    let _held = Lock::acquire(&m.machine.join("lock")).expect("lock");
    let mut u = undoer(&m, Process::Worker, Shell::default(), Hives::default());
    assert!(matches!(
        undo_machine(&m.machine, &m.user, &mut u),
        Err(WorkerError::Locked)
    ));
    assert!(u.runner.seen.is_empty());
}

#[test]
fn nothing_recorded_means_nothing_to_do() {
    let m = machine("empty");
    let mut u = undoer(&m, Process::Worker, Shell::default(), Hives::default());
    assert_eq!(undo_machine(&m.machine, &m.user, &mut u).expect("undo"), []);
}
