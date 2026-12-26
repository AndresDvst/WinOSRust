use std::collections::{BTreeMap, BTreeSet};

use winosrust_core::catalog::{Action, Catalog, Hive, RegType, WinrustComponent};
use winosrust_core::diff::{Diff, diff};
use winosrust_core::plan::{Plan, Process, Step, StepAction};
use winosrust_core::rules::{Env, Resolution, Selection, TweakLevel, resolve};
use winosrust_core::run::{Event, Log, StepStatus};
use winosrust_core::state::{
    Installed, Mode, Pending, SCHEMA, SourceKind, State, StateError, UndoEntry, UndoRecord,
    VALUE_CAP, apply_event, check_schema, reconcile, undo_plan,
};
use winosrust_core::undo::FOREIGN;

fn sel(ids: &[&str]) -> Selection {
    Selection {
        picked: ids.iter().map(|id| id.to_string()).collect(),
        ..Selection::default()
    }
}

fn plan(cat: &Catalog, s: &Selection) -> Plan {
    match resolve(cat, s, &Env::default()) {
        Ok(Resolution::Plan(p)) => p,
        other => panic!("expected a plan, got {other:?}"),
    }
}

fn ev(step: &str, status: StepStatus, undo: Vec<UndoEntry>) -> Event {
    Event {
        t: 1,
        boot: "b1".into(),
        step: step.into(),
        status,
        code: None,
        ms: 10,
        tail: vec![],
        undo,
    }
}

fn registry(step: &str, owner: &str) -> UndoEntry {
    UndoEntry::Registry {
        run: "r1".into(),
        step: step.into(),
        hive: Hive::Hklm,
        key:
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe"
                .into(),
        name: "Debugger".into(),
        value_type: RegType::Sz,
        before: None,
        after: Some("rtaskmgr.exe".into()),
        owner: owner.into(),
        target: None,
    }
}

fn winrust(component: WinrustComponent) -> UndoEntry {
    UndoEntry::Winrust {
        run: "r1".into(),
        step: format!("winrust:{}", component.id()),
        component,
    }
}

const STATE: &str = r#"
schema = 1
mode = "installed"
catalog_version = "0.3.0"
tweaks = ["WPFTweaksTele"]
appx_removed = ["Microsoft.BingNews"]
winrust = ["rtaskmgr-win32", "rust-search"]

[selection]
picked = ["argus"]

[installed.argus]
source = "winget"
run = "r1"

[owners]
ctrl-shift-esc = "argus"
win-e = "glint"

[assoc]
".pdf" = "paperbat"

[pending]
run = "r1"
reboot = true
boot = "b1"
"#;

#[test]
fn state_has_the_fields_of_schema_one() {
    let state: State = toml::from_str(STATE).expect("state");
    assert_eq!(state.schema, 1);
    assert_eq!(state.mode, Mode::Installed);
    assert_eq!(state.catalog_version, "0.3.0");
    assert_eq!(state.selection, sel(&["argus"]));
    assert_eq!(
        state.installed,
        BTreeMap::from([(
            "argus".to_string(),
            Installed {
                source: SourceKind::Winget,
                run: "r1".into(),
                preexisting: false
            }
        )])
    );
    assert_eq!(state.owners["win-e"], "glint");
    assert_eq!(state.assoc[".pdf"], "paperbat");
    assert_eq!(
        state.pending,
        Some(Pending {
            run: "r1".into(),
            reboot: true,
            boot: "b1".into(),
            temp_exe: None
        })
    );
    for mode in ["once", "iso"] {
        let text = STATE.replace("\"installed\"", &format!("{mode:?}"));
        assert!(toml::from_str::<State>(&text).is_ok(), "{mode}");
    }
    assert!(toml::from_str::<State>(&STATE.replace("[owners]", "extra = 1\n[owners]")).is_err());
    assert!(toml::from_str::<State>(&STATE.replace("\"installed\"", "\"exe\"")).is_err());
}

#[test]
fn a_newer_schema_is_refused_with_a_reason() {
    assert_eq!(SCHEMA, 1);
    assert_eq!(check_schema(1), Ok(()));
    assert_eq!(check_schema(2), Err(StateError::TooNew(2)));
    assert_eq!(check_schema(0), Err(StateError::NoSchema));
    assert_eq!(
        StateError::TooNew(2).text(),
        "Estos datos son de una versión más nueva de WinOSRust (esquema 2). Descarga la última versión."
    );
    let err: Box<dyn std::error::Error> = Box::new(StateError::TooNew(2));
    assert_eq!(err.to_string(), "schema 2 is newer than 1");
}

const RECORD: &str = r#"
schema = 1

[[entries]]
from = "worker"
run = "r1"
step = "tweaks"
kind = "tweaks"
ids = ["WPFTweaksTele"]
winutil = "26.12.13"

[[entries]]
from = "worker"
run = "r1"
step = "winrust:rust-search"
kind = "winrust"
component = "rust-search"

[[entries]]
from = "worker"
run = "r1"
step = "claim-hklm:rtaskmgr-win32"
kind = "registry"
hive = "HKLM"
key = 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe'
name = "Debugger"
type = "sz"
after = "rtaskmgr.exe"
owner = "rtaskmgr-win32"

[[entries]]
from = "worker"
run = "r1"
step = "assoc"
kind = "assoc"
before = "assoc-before.xml"

[[entries]]
from = "worker"
run = "r1"
step = "appx-remove"
kind = "appx"
names = ["Microsoft.BingNews"]
undoable = false
"#;

#[test]
fn the_undo_record_has_the_entries_of_schema_one() {
    let record: UndoRecord = toml::from_str(RECORD).expect("record");
    let entries = record.entries();
    let kinds: Vec<&str> = entries.iter().map(|e| e.step()).collect();
    assert_eq!(
        kinds,
        [
            "tweaks",
            "winrust:rust-search",
            "claim-hklm:rtaskmgr-win32",
            "assoc",
            "appx-remove"
        ]
    );
    assert!(record.entries().iter().all(|e| e.run() == "r1"));
    assert!(toml::from_str::<UndoRecord>(&RECORD.replace("winutil =", "winutl =")).is_err());
}

