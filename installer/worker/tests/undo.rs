use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use winosrust_core::args::{Cmd, SystemRoot};
use winosrust_core::catalog::{Hive, RegType, WinrustComponent};
use winosrust_core::config::Roots;
use winosrust_core::fetch::{Sha256, hex};
use winosrust_core::plan::Process;
use winosrust_core::rules::{Selection, TweakLevel};
use winosrust_core::state::{Mode, Recorded, State, UndoEntry, UndoRecord, backup_name};
use winosrust_core::undo::{ASSOC_POLICY_KEY, ASSOC_POLICY_VALUE, FOREIGN, UndoResult};
use winosrust_worker::WorkerError;
use winosrust_worker::config::{Settings, UserDirs};
use winosrust_worker::files::{record_path, state_path};
use winosrust_worker::installers::Dirs;
use winosrust_worker::lock::Lock;
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::undo::{
    LAUNCHER, Revert, UNDO_RESULT, USER_RESULT, Undoer, planned, undo_machine, undo_machine_with,
    undo_user,
};

const WINUTIL: &str = "26.12.13";
const IFEO: &str =
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";
const FONTS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const RT: &str = "rtaskmgr-win32";
const ME: &str = "S-1-5-21-1000";
const OTHER: &str = "S-1-5-21-2000";
const PRODUCT: &str = "{12345678-ABCD-1234-ABCD-1234567890AB}";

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
    env: usize,
    listing_fails: bool,
}

fn key(hive: Hive, key: &str, name: &str) -> Key {
    (
        format!("{hive:?}"),
        key.to_ascii_lowercase(),
        name.to_ascii_lowercase(),
    )
}

impl Settings for Hives {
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

    fn subkeys(&self, _: Hive, _: &str) -> io::Result<Vec<String>> {
        if self.listing_fails {
            return Err(io::Error::other("access denied"));
        }
        Ok(Vec::new())
    }

