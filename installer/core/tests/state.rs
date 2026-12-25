use std::collections::{BTreeMap, BTreeSet};

use winosrust_core::catalog::{Action, Catalog, Hive, RegType, WinrustComponent};
use winosrust_core::plan::Plan;
use winosrust_core::rules::{Env, Resolution, Selection, resolve};
use winosrust_core::run::{Event, Log, StepStatus};
use winosrust_core::state::{
    Installed, Mode, Pending, SCHEMA, SourceKind, State, StateError, UndoEntry, UndoRecord,
    apply_event, check_schema, reconcile, undo_plan,
};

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
run = "r1"
step = "tweaks"
kind = "tweaks"
ids = ["WPFTweaksTele"]
winutil = "26.12.13"

[[entries]]
run = "r1"
step = "winrust:rust-search"
kind = "winrust"
component = "rust-search"

[[entries]]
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
run = "r1"
step = "assoc"
kind = "assoc"
before = "assoc-before.xml"

[[entries]]
run = "r1"
step = "appx-remove"
kind = "appx"
names = ["Microsoft.BingNews"]
undoable = false
"#;

#[test]
fn the_undo_record_has_the_entries_of_schema_one() {
    let record: UndoRecord = toml::from_str(RECORD).expect("record");
    let kinds: Vec<&str> = record.entries().iter().map(|e| e.step()).collect();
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
        record.push(e.clone());
    }
    let undo = undo_plan(&record);
    assert_eq!(undo.steps, vec![assoc, claim, piece, tweaks]);
    assert_eq!(undo.cannot, vec![appx, widgets]);
}

fn apply(
    state: &mut State,
    record: &mut UndoRecord,
    cat: &Catalog,
    p: &Plan,
    events: &[Event],
) -> Result<(), StateError> {
    for (i, e) in events.iter().enumerate() {
        let log = Log::from_events(&events[..=i]);
        apply_event(state, record, cat, p, &log, "r1", e)?;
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
    let p = plan(&cat, &sel(&["argus"]));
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
    let p = plan(&cat, &sel(&[]));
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
    apply(
        &mut state,
        &mut record,
        &cat,
        &p,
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
        owner: "frame-rust".into(),
        target: None,
    };
    for e in [&piece, &native, &own_setting] {
        record.push(e.clone());
    }
    assert_eq!(undo_plan(&record).steps, vec![native, piece]);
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