#[test]
fn undo_runs_in_reverse_and_lists_what_cannot_be_undone() {
    let mut record = UndoRecord::new();
    let tweaks = UndoEntry::Tweaks {
        run: "r1".into(),
        step: "tweaks".into(),
        ids: vec!["WPFTweaksTele".into()],
        winutil: "26.12.13".into(),
        undoable: true,
    };
    let widgets = UndoEntry::Tweaks {
        run: "r1".into(),
        step: "tweaks".into(),
        ids: vec!["WPFTweaksWidget".into()],
        winutil: "26.12.13".into(),
        undoable: false,
    };
    let appx = UndoEntry::Appx {
        run: "r1".into(),
        step: "appx-remove".into(),
        names: vec!["Microsoft.BingNews".into()],
        undoable: false,
    };
    let piece = winrust(WinrustComponent::RtaskmgrWin32);
    let claim = registry("claim-hklm:rtaskmgr-win32", "rtaskmgr-win32");
    let app_claim = registry("claim-hklm:argus", "argus");
    let assoc = UndoEntry::Assoc {
        run: "r2".into(),
        step: "assoc".into(),
        before: "assoc-before.xml".into(),
    };
    for e in [&tweaks, &widgets, &appx, &piece, &claim, &app_claim, &assoc] {
        record.push(Process::Worker, e.clone());
    }
    let app = UndoEntry::App {
        run: "r2".into(),
        step: "install:hypertask".into(),
        paths: vec![r"C:\Program Files\WinOSRust\apps\hypertask".into()],
        product: None,
        sha256: None,
    };
    record.push(Process::Worker, app.clone());
    let undo = undo_plan(&record, Some("S-1-5-21-1000"));
    assert_eq!(undo.steps, vec![app.clone(), assoc, claim, piece, tweaks]);
    let cannot: Vec<UndoEntry> = undo.cannot.iter().map(|(e, _)| e.clone()).collect();
    assert_eq!(cannot, vec![appx.clone(), widgets.clone()]);
    for entry in [&appx, &widgets] {
        assert!(!entry.why_not().is_empty(), "{entry:?}");
    }
    let back = UndoRecord::from_bytes(&record.to_bytes().expect("bytes")).expect("parse");
    assert!(back.entries().contains(&app));
}

fn apply(
    state: &mut State,
    record: &mut UndoRecord,
    cat: &Catalog,
    p: &Plan,
    events: &[Event],
) -> Result<(), StateError> {
    for (i, e) in events.iter().enumerate() {
        let from = p
            .steps
            .iter()
            .find(|s| s.id == e.step)
            .map_or(Process::Worker, |s| s.process);
        let log = Log::from_events(&events[..=i]);
        apply_event(state, record, cat, p, &log, from, "r1", e)?;
    }
    Ok(())
}

fn tweaks_entry() -> UndoEntry {
    UndoEntry::Tweaks {
        run: "r1".into(),
        step: "tweaks".into(),
        ids: vec!["WPFTweaksTele".into()],
        winutil: "26.12.13".into(),
        undoable: true,
    }
}

#[test]
fn a_failed_step_installs_nothing_but_keeps_what_it_applied() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["argus"]));
    let mut state = State::new(Mode::Installed, "0.1.0", sel(&["argus"]));
    let mut record = UndoRecord::new();
    let claim = registry("install:argus", "argus");
    apply(
        &mut state,
        &mut record,
        &cat,
        &p,
        &[ev("install:argus", StepStatus::Failed, vec![claim.clone()])],
    )
    .expect("event");
    assert!(state.installed.is_empty());
    assert_eq!(record.entries(), [claim].as_slice());
    for status in [StepStatus::Started, StepStatus::Skipped, StepStatus::Retry] {
        let mut record = UndoRecord::new();
        let e = ev("tweaks", status, vec![tweaks_entry()]);
        apply(&mut state, &mut record, &cat, &p, &[e]).expect("event");
        assert!(record.entries().is_empty(), "{status:?}");
    }
}

#[test]
fn successful_steps_update_the_state_and_the_record() {
    let cat = Catalog::embedded();
    let mut s = sel(&["argus", "rtaskmgr-win32", "paperbat", "kopuz"]);
    s.answers = BTreeMap::from([("task-manager".to_string(), "rtaskmgr-win32".to_string())]);
    s.tweak_level = Some(TweakLevel::Medio);
    s.appx_remove = BTreeSet::from(["Microsoft.BingNews".to_string()]);
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Once, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    let piece = winrust(WinrustComponent::RtaskmgrWin32);
    let appx = UndoEntry::Appx {
        run: "r1".into(),
        step: "appx-remove".into(),
        names: vec!["Microsoft.BingNews".into()],
        undoable: false,
    };
    let mut events = vec![
        ev("tweaks", StepStatus::Ok, vec![tweaks_entry()]),
        ev("tweaks-user", StepStatus::Ok, vec![]),
        ev("appx-remove", StepStatus::Ok, vec![appx.clone()]),
        ev("install:argus", StepStatus::AlreadyDone, vec![]),
        ev(
            "winrust:rtaskmgr-win32",
            StepStatus::Ok,
            vec![piece.clone()],
        ),
        ev("install:paperbat", StepStatus::RebootNeeded, vec![]),
        ev("install:kopuz", StepStatus::Failed, vec![]),
        ev("assoc", StepStatus::Ok, vec![]),
    ];
    apply(&mut state, &mut record, &cat, &p, &events).expect("events");
    assert_eq!(
        state
            .installed
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["argus", "paperbat", "rtaskmgr-win32"]
    );
    assert_eq!(
        state.installed["rtaskmgr-win32"].source,
        SourceKind::Winrust
    );
    assert!(!state.installed["rtaskmgr-win32"].preexisting);
    assert_eq!(
        state.installed["argus"],
        Installed {
            source: SourceKind::Winget,
            run: "r1".into(),
            preexisting: true
        }
    );
    assert_eq!(
        state.winrust,
        BTreeSet::from(["rtaskmgr-win32".to_string()])
    );
    assert_eq!(state.tweaks, vec!["WPFTweaksTele".to_string()]);
    assert_eq!(state.applied.tweak_level, Some(TweakLevel::Medio));
    assert_eq!(
        state.appx_removed,
        BTreeSet::from(["Microsoft.BingNews".to_string()])
    );
    assert_eq!(
        state.assoc,
        BTreeMap::from([(".pdf".to_string(), "paperbat".to_string())])
    );
    assert_eq!(
        state.pending,
        Some(Pending {
            run: "r1".into(),
            reboot: true,
            boot: "b1".into(),
            temp_exe: None
        })
    );
    assert!(state.owners.is_empty());
    assert_eq!(record.entries(), [tweaks_entry(), appx, piece].as_slice());
    let mut summary = ev("summary", StepStatus::Ok, vec![]);
    summary.boot = "b2".into();
    events.push(summary);
    apply(&mut state, &mut record, &cat, &p, &events).expect("summary");
    assert_eq!(
        state.owners,
        BTreeMap::from([
            ("ctrl-shift-esc".to_string(), "rtaskmgr-win32".to_string()),
            ("win".to_string(), "windows-shell".to_string()),
        ])
    );
    assert_eq!(state.pending, None);
}