    fn env_changed(&mut self) {
        self.env += 1;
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
    roots: Roots,
    dirs: Dirs,
}

fn sha(bytes: &[u8]) -> String {
    let mut sha = Sha256::default();
    sha.update(bytes);
    hex(&sha.finish())
}

fn machine(name: &str) -> Machine {
    let dir = folder(name);
    let roots = Roots {
        appdata: dir.join("Roaming"),
        local_appdata: dir.join("Local"),
        profile: dir.join("Profile"),
        documents: dir.join("Documents"),
    };
    let dirs = Dirs {
        apps: dir.join("PF").join("apps"),
        programs: dir.join("Programs"),
        startup: dir.join("Startup"),
        fonts: dir.join("Fonts"),
    };
    let m = Machine {
        machine: dir.join("ProgramData"),
        user: roots.local_appdata.join("WinOSRust"),
        appdata: roots.appdata.clone(),
        roots,
        dirs,
    };
    let undo = m.machine.join("undo");
    for d in [&undo, &m.user, &m.appdata, &m.roots.profile] {
        fs::create_dir_all(d).expect("dir");
    }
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

fn file(path: &str, before: Option<&[u8]>, now: &[u8]) -> UndoEntry {
    let hash = before.map(sha);
    UndoEntry::File {
        run: "r1".into(),
        step: format!("post:{RT}"),
        path: path.into(),
        before: hash.as_deref().map(backup_name),
        sha256: hash,
        written: Some(sha(now)),
        owner: RT.into(),
        target: None,
    }
}

fn backup(m: &Machine, bytes: &[u8]) -> PathBuf {
    let dir = m.user.join("backups");
    fs::create_dir_all(&dir).expect("backups");
    let path = dir.join(format!("{}.bak", sha(bytes)));
    fs::write(&path, bytes).expect("backup");
    path
}

fn assoc() -> UndoEntry {
    UndoEntry::Assoc {
        run: "r1".into(),
        step: "assoc".into(),
        before: "assoc-before.xml".into(),
    }
}

fn app(paths: &[&PathBuf], product: Option<&str>) -> UndoEntry {
    UndoEntry::App {
        run: "r1".into(),
        step: "install:argus".into(),
        paths: paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        product: product.map(str::to_owned),
        sha256: None,
    }
}

fn font(path: &PathBuf, bytes: &[u8]) -> UndoEntry {
    let mut entry = app(&[path], None);
    if let UndoEntry::App { sha256, .. } = &mut entry {
        *sha256 = Some(sha(bytes));
    }
    entry
}

fn scoop(name: &str) -> UndoEntry {
    UndoEntry::Scoop {
        run: "r1".into(),
        step: "install:ouch".into(),
        app: name.into(),
    }
}

fn uninstall(command: &str) -> UndoEntry {
    UndoEntry::Uninstall {
        run: "r1".into(),
        step: "install:rustyrar".into(),
        key: "RustyRAR_is1".into(),
        command: command.into(),
        quiet: true,
    }
}

fn save_as(m: &Machine, entries: &[(Process, UndoEntry)], sid: &str) {
    let mut record = UndoRecord::new();
    for (from, entry) in entries {
        record.push(*from, entry.clone());
    }
    record.sign(0, sid);
    fs::write(record_path(&m.machine), record.to_bytes().expect("record")).expect("write");
    let mut state = State::new(Mode::Installed, "0.1.0", Selection::default());
    state.tweaks = vec!["WPFTweaksTele".into(), "WPFTweaksEndTaskOnTaskbar".into()];
    state.applied.tweak_level = Some(TweakLevel::Basico);
    state.winrust = [RT.to_owned()].into();
    fs::write(state_path(&m.machine), state.to_bytes().expect("state")).expect("write");
}

fn save(m: &Machine, entries: &[(Process, UndoEntry)]) {
    save_as(m, entries, ME);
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
        settings: hives,
        root: root(),
        winget: None,
        machine: m.machine.clone(),
        work,
        pass,
        user: Some(UserDirs {
            roots: m.roots.clone(),
            elevated: false,
        }),
        dirs: Some(m.dirs.clone()),
        launcher: Some(sha(b"MZ")),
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

fn said(result: &UndoResult, text: &str) -> bool {
    result.tail.iter().any(|l| l.contains(text))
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
    let results = undo_machine(&m.machine, &m.user, &mut u, Some(ME)).expect("undo");
    assert_eq!(
        oks(&results),
        [
            ("assoc", true),
            ("claim:rtaskmgr-win32", true),
            ("winrust:rtaskmgr-win32", false),
            ("tweaks", true),
        ]
    );
    let xml = m.machine.join("assoc-restore.xml");
    assert_eq!(
        u.settings.writes,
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
    let results = undo_machine(&m.machine, &m.user, &mut u, Some(ME)).expect("undo");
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
    let results = undo_machine(&m.machine, &m.user, &mut u, Some(ME)).expect("undo");
    assert!(results.iter().all(|r| r.ok), "{results:?}");
    assert!(u.settings.writes.is_empty());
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
    let results = again.revert(&[Recorded {
        from: Process::Worker,
        sid: None,
        entry,
    }]);
    assert!(results[0].ok);
    assert!(again.settings.writes.is_empty());
}

#[test]
fn everything_undone_clears_the_record_folder() {
    let m = machine("clear");
    save(
        &m,
        &[(Process::Worker, tweaks("tweaks", &["WPFTweaksTele"]))],
    );
    let mut u = undoer(&m, Process::Worker, Shell::default(), Hives::default());
    let results = undo_machine(&m.machine, &m.user, &mut u, Some(ME)).expect("undo");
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
    backup(&m, b"old");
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
            file(r"%APPDATA%\WinRust\settings.json", Some(b"old"), b"new"),
        ),
        (
            Process::User,
            file(r"%APPDATA%\WinRust\made.txt", None, b"ours"),
        ),
    ];
    save(&m, &entries);
    let mut hives = Hives::default();
    hives.values.insert(
        key(Hive::Hkcu, r"Software\rtaskmgr", "Debugger"),
        "rtaskmgr.exe".into(),
    );
    let mut u = undoer(&m, Process::User, Shell::default(), hives);
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
    assert!(results.iter().all(|r| r.ok), "{results:?}");
    assert_eq!(results.len(), 4);
    assert_eq!(fs::read_to_string(&settings).expect("settings"), "old");
    assert!(!made.exists());
    assert_eq!(
        u.settings.values[&key(Hive::Hkcu, r"Software\rtaskmgr", "Debugger")],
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
    let worker = undo_machine(&m.machine, &m.user, &mut w, Some(ME)).expect("worker");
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
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
    assert!(results.is_empty());
    assert!(u.runner.seen.is_empty() && u.settings.writes.is_empty());
}

#[test]
fn a_forged_user_result_cannot_drop_worker_entries() {
    let m = machine("forged");
    save(
        &m,
        &[(Process::Worker, tweaks("tweaks", &["WPFTweaksTele"]))],
    );
    let forged = vec![UndoResult {
        entry: Recorded {
            from: Process::Worker,
            sid: None,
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
    let results = undo_machine(&m.machine, &m.user, &mut u, Some(ME)).expect("undo");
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
                file(r"%APPDATA%\WinRust\settings.json", Some(b"old"), b"keep"),
            ),
        ],
    );
    let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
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
        undo_machine(&m.machine, &m.user, &mut u, Some(ME)),
        Err(WorkerError::Locked)
    ));
    assert!(u.runner.seen.is_empty());
}

#[test]
fn nothing_recorded_means_nothing_to_do() {
    let m = machine("empty");
    let mut u = undoer(&m, Process::Worker, Shell::default(), Hives::default());
    assert_eq!(
        undo_machine(&m.machine, &m.user, &mut u, Some(ME)).expect("undo"),
        []
    );
}

#[test]
fn a_forged_empty_before_from_another_account_never_deletes_the_file() {
    let m = machine("foreign");
    let startup = m.appdata.join("WinRust").join("kept.txt");
    fs::create_dir_all(startup.parent().expect("parent")).expect("dir");
    fs::write(&startup, "theirs").expect("file");
    let forged = file(r"%APPDATA%\WinRust\kept.txt", None, b"theirs");
    save_as(
        &m,
        &[(Process::Worker, piece()), (Process::User, forged.clone())],
        OTHER,
    );
    let plan = planned(&m.machine, Some(ME)).expect("plan");
    assert!(plan.user.is_empty());
    assert_eq!(plan.cannot, [(forged.clone(), FOREIGN)]);
    let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
    assert!(results.is_empty(), "{results:?}");
    assert_eq!(fs::read_to_string(&startup).expect("kept"), "theirs");
    let claim = vec![UndoResult {
        entry: Recorded {
            from: Process::User,
            sid: Some(ME.into()),
            entry: forged.clone(),
        },
        ok: true,
        tail: vec![],
    }];
    fs::write(
        m.user.join("undo").join(USER_RESULT),
        serde_json::to_vec(&claim).expect("json"),
    )
    .expect("claim");
    let mut w = undoer(&m, Process::Worker, Shell::default(), Hives::default());
    undo_machine(&m.machine, &m.user, &mut w, Some(ME)).expect("worker");
    assert_eq!(record(&m), [forged]);
}

#[test]
fn a_backup_is_restored_only_when_its_hash_matches() {
    let m = machine("backup");
    let dir = m.appdata.join("WinRust");
    fs::create_dir_all(&dir).expect("dir");
    let utf16: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain("viejo".encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let good = dir.join("good.ini");
    let tampered = dir.join("tampered.ini");
    let missing = dir.join("missing.ini");
    for f in [&good, &tampered, &missing] {
        fs::write(f, "nuevo").expect("current");
    }
    backup(&m, &utf16);
    let changed = backup(&m, b"original");
    fs::write(&changed, b"evil").expect("tamper");
    save(
        &m,
        &[
            (Process::Worker, piece()),
            (
                Process::User,
                file(r"%APPDATA%\WinRust\good.ini", Some(&utf16), b"nuevo"),
            ),
            (
                Process::User,
                file(
                    r"%APPDATA%\WinRust\tampered.ini",
                    Some(b"original"),
                    b"nuevo",
                ),
            ),
            (
                Process::User,
                file(
                    r"%APPDATA%\WinRust\missing.ini",
                    Some(b"never saved"),
                    b"nuevo",
                ),
            ),
        ],
    );
    let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
    let by_path: Vec<bool> = results.iter().map(|r| r.ok).collect();
    assert_eq!(by_path, [false, false, true], "{results:?}");
    assert!(said(&results[0], "no está"), "{:?}", results[0].tail);
    assert!(said(&results[1], "sha256"), "{:?}", results[1].tail);
    assert_eq!(fs::read(&good).expect("good"), utf16);
    assert_eq!(fs::read_to_string(&tampered).expect("t"), "nuevo");
    assert_eq!(fs::read_to_string(&missing).expect("m"), "nuevo");
}

#[cfg(unix)]
#[test]
fn a_backup_that_is_a_link_is_refused() {
    let m = machine("backup-link");
    let dir = m.appdata.join("WinRust");
    fs::create_dir_all(&dir).expect("dir");
    let target = dir.join("settings.ini");
    fs::write(&target, "nuevo").expect("current");
    let elsewhere = m.machine.join("secret.txt");
    fs::write(&elsewhere, b"original").expect("secret");
    let link = m
        .user
        .join("backups")
        .join(format!("{}.bak", sha(b"original")));
    fs::create_dir_all(link.parent().expect("parent")).expect("dir");
    std::os::unix::fs::symlink(&elsewhere, &link).expect("link");
    save(
        &m,
        &[
            (Process::Worker, piece()),
            (
                Process::User,
                file(
                    r"%APPDATA%\WinRust\settings.ini",
                    Some(b"original"),
                    b"nuevo",
                ),
            ),
        ],
    );
    let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
    assert_eq!(oks(&results), [("post:rtaskmgr-win32", false)]);
    assert_eq!(fs::read_to_string(&target).expect("kept"), "nuevo");
}

fn uninstall_hives(command: Option<&str>) -> Hives {
    let mut hives = Hives::default();
    if let Some(command) = command {
        hives.values.insert(
            key(
                Hive::Hkcu,
                &format!(r"{UNINSTALL}\RustyRAR_is1"),
                "QuietUninstallString",
            ),
            command.into(),
        );
    }
    hives
}

#[test]
fn an_uninstall_command_runs_only_while_hkcu_still_says_the_same() {
    let recorded = r#""C:\Users\a\AppData\Local\RustyRAR\unins000.exe" /VERYSILENT /NORESTART"#;
    for (now, runs, ok) in [
        (Some(recorded), true, true),
        (Some(r#""C:\Users\a\evil.exe" /S"#), false, false),
        (None, false, true),
    ] {
        let m = machine("uninstall");
        save(&m, &[(Process::User, uninstall(recorded))]);
        let mut u = undoer(&m, Process::User, Shell::default(), uninstall_hives(now));
        let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].ok, ok, "{now:?}: {results:?}");
        if now.is_none() {
            assert!(said(&results[0], "ya no estaba"), "{:?}", results[0].tail);
        }
        if runs {
            let [cmd] = u.runner.seen.as_slice() else {
                panic!("{:?}", u.runner.seen);
            };
            assert_eq!(
                cmd.program,
                r"C:\Users\a\AppData\Local\RustyRAR\unins000.exe"
            );
            assert_eq!(cmd.args, ["/VERYSILENT", "/NORESTART"]);
        } else {
            assert!(u.runner.seen.is_empty(), "{:?}", u.runner.seen);
            assert!(!results[0].tail.is_empty());
        }
    }
}

#[test]
fn the_elevated_pass_never_runs_user_installers_or_scoop() {
    let m = machine("no-user-code");
    let command = r#""C:\Users\a\unins000.exe" /S"#;
    save(
        &m,
        &[
            (Process::User, uninstall(command)),
            (Process::User, scoop("ouch")),
        ],
    );
    let mut w = undoer(
        &m,
        Process::Worker,
        Shell::default(),
        uninstall_hives(Some(command)),
    );
    let results = undo_machine(&m.machine, &m.user, &mut w, Some(ME)).expect("worker");
    assert!(results.is_empty(), "{results:?}");
    assert!(w.runner.seen.is_empty());
    let forced = w.revert(&[Recorded {
        from: Process::User,
        sid: Some(ME.into()),
        entry: uninstall(command),
    }]);
    assert_eq!(oks(&forced), [("install:rustyrar", false)]);
    assert!(w.runner.seen.is_empty());
}

#[test]
fn scoop_apps_are_removed_by_the_user_pass() {
    let m = machine("scoop");
    let shim = m
        .roots
        .profile
        .join("scoop")
        .join("shims")
        .join("scoop.ps1");
    fs::create_dir_all(shim.parent().expect("parent")).expect("dir");
    fs::write(&shim, "").expect("shim");
    save(&m, &[(Process::User, scoop("ouch"))]);
    let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
    assert_eq!(oks(&results), [("install:ouch", true)]);
    let [cmd] = u.runner.seen.as_slice() else {
        panic!("{:?}", u.runner.seen);
    };
    assert_eq!(arg(cmd, "-Scoop"), Some(shim.to_string_lossy().as_ref()));
    assert!(
        cmd.args
            .ends_with(&["uninstall".to_owned(), "ouch".to_owned()]),
        "{cmd:?}"
    );
}

#[test]
fn an_elevated_user_pass_applies_nothing() {
    let m = machine("elevated-user");
    let made = m.appdata.join("WinRust").join("made.txt");
    fs::create_dir_all(made.parent().expect("parent")).expect("dir");
    fs::write(&made, "ours").expect("made");
    save(
        &m,
        &[
            (Process::Worker, piece()),
            (
                Process::User,
                file(r"%APPDATA%\WinRust\made.txt", None, b"ours"),
            ),
            (Process::User, scoop("ouch")),
        ],
    );
    let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
    if let Some(user) = &mut u.user {
        user.elevated = true;
    }
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
    assert!(results.iter().all(|r| !r.ok), "{results:?}");
    assert!(made.exists());
    assert!(u.runner.seen.is_empty());
}

#[test]
fn apps_are_removed_only_inside_the_winosrust_folders() {
    let m = machine("apps");
    let home = m.dirs.apps.join("argus");
    let link = m.dirs.programs.join("Argus.lnk");
    let font_file = m.dirs.fonts.join("JetBrainsMono.ttf");
    let outside = m.machine.join("keep.txt");
    fs::create_dir_all(home.join("bin")).expect("home");
    fs::write(home.join("bin").join("argus.exe"), "MZ").expect("exe");
    for (path, text) in [(&link, "lnk"), (&font_file, "ttf"), (&outside, "keep")] {
        fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        fs::write(path, text).expect("file");
    }
    let font_value = UndoEntry::Registry {
        run: "r1".into(),
        step: "install:argus".into(),
        hive: Hive::Hklm,
        key: FONTS.into(),
        name: "JetBrains Mono (TrueType)".into(),
        value_type: RegType::Sz,
        before: None,
        after: Some("JetBrainsMono.ttf".into()),
        owner: "argus".into(),
        target: None,
    };
    save(
        &m,
        &[
            (
                Process::Worker,
                app(&[&home, &link, &outside], Some(PRODUCT)),
            ),
            (Process::Worker, font(&font_file, b"ttf")),
            (Process::Worker, font_value),
        ],
    );
    let mut hives = Hives::default();
    hives.values.insert(
        key(Hive::Hklm, FONTS, "JetBrains Mono (TrueType)"),
        "JetBrainsMono.ttf".into(),
    );
    let mut w = undoer(&m, Process::Worker, Shell::default(), hives);
    let results = undo_machine(&m.machine, &m.user, &mut w, Some(ME)).expect("worker");
    assert_eq!(
        oks(&results),
        [
            ("install:argus", true),
            ("install:argus", true),
            ("install:argus", false)
        ]
    );
    assert_eq!(
        w.settings.writes,
        [(key(Hive::Hklm, FONTS, "JetBrains Mono (TrueType)"), None)]
    );
    assert!(!home.exists() && !link.exists() && !font_file.exists());
    assert_eq!(fs::read_to_string(&outside).expect("kept"), "keep");
    assert!(said(&results[2], "keep.txt"), "{:?}", results[2].tail);
    let [msi] = w.runner.seen.as_slice() else {
        panic!("{:?}", w.runner.seen);
    };
    assert_eq!(msi.program, r"C:\Windows\System32\msiexec.exe");
    assert_eq!(msi.args[..2], ["/x".to_owned(), PRODUCT.to_owned()]);
}

#[cfg(unix)]
#[test]
fn a_linked_app_folder_is_not_followed() {
    let m = machine("app-link");
    let elsewhere = m.machine.join("precious");
    fs::create_dir_all(&elsewhere).expect("dir");
    fs::write(elsewhere.join("data"), "keep").expect("data");
    fs::create_dir_all(&m.dirs.apps).expect("apps");
    let home = m.dirs.apps.join("argus");
    std::os::unix::fs::symlink(&elsewhere, &home).expect("link");
    save(&m, &[(Process::Worker, app(&[&home], None))]);
    let mut w = undoer(&m, Process::Worker, Shell::default(), Hives::default());
    let results = undo_machine(&m.machine, &m.user, &mut w, Some(ME)).expect("worker");
    assert_eq!(oks(&results), [("install:argus", false)]);
    assert!(elsewhere.join("data").exists());
}

#[test]
fn the_winrust_launcher_runs_only_when_it_matches_its_pin() {
    for (pin, runs) in [
        (Some(sha(b"MZ")), true),
        (Some(sha(b"other")), false),
        (None, false),
    ] {
        let m = machine("launcher");
        save(&m, &[(Process::Worker, piece())]);
        let mut w = undoer(&m, Process::Worker, Shell::default(), Hives::default());
        w.launcher = pin.clone();
        let results = undo_machine(&m.machine, &m.user, &mut w, Some(ME)).expect("worker");
        assert_eq!(oks(&results), [("winrust:rtaskmgr-win32", runs)], "{pin:?}");
        assert_eq!(w.runner.seen.len(), usize::from(runs));
        if !runs {
            assert!(!results[0].tail.is_empty());
        }
    }
}

#[test]
fn the_associations_policy_still_points_at_a_file_after_a_full_undo() {
    let m = machine("assoc-kept");
    save(&m, &[(Process::Worker, assoc())]);
    let mut w = undoer(&m, Process::Worker, Shell::default(), Hives::default());
    let results = undo_machine(&m.machine, &m.user, &mut w, Some(ME)).expect("worker");
    assert!(results.iter().all(|r| r.ok), "{results:?}");
    assert!(!m.machine.join("undo").exists());
    let policy = &w.settings.values[&key(Hive::Hklm, ASSOC_POLICY_KEY, ASSOC_POLICY_VALUE)];
    assert_eq!(
        fs::read_to_string(policy).expect("policy file"),
        "<DefaultAssociations/>"
    );
}

#[test]
fn a_file_changed_after_the_install_is_left_alone() {
    let m = machine("edited");
    let dir = m.appdata.join("WinRust");
    fs::create_dir_all(&dir).expect("dir");
    let saved = dir.join("saved.ini");
    let made = dir.join("made.ini");
    let old = dir.join("old.ini");
    let gone = dir.join("gone.ini");
    for f in [&saved, &made, &old] {
        fs::write(f, "edited by hand").expect("edited");
    }
    let copy = backup(&m, b"original");
    let mut unknown = file(r"%APPDATA%\WinRust\old.ini", None, b"x");
    if let UndoEntry::File { written, .. } = &mut unknown {
        *written = None;
    }
    save(
        &m,
        &[
            (Process::Worker, piece()),
            (
                Process::User,
                file(r"%APPDATA%\WinRust\saved.ini", Some(b"original"), b"ours"),
            ),
            (
                Process::User,
                file(r"%APPDATA%\WinRust\made.ini", None, b"ours"),
            ),
            (Process::User, unknown),
            (
                Process::User,
                file(r"%APPDATA%\WinRust\gone.ini", None, b"ours"),
            ),
        ],
    );
    let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
    assert!(results.iter().all(|r| r.ok), "{results:?}");
    assert!(!gone.exists());
    for f in [&saved, &made, &old] {
        assert_eq!(fs::read_to_string(f).expect("kept"), "edited by hand");
    }
    for r in &results[1..] {
        assert!(said(r, "cambió después"), "{:?}", r.tail);
        assert!(said(r, "no se ha cambiado nada"), "{:?}", r.tail);
    }
    assert!(
        said(&results[3], &copy.to_string_lossy()),
        "{:?}",
        results[3].tail
    );
}

#[test]
fn a_scoop_that_is_gone_counts_as_done() {
    let m = machine("scoop-gone");
    save(&m, &[(Process::User, scoop("ouch"))]);
    let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
    assert_eq!(oks(&results), [("install:ouch", true)]);
    assert!(said(&results[0], "ya no estaba"), "{:?}", results[0].tail);
    assert!(u.runner.seen.is_empty());
}

#[test]
fn only_an_absolute_exe_is_run_as_an_uninstaller() {
    for command in [
        r#"unins000.exe /S"#,
        r#""C:\Users\a\uninstall.bat" /S"#,
        r#"C:\Users\a\My Apps\unins000.exe /S"#,
        r#"cmd /c del C:\x"#,
        r#""relative\unins000.exe""#,
    ] {
        let m = machine("uninstall-shape");
        save(&m, &[(Process::User, uninstall(command))]);
        let mut u = undoer(
            &m,
            Process::User,
            Shell::default(),
            uninstall_hives(Some(command)),
        );
        let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
        assert_eq!(oks(&results), [("install:rustyrar", false)], "{command}");
        assert!(u.runner.seen.is_empty(), "{command}: {:?}", u.runner.seen);
    }
    let plain = r"C:\Users\a\RustyRAR\unins000.exe /SILENT";
    let m = machine("uninstall-plain");
    save(&m, &[(Process::User, uninstall(plain))]);
    let mut u = undoer(
        &m,
        Process::User,
        Shell::default(),
        uninstall_hives(Some(plain)),
    );
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
    assert_eq!(oks(&results), [("install:rustyrar", true)], "{results:?}");
    assert_eq!(
        u.runner.seen[0].program,
        r"C:\Users\a\RustyRAR\unins000.exe"
    );
}

#[test]
fn a_font_changed_since_is_left_alone() {
    let m = machine("font-changed");
    let ours = m.dirs.fonts.join("Ours.ttf");
    let theirs = m.dirs.fonts.join("Theirs.ttf");
    let old = m.dirs.fonts.join("Old.ttf");
    fs::create_dir_all(&m.dirs.fonts).expect("fonts");
    fs::write(&ours, "ttf").expect("ours");
    fs::write(&theirs, "replaced").expect("theirs");
    fs::write(&old, "ttf").expect("old");
    save(
        &m,
        &[
            (Process::Worker, font(&ours, b"ttf")),
            (Process::Worker, font_value("Ours (TrueType)", "Ours.ttf")),
            (Process::Worker, font(&theirs, b"ttf")),
            (
                Process::Worker,
                font_value("Theirs (TrueType)", "Theirs.ttf"),
            ),
            (Process::Worker, app(&[&old], None)),
        ],
    );
    let mut hives = Hives::default();
    for (name, file) in [
        ("Ours (TrueType)", "Ours.ttf"),
        ("Theirs (TrueType)", "Theirs.ttf"),
    ] {
        hives
            .values
            .insert(key(Hive::Hklm, FONTS, name), file.into());
    }
    let mut w = undoer(&m, Process::Worker, Shell::default(), hives);
    let results = undo_machine(&m.machine, &m.user, &mut w, Some(ME)).expect("worker");
    assert!(results.iter().all(|r| r.ok), "{results:?}");
    assert!(!ours.exists());
    assert!(theirs.exists() && old.exists());
    assert_eq!(
        w.settings.writes,
        [(key(Hive::Hklm, FONTS, "Ours (TrueType)"), None)]
    );
    assert!(
        said(&results[1], "no se ha cambiado nada"),
        "{:?}",
        results[1].tail
    );
    assert!(!m.machine.join("undo").exists());
}

#[test]
fn undoing_drops_a_pending_resume() {
    let m = machine("pending");
    save(
        &m,
        &[(Process::Worker, tweaks("tweaks", &["WPFTweaksTele"]))],
    );
    let mut s = state(&m);
    for temp_exe in [
        None,
        Some(r"C:\Windows\Temp\WinOSRust-setup.exe".to_owned()),
    ] {
        s.pending = Some(winosrust_core::state::Pending {
            run: "r1".into(),
            boot: "b1".into(),
            reboot: true,
            temp_exe: temp_exe.clone(),
        });
        fs::write(state_path(&m.machine), s.to_bytes().expect("state")).expect("state");
        let shell = Shell {
            fail: vec!["WPFTweaksTele".into()],
            ..Shell::default()
        };
        let mut w = undoer(&m, Process::Worker, shell, Hives::default());
        undo_machine(&m.machine, &m.user, &mut w, Some(ME)).expect("worker");
        let left = state(&m).pending;
        assert!(left.as_ref().is_none_or(|p| !p.reboot), "{left:?}");
        assert_eq!(left.and_then(|p| p.temp_exe), temp_exe);
    }
}

#[test]
fn an_old_user_result_never_survives_a_new_user_pass() {
    let m = machine("stale");
    let stale = m.user.join("undo").join(USER_RESULT);
    fs::create_dir_all(stale.parent().expect("parent")).expect("dir");
    fs::write(&stale, "[]").expect("stale");
    fs::write(record_path(&m.machine), b"not a record").expect("broken");
    let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
    assert!(undo_user(&m.machine, &m.user, &mut u, ME).is_err());
    assert!(!stale.exists());
}

fn font_value(name: &str, file: &str) -> UndoEntry {
    UndoEntry::Registry {
        run: "r1".into(),
        step: "install:argus".into(),
        hive: Hive::Hklm,
        key: FONTS.into(),
        name: name.into(),
        value_type: RegType::Sz,
        before: None,
        after: Some(file.into()),
        owner: "argus".into(),
        target: None,
    }
}

#[test]
fn a_second_user_pass_finds_its_files_already_restored() {
    let m = machine("two-passes");
    let dir = m.appdata.join("WinRust");
    fs::create_dir_all(&dir).expect("dir");
    let stacked = dir.join("stacked.ini");
    let single = dir.join("single.ini");
    let made = dir.join("made.ini");
    let gone_first = dir.join("gone-first.ini");
    fs::write(&stacked, "two").expect("stacked");
    fs::write(&single, "new").expect("single");
    fs::write(&made, "ours").expect("made");
    fs::write(&gone_first, "second").expect("gone first");
    for bytes in [b"orig".as_slice(), b"one", b"old", b"first"] {
        backup(&m, bytes);
    }
    save(
        &m,
        &[
            (Process::Worker, piece()),
            (
                Process::User,
                file(r"%APPDATA%\WinRust\stacked.ini", Some(b"orig"), b"one"),
            ),
            (
                Process::User,
                file(r"%APPDATA%\WinRust\stacked.ini", Some(b"one"), b"two"),
            ),
            (
                Process::User,
                file(r"%APPDATA%\WinRust\single.ini", Some(b"old"), b"new"),
            ),
            (
                Process::User,
                file(r"%APPDATA%\WinRust\made.ini", None, b"ours"),
            ),
            (
                Process::User,
                file(r"%APPDATA%\WinRust\gone-first.ini", None, b"first"),
            ),
            (
                Process::User,
                file(
                    r"%APPDATA%\WinRust\gone-first.ini",
                    Some(b"first"),
                    b"second",
                ),
            ),
        ],
    );
    for pass in 1..=2 {
        let mut u = undoer(&m, Process::User, Shell::default(), Hives::default());
        let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
        assert_eq!(results.len(), 6);
        assert!(results.iter().all(|r| r.ok), "pass {pass}: {results:?}");
        assert!(
            results.iter().all(|r| !said(r, "cambió después")),
            "pass {pass}: {results:?}"
        );
        assert_eq!(fs::read_to_string(&stacked).expect("stacked"), "orig");
        assert_eq!(fs::read_to_string(&single).expect("single"), "old");
        assert!(!made.exists() && !gone_first.exists());
        if pass == 2 {
            assert!(
                results
                    .iter()
                    .filter(|r| r.entry.entry.step().starts_with("post:"))
                    .all(|r| said(r, "ya estaba como antes") || said(r, "ya no estaba")),
                "{results:?}"
            );
        }
    }
}

#[test]
fn an_uninstall_entry_is_not_taken_as_gone_when_hkcu_cannot_be_listed() {
    let m = machine("uninstall-listing");
    let command = r#""C:\Users\a\unins000.exe" /S"#;
    save(&m, &[(Process::User, uninstall(command))]);
    let hives = Hives {
        listing_fails: true,
        ..Hives::default()
    };
    let mut u = undoer(&m, Process::User, Shell::default(), hives);
    let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
    assert_eq!(oks(&results), [("install:rustyrar", false)]);
    assert!(said(&results[0], "access denied"), "{:?}", results[0].tail);
}

fn msi_uninstall(command: &str, quiet: bool) -> UndoEntry {
    let mut entry = uninstall(command);
    if let UndoEntry::Uninstall { quiet: q, .. } = &mut entry {
        *q = quiet;
    }
    entry
}

fn msi_hives(command: &str, quiet: bool) -> Hives {
    let mut hives = Hives::default();
    let value = if quiet {
        "QuietUninstallString"
    } else {
        "UninstallString"
    };
    hives.values.insert(
        key(Hive::Hkcu, &format!(r"{UNINSTALL}\RustyRAR_is1"), value),
        command.into(),
    );
    hives
}

#[test]
fn an_msiexec_uninstall_from_hkcu_runs_the_system_msiexec() {
    let cases: [(String, bool, Option<Vec<String>>); 5] = [
        (
            format!("MsiExec.exe /X{PRODUCT}"),
            true,
            Some(vec![
                "/x".into(),
                PRODUCT.into(),
                "/qn".into(),
                "/norestart".into(),
            ]),
        ),
        (
            format!("msiexec.EXE /I{PRODUCT}"),
            false,
            Some(vec![format!("/x{PRODUCT}")]),
        ),
        (format!("MsiExec.exe /X{PRODUCT} /qn"), true, None),
        ("MsiExec.exe /Xnot-a-guid".into(), true, None),
        (format!("MsiExec.exe /F{PRODUCT}"), true, None),
    ];
    for (command, quiet, expected) in cases {
        let m = machine("msiexec");
        save(&m, &[(Process::User, msi_uninstall(&command, quiet))]);
        let mut u = undoer(
            &m,
            Process::User,
            Shell::default(),
            msi_hives(&command, quiet),
        );
        let results = undo_user(&m.machine, &m.user, &mut u, ME).expect("user");
        assert_eq!(results[0].ok, expected.is_some(), "{command}: {results:?}");
        match expected {
            Some(args) => {
                let [cmd] = u.runner.seen.as_slice() else {
                    panic!("{command}: {:?}", u.runner.seen);
                };
                assert_eq!(cmd.program, r"C:\Windows\System32\msiexec.exe");
                assert_eq!(cmd.args, args, "{command}");
            }
            None => assert!(u.runner.seen.is_empty(), "{command}: {:?}", u.runner.seen),
        }
    }
}

#[test]
fn the_resume_task_goes_only_once_the_undo_holds_the_lock() {
    let m = machine("task-after-lock");
    save(
        &m,
        &[(Process::Worker, tweaks("tweaks", &["WPFTweaksTele"]))],
    );
    let mut called = 0;
    {
        let _held = Lock::acquire(&m.machine.join("lock")).expect("lock");
        let mut w = undoer(&m, Process::Worker, Shell::default(), Hives::default());
        assert!(matches!(
            undo_machine_with(&m.machine, &m.user, &mut w, Some(ME), &mut || called += 1),
            Err(WorkerError::Locked)
        ));
    }
    assert_eq!(called, 0);
    let mut w = undoer(&m, Process::Worker, Shell::default(), Hives::default());
    let mut seen_before = None;
    let ran = undo_machine_with(&m.machine, &m.user, &mut w, Some(ME), &mut || {
        called += 1;
        seen_before = Some(m.machine.join("lock").exists());
    })
    .expect("undo");
    assert_eq!(called, 1);
    assert_eq!(seen_before, Some(true));
    assert_eq!(oks(&ran), [("tweaks", true)]);
}