#[test]
fn an_app_already_recorded_keeps_its_entry_when_found_again() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["argus"]));
    let mut state = State::new(Mode::Installed, "0.1.0", sel(&["argus"]));
    state.installed.insert(
        "argus".into(),
        Installed {
            source: SourceKind::Winget,
            run: "r0".into(),
            preexisting: false,
        },
    );
    let before = state.installed.clone();
    let mut record = UndoRecord::new();
    apply(
        &mut state,
        &mut record,
        &cat,
        &p,
        &[ev("install:argus", StepStatus::AlreadyDone, vec![])],
    )
    .expect("event");
    assert_eq!(state.installed, before);
}

#[test]
fn a_summary_before_the_reboot_keeps_it_pending_and_temp_exe_stays() {
    let cat = Catalog::embedded();
    let mut s = sel(&["argus"]);
    s.drivers = vec!["11111111-1111-4111-8111-111111111111".into()];
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Once, "0.1.0", sel(&["argus"]));
    state.pending = Some(Pending {
        run: "r0".into(),
        reboot: false,
        boot: "b0".into(),
        temp_exe: Some(r"C:\Temp\WinOSRust-1\winosrust.exe".into()),
    });
    let mut record = UndoRecord::new();
    let events = [
        ev("drivers", StepStatus::RebootNeeded, vec![]),
        ev("summary", StepStatus::Ok, vec![]),
    ];
    apply(&mut state, &mut record, &cat, &p, &events).expect("events");
    let pending = state.pending.clone().expect("still pending");
    assert!(pending.reboot);
    assert_eq!(pending.boot, "b1");
    assert!(pending.temp_exe.is_some());
    let mut after = ev("summary", StepStatus::Ok, vec![]);
    after.boot = "b2".into();
    apply(&mut state, &mut record, &cat, &p, &[after]).expect("summary");
    let pending = state.pending.expect("temp exe kept");
    assert!(!pending.reboot);
    assert!(pending.temp_exe.is_some());
}

#[test]
fn a_failed_claim_does_not_make_an_owner() {
    let mut cat = Catalog::embedded();
    let rtask = cat
        .apps
        .iter_mut()
        .find(|a| a.id == "rtaskmgr-win32")
        .expect("app");
    rtask.claim = vec![Action::Registry {
        hive: Hive::Hklm,
        key: r"SOFTWARE\x".into(),
        name: "Debugger".into(),
        value_type: RegType::Sz,
        value: "rtaskmgr.exe".into(),
        overwrite: vec![],
    }];
    let s = sel(&["rtaskmgr-win32"]);
    let p = plan(&cat, &s);
    let run = |claim: StepStatus| {
        let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
        let mut record = UndoRecord::new();
        let events = [
            ev("winrust:rtaskmgr-win32", StepStatus::Ok, vec![]),
            ev("claim-hklm:rtaskmgr-win32", claim, vec![]),
            ev("summary", StepStatus::Ok, vec![]),
        ];
        apply(&mut state, &mut record, &cat, &p, &events).expect("events");
        state.owners.get("ctrl-shift-esc").cloned()
    };
    assert_eq!(run(StepStatus::Ok).as_deref(), Some("rtaskmgr-win32"));
    assert_eq!(run(StepStatus::Failed), None);
}

#[test]
fn a_replayed_event_adds_its_undo_entries_once() {
    let cat = Catalog::embedded();
    let mut s = sel(&[]);
    s.tweak_level = Some(TweakLevel::Medio);
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Installed, "0.1.0", sel(&[]));
    let mut record = UndoRecord::new();
    let e = ev("tweaks", StepStatus::Ok, vec![tweaks_entry()]);
    apply(&mut state, &mut record, &cat, &p, &[e.clone(), e]).expect("events");
    assert_eq!(record.entries(), [tweaks_entry()].as_slice());
    assert_eq!(state.tweaks, vec!["WPFTweaksTele".to_string()]);
}

#[test]
fn uninstalling_forgets_the_app_its_keys_and_its_files() {
    let cat = Catalog::embedded();
    let s = sel(&["paperbat", "argus"]);
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    let events: Vec<Event> = p
        .steps
        .iter()
        .map(|st| ev(&st.id, StepStatus::Ok, vec![]))
        .collect();
    apply(&mut state, &mut record, &cat, &p, &events).expect("events");
    assert_eq!(state.owners["ctrl-shift-esc"], "argus");
    let Ok(Diff::Changes(c)) = diff(&state, &sel(&["paperbat"]), &cat, &Env::default()) else {
        panic!("changes");
    };
    apply(
        &mut state,
        &mut record,
        &cat,
        &c.plan,
        &[ev("uninstall:argus", StepStatus::Ok, vec![])],
    )
    .expect("uninstall");
    assert!(!state.installed.contains_key("argus"));
    assert!(!state.owners.values().any(|o| o == "argus"));
    let empty = plan(&cat, &sel(&[]));
    apply(
        &mut state,
        &mut record,
        &cat,
        &empty,
        &[ev("summary", StepStatus::Ok, vec![])],
    )
    .expect("summary");
    assert!(state.assoc.is_empty(), "{:?}", state.assoc);
}

#[test]
fn undo_entries_must_belong_to_their_step() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["argus"]));
    let mut state = State::new(Mode::Installed, "0.1.0", sel(&["argus"]));
    let mut record = UndoRecord::new();
    let foreign = registry("claim-hklm:rtaskmgr-win32", "rtaskmgr-win32");
    assert_eq!(
        apply(
            &mut state,
            &mut record,
            &cat,
            &p,
            &[ev("install:argus", StepStatus::Ok, vec![foreign])]
        ),
        Err(StateError::WrongStep {
            step: "install:argus".into(),
            entry: "claim-hklm:rtaskmgr-win32".into()
        })
    );
    assert!(record.entries().is_empty());
    assert!(state.installed.is_empty());
}

fn hkcu(step: &str, owner: &str) -> UndoEntry {
    UndoEntry::Registry {
        run: "r1".into(),
        step: step.into(),
        hive: Hive::Hkcu,
        key: r"Software\Zed".into(),
        name: "x".into(),
        value_type: RegType::Dword,
        before: None,
        after: Some("1".into()),
        owner: owner.into(),
        target: None,
    }
}

fn backed_up(step: &str, path: &str, file: &str, hash: &str) -> UndoEntry {
    let mut entry = self::file(step, path);
    if let UndoEntry::File { before, sha256, .. } = &mut entry {
        *before = Some(file.into());
        *sha256 = Some(hash.into());
    }
    entry
}

fn file(step: &str, path: &str) -> UndoEntry {
    UndoEntry::File {
        run: "r1".into(),
        step: step.into(),
        path: path.into(),
        before: None,
        sha256: None,
        written: Some("b".repeat(64)),
        owner: "zed".into(),
        target: None,
    }
}

#[test]
fn events_from_user_steps_may_only_touch_the_user_hive() {
    let cat = Catalog::embedded();
    let s = sel(&["zed", "argus"]);
    let p = plan(&cat, &s);
    let process = |id: &str| p.steps.iter().find(|st| st.id == id).expect(id).process;
    assert_eq!(process("post:zed"), Process::User);
    assert_eq!(process("summary"), Process::User);
    let settings = r"%APPDATA%\Zed\settings.json";
    let mut hklm = registry("summary", "argus");
    if let UndoEntry::Registry { key, name, .. } = &mut hklm {
        *key = r"SYSTEM\CurrentControlSet\Services\X".into();
        *name = "ImagePath".into();
    }
    let forged = [
        (ev("summary", StepStatus::Failed, vec![hklm]), "registry"),
        (
            ev(
                "post:zed",
                StepStatus::Ok,
                vec![registry("post:zed", "zed")],
            ),
            "registry",
        ),
        (
            ev(
                "post:zed",
                StepStatus::Ok,
                vec![file("post:zed", r"C:\Windows\win.ini")],
            ),
            "file",
        ),
        (
            ev(
                "post:zed",
                StepStatus::Ok,
                vec![backed_up(
                    "post:zed",
                    settings,
                    r"..\..\Windows\win.ini",
                    &"a".repeat(64),
                )],
            ),
            "file",
        ),
        (
            ev(
                "post:zed",
                StepStatus::Ok,
                vec![backed_up("post:zed", settings, r"backups\x.bak", "x")],
            ),
            "file",
        ),
        (
            ev(
                "post:zed",
                StepStatus::Ok,
                vec![{
                    let mut f = file("post:zed", settings);
                    if let UndoEntry::File { written, .. } = &mut f {
                        *written = None;
                    }
                    f
                }],
            ),
            "file",
        ),
        (
            ev(
                "post:zed",
                StepStatus::Ok,
                vec![{
                    let mut f = file("post:zed", settings);
                    if let UndoEntry::File { written, .. } = &mut f {
                        *written = Some("B".repeat(64));
                    }
                    f
                }],
            ),
            "file",
        ),
        (
            ev(
                "summary",
                StepStatus::Ok,
                vec![UndoEntry::Tweaks {
                    run: "r1".into(),
                    step: "summary".into(),
                    ids: vec!["WPFTweaksTele".into()],
                    winutil: "26.12.13".into(),
                    undoable: true,
                }],
            ),
            "tweaks",
        ),
        (
            ev(
                "summary",
                StepStatus::Ok,
                vec![UndoEntry::Appx {
                    run: "r1".into(),
                    step: "summary".into(),
                    names: vec!["Microsoft.BingNews".into()],
                    undoable: false,
                }],
            ),
            "appx",
        ),
        (
            ev(
                "summary",
                StepStatus::Ok,
                vec![UndoEntry::Winrust {
                    run: "r1".into(),
                    step: "summary".into(),
                    component: WinrustComponent::Topbar,
                }],
            ),
            "winrust",
        ),
        (
            ev(
                "summary",
                StepStatus::Ok,
                vec![UndoEntry::Assoc {
                    run: "r1".into(),
                    step: "summary".into(),
                    before: "a.xml".into(),
                }],
            ),
            "assoc",
        ),
    ];
    for (event, kind) in forged {
        let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
        let mut record = UndoRecord::new();
        assert_eq!(
            apply(
                &mut state,
                &mut record,
                &cat,
                &p,
                std::slice::from_ref(&event)
            ),
            Err(StateError::Forbidden {
                step: event.step.clone(),
                entry: kind.into()
            }),
            "{event:?}"
        );
        assert!(record.entries().is_empty());
        assert_eq!(state.owners, BTreeMap::new());
    }
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    let allowed = ev("post:zed", StepStatus::Ok, vec![file("post:zed", settings)]);
    apply(&mut state, &mut record, &cat, &p, &[allowed]).expect("catalogue file");
    assert_eq!(record.entries().len(), 1);
    let hash = "0123456789abcdef".repeat(4);
    let saved = backed_up("post:zed", settings, &format!(r"backups\{hash}.bak"), &hash);
    let allowed = ev("post:zed", StepStatus::Ok, vec![saved.clone()]);
    apply(&mut state, &mut record, &cat, &p, &[allowed]).expect("backed up file");
    assert_eq!(record.entries().len(), 2);
    let json = serde_json::to_string(&saved).expect("json");
    assert!(json.contains(&format!("\"sha256\":\"{hash}\"")), "{json}");
    let legacy = file("post:zed", settings);
    let mut renamed = saved.clone();
    if let UndoEntry::File { before, .. } = &mut renamed {
        *before = Some(format!(r"backups\{}.bak", "b".repeat(64)));
    }
    for bad in [renamed, {
        let mut e = legacy;
        if let UndoEntry::File { sha256, .. } = &mut e {
            *sha256 = Some(hash.clone());
        }
        e
    }] {
        assert!(
            apply(
                &mut state,
                &mut record,
                &cat,
                &p,
                &[ev("post:zed", StepStatus::Ok, vec![bad])]
            )
            .is_err()
        );
    }
    let stray = ev("post:zed", StepStatus::Ok, vec![hkcu("post:zed", "zed")]);
    assert_eq!(
        apply(&mut state, &mut record, &cat, &p, &[stray]),
        Err(StateError::Forbidden {
            step: "post:zed".into(),
            entry: "registry".into()
        })
    );
    let tweaks = ev(
        "install:argus",
        StepStatus::Ok,
        vec![registry("install:argus", "argus")],
    );
    apply(&mut state, &mut record, &cat, &p, &[tweaks]).expect("worker step");
}

#[test]
fn events_for_steps_outside_the_plan_are_rejected() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["argus"]));
    let mut state = State::new(Mode::Installed, "0.1.0", sel(&["argus"]));
    let mut record = UndoRecord::new();
    for step in ["tweaks", "install:glint", "uninstall:argus"] {
        assert_eq!(
            apply(
                &mut state,
                &mut record,
                &cat,
                &p,
                &[ev(step, StepStatus::Ok, vec![])]
            ),
            Err(StateError::UnknownStep(step.into()))
        );
    }
    apply(
        &mut state,
        &mut record,
        &cat,
        &p,
        &[ev("install:argus", StepStatus::Ok, vec![])],
    )
    .expect("argus");
    assert!(state.installed.contains_key("argus"));
}

#[test]
fn events_count_only_from_the_file_of_the_process_that_owns_the_step() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["argus"]));
    let mut state = State::new(Mode::Installed, "0.1.0", sel(&["argus"]));
    state.installed.insert(
        "argus".into(),
        Installed {
            source: SourceKind::Winget,
            run: "r1".into(),
            preexisting: false,
        },
    );
    let mut uninstall = p.clone();
    uninstall
        .steps
        .push(uninstall_step("argus", Process::Worker));
    let mut record = UndoRecord::new();
    for (plan, step) in [(&p, "install:argus"), (&uninstall, "uninstall:argus")] {
        let e = ev(step, StepStatus::Ok, vec![]);
        assert_eq!(
            apply_event(
                &mut state,
                &mut record,
                &cat,
                plan,
                &Log::default(),
                Process::User,
                "r1",
                &e
            ),
            Err(StateError::WrongProcess(step.into()))
        );
    }
    assert!(state.installed.contains_key("argus"));
    assert!(record.entries().is_empty());
}

fn uninstall_step(id: &str, process: Process) -> Step {
    Step {
        id: format!("uninstall:{id}"),
        phase: 6,
        process,
        action: StepAction::Uninstall(id.into()),
        deps: vec![],
    }
}

#[test]
fn replaying_a_scoop_uninstall_is_harmless() {
    let cat = Catalog::embedded();
    let mut state = State::new(Mode::Installed, "0.1.0", sel(&[]));
    state.installed.insert(
        "kopuz".into(),
        Installed {
            source: SourceKind::Scoop,
            run: "r1".into(),
            preexisting: false,
        },
    );
    let p = Plan {
        steps: vec![uninstall_step("kopuz", Process::User)],
        ..Plan::default()
    };
    let mut record = UndoRecord::new();
    let e = ev("uninstall:kopuz", StepStatus::Ok, vec![]);
    apply(&mut state, &mut record, &cat, &p, std::slice::from_ref(&e)).expect("uninstall");
    let after = state.clone();
    apply(&mut state, &mut record, &cat, &p, &[e]).expect("replay");
    assert_eq!(state, after);
    assert!(state.installed.is_empty());
}

#[test]
fn a_piece_that_was_already_there_is_never_undone() {
    let cat = Catalog::embedded();
    let s = sel(&["rtaskmgr-win32"]);
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    let e = ev(
        "winrust:rtaskmgr-win32",
        StepStatus::AlreadyDone,
        vec![winrust(WinrustComponent::RtaskmgrWin32)],
    );
    apply(&mut state, &mut record, &cat, &p, &[e]).expect("event");
    assert!(record.entries().is_empty());
    assert!(state.installed["rtaskmgr-win32"].preexisting);
}

#[test]
fn applied_levels_and_drivers_need_their_step_to_succeed() {
    let cat = Catalog::embedded();
    let mut s = sel(&[]);
    s.tweak_level = Some(TweakLevel::Medio);
    s.drivers = vec![
        "11111111-1111-4111-8111-111111111111".into(),
        "22222222-2222-4222-8222-222222222222".into(),
    ];
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    let events = [
        ev("tweaks", StepStatus::Failed, vec![tweaks_entry()]),
        ev("drivers", StepStatus::Failed, vec![]),
    ];
    apply(&mut state, &mut record, &cat, &p, &events).expect("failed");
    assert_eq!(state.applied.tweak_level, None);
    assert!(state.applied.drivers.is_empty());
    assert_eq!(state.tweaks, vec!["WPFTweaksTele".to_string()]);
    let events = [
        ev("tweaks", StepStatus::Ok, vec![tweaks_entry()]),
        ev("drivers", StepStatus::RebootNeeded, vec![]),
    ];
    apply(&mut state, &mut record, &cat, &p, &events).expect("ok");
    assert_eq!(state.applied.tweak_level, None);
    let events = [
        ev("tweaks", StepStatus::Ok, vec![tweaks_entry()]),
        ev("tweaks-user", StepStatus::Failed, vec![]),
    ];
    apply(&mut state, &mut record, &cat, &p, &events).expect("user failed");
    assert_eq!(state.applied.tweak_level, None);
    let events = [
        ev("tweaks-user", StepStatus::Ok, vec![]),
        ev("tweaks", StepStatus::Ok, vec![tweaks_entry()]),
    ];
    apply(&mut state, &mut record, &cat, &p, &events).expect("ok");
    assert_eq!(state.applied.tweak_level, Some(TweakLevel::Medio));
    assert_eq!(
        state.applied.drivers,
        BTreeSet::from([
            "11111111-1111-4111-8111-111111111111".to_string(),
            "22222222-2222-4222-8222-222222222222".to_string()
        ])
    );
}

#[test]
fn undo_keeps_settings_aimed_at_a_winrust_piece() {
    let mut record = UndoRecord::new();
    let piece = winrust(WinrustComponent::RustExplorer);
    let native = UndoEntry::Registry {
        run: "r1".into(),
        step: "post:frame-rust".into(),
        hive: Hive::Hkcu,
        key: r"Software\rs-shell".into(),
        name: "NativeDesktop".into(),
        value_type: RegType::Dword,
        before: None,
        after: Some("1".into()),
        owner: "frame-rust".into(),
        target: Some("rust-explorer".into()),
    };
    let own_setting = UndoEntry::File {
        run: "r1".into(),
        step: "post:frame-rust".into(),
        path: r"%APPDATA%\frame\settings.json".into(),
        before: None,
        sha256: None,
        written: Some("b".repeat(64)),
        owner: "frame-rust".into(),
        target: None,
    };
    record.push(Process::Worker, piece.clone());
    for e in [&native, &own_setting] {
        record.push(Process::User, e.clone());
    }
    record.sign(1, "S-1-5-21-1000");
    assert_eq!(
        undo_plan(&record, Some("S-1-5-21-1000")).steps,
        vec![native, piece]
    );
}

#[test]
fn reconcile_forgets_apps_removed_by_hand() {
    let mut state: State = toml::from_str(STATE).expect("state");
    state.installed.insert(
        "glint".into(),
        Installed {
            source: SourceKind::Msstore,
            run: "r1".into(),
            preexisting: false,
        },
    );
    let present = BTreeSet::from(["glint".to_string()]);
    let after = reconcile(&state, &present);
    assert_eq!(after.installed.keys().collect::<Vec<_>>(), ["glint"]);
    assert_eq!(
        after.owners,
        BTreeMap::from([("win-e".to_string(), "glint".to_string())])
    );
    assert_eq!(after.assoc, state.assoc);
    assert_eq!(after.winrust, state.winrust);
    assert_eq!(reconcile(&after, &present), after);
}

fn native(key: &str, name: &str) -> UndoEntry {
    UndoEntry::Registry {
        run: "r1".into(),
        step: "post:frame-rust".into(),
        hive: Hive::Hkcu,
        key: key.into(),
        name: name.into(),
        value_type: RegType::Dword,
        before: None,
        after: Some("1".into()),
        owner: "frame-rust".into(),
        target: Some("rust-explorer".into()),
    }
}

#[test]
fn user_registry_entries_must_match_the_catalogue_key_and_name() {
    let cat = Catalog::embedded();
    let s = sel(&["frame-rust", "topbar", "rust-explorer"]);
    let p = plan(&cat, &s);
    let post = p
        .steps
        .iter()
        .find(|st| st.id == "post:frame-rust")
        .expect("post step");
    assert_eq!(post.process, Process::User);
    for (key, name) in [
        (r"Software\rs-shell", "Other"),
        (r"Software\Other", "NativeDesktop"),
    ] {
        let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
        let mut record = UndoRecord::new();
        let e = ev("post:frame-rust", StepStatus::Ok, vec![native(key, name)]);
        assert_eq!(
            apply(&mut state, &mut record, &cat, &p, &[e]),
            Err(StateError::Forbidden {
                step: "post:frame-rust".into(),
                entry: "registry".into()
            }),
            "{key} {name}"
        );
    }
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    let e = ev(
        "post:frame-rust",
        StepStatus::Ok,
        vec![native(r"SOFTWARE\RS-SHELL", "nativedesktop")],
    );
    apply(&mut state, &mut record, &cat, &p, &[e]).expect("catalogue key, any case");
}

#[test]
fn undo_entries_remember_the_process_that_made_them() {
    let cat = Catalog::embedded();
    let mut s = sel(&["frame-rust", "topbar", "rust-explorer"]);
    s.tweak_level = Some(TweakLevel::Medio);
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    let events = [
        ev("tweaks", StepStatus::Ok, vec![tweaks_entry()]),
        ev(
            "post:frame-rust",
            StepStatus::Ok,
            vec![native(r"Software\rs-shell", "NativeDesktop")],
        ),
    ];
    apply(&mut state, &mut record, &cat, &p, &events).expect("events");
    let from: Vec<Process> = record.recorded().iter().map(|r| r.from).collect();
    assert_eq!(from, [Process::Worker, Process::User]);
    let bytes = record.to_bytes().expect("bytes");
    let text = String::from_utf8(bytes.clone()).expect("utf8");
    assert!(text.contains("\"from\": \"user\""), "{text}");
    assert_eq!(UndoRecord::from_bytes(&bytes), Ok(record));
    for bad in [
        text.replacen("\"from\": \"user\"", "\"from\": \"user\", \"bogus\": 1", 1),
        text.replacen("\"from\": \"user\"", "\"from\": \"admin\"", 1),
        text.replacen("\"from\": \"user\",", "", 1),
    ] {
        assert!(UndoRecord::from_bytes(bad.as_bytes()).is_err(), "{bad}");
    }
}

fn user_tweaks(ids: &[&str], winutil: &str) -> UndoEntry {
    UndoEntry::Tweaks {
        run: "r1".into(),
        step: "tweaks-user".into(),
        ids: ids.iter().map(|id| (*id).to_owned()).collect(),
        winutil: winutil.into(),
        undoable: true,
    }
}

#[test]
fn the_user_tweaks_step_may_only_record_tweaks_of_its_level() {
    let cat = Catalog::embedded();
    let mut s = sel(&[]);
    s.tweak_level = Some(TweakLevel::Medio);
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    let own = user_tweaks(&["WPFTweaksEndTaskOnTaskbar"], "26.12.13");
    let e = ev("tweaks-user", StepStatus::Ok, vec![own.clone()]);
    apply(&mut state, &mut record, &cat, &p, &[e]).expect("own level");
    assert_eq!(record.recorded()[0].from, Process::User);
    assert_eq!(record.entries(), [own]);
    for bad in [
        user_tweaks(&["WPFTweaksRemoveOneDrive"], "26.12.13"),
        user_tweaks(&["WPFTweaksTele"], "26.12.13"),
        user_tweaks(&["WPFTweaksEndTaskOnTaskbar"], "1.0"),
        registry("tweaks-user", "argus"),
    ] {
        let mut record = UndoRecord::new();
        let e = ev("tweaks-user", StepStatus::Ok, vec![bad.clone()]);
        let err = apply(&mut state, &mut record, &cat, &p, &[e]).expect_err("refused");
        assert!(
            matches!(err, StateError::Forbidden { .. }),
            "{bad:?}: {err:?}"
        );
        assert!(record.entries().is_empty());
    }
}

fn self_install() -> UndoEntry {
    UndoEntry::SelfInstall {
        run: "r1".into(),
        step: "self-install".into(),
        exe: r"C:\Program Files\WinOSRust\winosrust.exe".into(),
        shortcut: r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinOSRust.lnk".into(),
        key: r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WinOSRust".into(),
    }
}

fn env_entry(step: &str, name: &str) -> UndoEntry {
    UndoEntry::Registry {
        run: "r1".into(),
        step: step.into(),
        hive: Hive::Hkcu,
        key: "Environment".into(),
        name: name.into(),
        value_type: RegType::Sz,
        before: None,
        after: Some("1".into()),
        owner: "hyperbox".into(),
        target: None,
    }
}

fn scoop_entry(step: &str) -> UndoEntry {
    UndoEntry::Scoop {
        run: "r1".into(),
        step: step.into(),
        app: "ouch".into(),
    }
}

#[test]
fn the_installed_copy_is_recorded_but_undo_leaves_it_for_uninstall_self() {
    let cat = Catalog::embedded();
    let s = sel(&["argus"]);
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Installed, "0.1.0", s);
    let mut record = UndoRecord::new();
    apply(
        &mut state,
        &mut record,
        &cat,
        &p,
        &[ev("self-install", StepStatus::Ok, vec![self_install()])],
    )
    .expect("self-install");
    assert_eq!(record.entries(), vec![self_install()]);
    let bytes = record.to_bytes().expect("bytes");
    assert!(
        String::from_utf8_lossy(&bytes).contains("\"kind\": \"selfinstall\""),
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    assert_eq!(UndoRecord::from_bytes(&bytes).expect("read"), record);
    let undo = undo_plan(&record, Some("S-1-5-21-1000"));
    assert!(undo.steps.is_empty() && undo.cannot.is_empty(), "{undo:?}");
}

#[test]
fn only_the_worker_step_may_record_the_installed_copy() {
    let cat = Catalog::embedded();
    let s = sel(&["argus"]);
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Installed, "0.1.0", s);
    let mut record = UndoRecord::new();
    let e = ev("self-install", StepStatus::Ok, vec![self_install()]);
    let log = Log::from_events(std::slice::from_ref(&e));
    assert!(
        apply_event(
            &mut state,
            &mut record,
            &cat,
            &p,
            &log,
            Process::User,
            "r1",
            &e
        )
        .is_err()
    );
    assert!(record.entries().is_empty());
}

#[test]
fn user_steps_may_record_their_env_values_and_scoop_apps() {
    let cat = Catalog::embedded();
    let s = sel(&["hyperbox", "ouch", "zed"]);
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    let good = [
        ev(
            "post:hyperbox",
            StepStatus::Ok,
            vec![env_entry("post:hyperbox", "HYPERBOX_NO_ANALYTICS")],
        ),
        ev(
            "install:ouch",
            StepStatus::Ok,
            vec![scoop_entry("install:ouch")],
        ),
    ];
    apply(&mut state, &mut record, &cat, &p, &good).expect("allowed");
    assert_eq!(record.recorded().len(), 2);
    assert!(record.recorded().iter().all(|r| r.from == Process::User));
    assert!(state.installed.contains_key("ouch"));

    let forged = [
        ev(
            "post:hyperbox",
            StepStatus::Ok,
            vec![env_entry("post:hyperbox", "PATH")],
        ),
        ev(
            "post:zed",
            StepStatus::Ok,
            vec![env_entry("post:zed", "HYPERBOX_NO_ANALYTICS")],
        ),
        ev("post:zed", StepStatus::Ok, vec![scoop_entry("post:zed")]),
        ev("summary", StepStatus::Ok, vec![scoop_entry("summary")]),
    ];
    for event in forged {
        let kind = match &event.undo[0] {
            UndoEntry::Scoop { .. } => "scoop",
            _ => "registry",
        };
        assert_eq!(
            apply(
                &mut state,
                &mut record,
                &cat,
                &p,
                std::slice::from_ref(&event)
            ),
            Err(StateError::Forbidden {
                step: event.step.clone(),
                entry: kind.into()
            }),
            "{event:?}"
        );
    }
    let worker = sel(&["argus"]);
    let wp = plan(&cat, &worker);
    let mut fresh = UndoRecord::new();
    let mut ws = State::new(Mode::Installed, "0.1.0", worker.clone());
    assert_eq!(
        apply(
            &mut ws,
            &mut fresh,
            &cat,
            &wp,
            &[ev(
                "install:argus",
                StepStatus::Ok,
                vec![scoop_entry("install:argus")]
            )]
        ),
        Err(StateError::Forbidden {
            step: "install:argus".into(),
            entry: "scoop".into()
        })
    );
}

#[test]
fn scoop_apps_are_undone_only_for_the_account_that_installed_them() {
    let mut record = UndoRecord::new();
    let entry = scoop_entry("install:ouch");
    record.push(Process::User, entry.clone());
    record.sign(0, "S-1-5-21-1000");
    let undo = undo_plan(&record, Some("S-1-5-21-1000"));
    assert_eq!(undo.steps, vec![entry.clone()]);
    let other = undo_plan(&record, Some("S-1-5-21-2000"));
    assert!(other.steps.is_empty());
    assert_eq!(other.cannot, vec![(entry.clone(), FOREIGN)]);
    let back = UndoRecord::from_bytes(&record.to_bytes().expect("bytes")).expect("parse");
    assert_eq!(back.entries(), vec![entry]);
}

fn uninstall_entry(step: &str) -> UndoEntry {
    UndoEntry::Uninstall {
        run: "r1".into(),
        step: step.into(),
        key: "RustyRAR".into(),
        command: r#""C:\Users\ana\AppData\Local\Programs\RustyRAR\uninstall.exe" /S"#.into(),
        quiet: true,
    }
}

#[test]
fn per_user_installs_record_their_uninstall_entry_from_the_user_only() {
    let cat = Catalog::embedded();
    let s = sel(&["rustyrar", "hyperbox", "argus"]);
    let p = plan(&cat, &s);
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    let good = ev(
        "install:rustyrar",
        StepStatus::Ok,
        vec![uninstall_entry("install:rustyrar")],
    );
    apply(&mut state, &mut record, &cat, &p, &[good]).expect("allowed");
    assert_eq!(record.recorded()[0].from, Process::User);
    assert!(state.installed.contains_key("rustyrar"));
    for event in [
        ev(
            "post:hyperbox",
            StepStatus::Ok,
            vec![uninstall_entry("post:hyperbox")],
        ),
        ev(
            "install:argus",
            StepStatus::Ok,
            vec![uninstall_entry("install:argus")],
        ),
    ] {
        assert_eq!(
            apply(
                &mut state,
                &mut record,
                &cat,
                &p,
                std::slice::from_ref(&event)
            ),
            Err(StateError::Forbidden {
                step: event.step.clone(),
                entry: "uninstall".into()
            }),
            "{event:?}"
        );
    }
    let mut only = UndoRecord::new();
    let entry = uninstall_entry("install:rustyrar");
    only.push(Process::User, entry.clone());
    let undo = undo_plan(&only, Some("S-1-5-21-1000"));
    assert!(undo.steps.is_empty());
    assert_eq!(undo.cannot, vec![(entry.clone(), FOREIGN)]);
    only.sign(0, "S-1-5-21-1000");
    assert_eq!(
        undo_plan(&only, Some("S-1-5-21-1000")).steps,
        vec![entry.clone()]
    );
    let back = UndoRecord::from_bytes(&only.to_bytes().expect("bytes")).expect("parse");
    assert_eq!(back.entries(), vec![entry]);
}

#[test]
fn user_values_too_long_for_the_record_are_refused() {
    let cat = Catalog::embedded();
    let s = sel(&["hyperbox", "rustyrar"]);
    let p = plan(&cat, &s);
    let sized = |before: usize, after: usize| {
        let mut entry = env_entry("post:hyperbox", "HYPERBOX_NO_ANALYTICS");
        if let UndoEntry::Registry {
            before: b,
            after: a,
            ..
        } = &mut entry
        {
            *b = Some("b".repeat(before));
            *a = Some("a".repeat(after));
        }
        ev("post:hyperbox", StepStatus::Ok, vec![entry])
    };
    let mut long_command = uninstall_entry("install:rustyrar");
    if let UndoEntry::Uninstall { command, .. } = &mut long_command {
        *command = "c".repeat(VALUE_CAP + 1);
    }
    let forged = [
        (sized(VALUE_CAP + 1, 1), "registry"),
        (sized(1, VALUE_CAP + 1), "registry"),
        (
            ev("install:rustyrar", StepStatus::Ok, vec![long_command]),
            "uninstall",
        ),
    ];
    for (event, kind) in forged {
        let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
        let mut record = UndoRecord::new();
        assert_eq!(
            apply(
                &mut state,
                &mut record,
                &cat,
                &p,
                std::slice::from_ref(&event)
            ),
            Err(StateError::Forbidden {
                step: event.step.clone(),
                entry: kind.into()
            })
        );
        assert!(record.entries().is_empty());
    }
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    apply(
        &mut state,
        &mut record,
        &cat,
        &p,
        &[sized(VALUE_CAP, VALUE_CAP)],
    )
    .expect("at the cap");
}
