use std::fs;
use std::path::PathBuf;

use winosrust_core::atomic::write_atomic;
use winosrust_core::catalog::{Catalog, Hive, WinrustComponent};
use winosrust_core::plan::Process;
use winosrust_core::rules::{Env, Prompt, Resolution, Selection, TweakLevel, resolve};
use winosrust_core::run::{Event, Log, LogError, StepStatus, append_line};
use winosrust_core::state::{
    Installed, Mode, SourceKind, State, StateError, UndoEntry, UndoRecord, undo_plan,
};
use winosrust_core::undo::FOREIGN;

const STATE_V1: &str = include_str!("fixtures/state-v1.json");
const RECORD_V1: &str = include_str!("fixtures/record-v1.json");
const SELECTION_V1: &str = include_str!("fixtures/selection-v1.json");
const STATE_V1_FIELDS: &str = include_str!("fixtures/state-v1-fields.json");
const RECORD_V1_FIELDS: &str = include_str!("fixtures/record-v1-fields.json");

#[test]
fn schema_one_state_still_loads() {
    let state = State::from_bytes(STATE_V1.as_bytes()).expect("state v1");
    assert_eq!((state.schema, state.mode), (1, Mode::Installed));
    assert_eq!(state.catalog_version, "0.3.0");
    assert_eq!(state.selection.tweak_level, Some(TweakLevel::Medio));
    assert_eq!(
        state.installed["rtaskmgr-win32"],
        Installed {
            source: SourceKind::Winrust,
            run: "r2".into(),
            preexisting: false
        }
    );
    assert_eq!(state.owners["win-e"], "glint");
    assert_eq!(state.assoc["folders"], "glint");
    assert!(state.winrust.contains("rtaskmgr-win32"));
    let pending = state.pending.clone().expect("pending");
    assert!(pending.reboot && pending.temp_exe.is_none());
    let bytes = state.to_bytes().expect("bytes");
    assert_eq!(State::from_bytes(&bytes), Ok(state));
}

#[test]
fn schema_one_record_still_loads_and_undoes() {
    let record = UndoRecord::from_bytes(RECORD_V1.as_bytes()).expect("record v1");
    assert_eq!(record.schema(), 1);
    assert_eq!(record.entries().len(), 7);
    assert!(matches!(
        &record.entries()[3],
        UndoEntry::Registry { hive: Hive::Hklm, before: None, owner, .. } if owner == "rtaskmgr-win32"
    ));
    assert!(record.recorded().iter().all(|r| r.from == Process::Worker));
    let undo = undo_plan(&record, Some("S-1-5-21-1000"));
    let steps: Vec<&str> = undo.steps.iter().map(UndoEntry::step).collect();
    assert_eq!(
        steps,
        [
            "assoc",
            "claim-hklm:rtaskmgr-win32",
            "winrust:rtaskmgr-win32",
            "tweaks"
        ]
    );
    assert_eq!(undo.cannot.len(), 2);
    let invalid: Vec<&str> = undo.invalid.iter().map(UndoEntry::step).collect();
    assert_eq!(invalid, ["claim:rtaskmgr-win32"]);
    let bytes = record.to_bytes().expect("bytes");
    assert_eq!(UndoRecord::from_bytes(&bytes), Ok(record));
}

#[test]
fn schema_one_selection_still_loads_and_resolves() {
    let sel = Selection::from_bytes(SELECTION_V1.as_bytes()).expect("selection v1");
    assert_eq!(sel.catalog_version.as_deref(), Some("0.3.0"));
    assert_eq!(
        sel.themes.prompt,
        Some(Prompt::Starship("tokyo-night".into()))
    );
    assert_eq!(sel.retry, vec!["argus".to_string()]);
    assert!(matches!(
        resolve(&Catalog::embedded(), &sel, &Env::default()),
        Ok(Resolution::Plan(_))
    ));
}

#[test]
fn an_exported_profile_round_trips() {
    let sel = Selection::from_bytes(SELECTION_V1.as_bytes()).expect("selection v1");
    let bytes = sel.to_bytes().expect("bytes");
    assert_eq!(Selection::from_bytes(&bytes), Ok(sel.clone()));
    let empty = Selection::default();
    assert_eq!(
        Selection::from_bytes(&empty.to_bytes().expect("bytes")),
        Ok(empty)
    );
    assert_eq!(Selection::from_bytes(b"{}"), Ok(Selection::default()));
}

#[test]
fn the_schema_is_read_before_the_fields() {
    let newer = STATE_V1.replacen("\"schema\": 1", "\"schema\": 2, \"future\": true", 1);
    assert_eq!(
        State::from_bytes(newer.as_bytes()),
        Err(StateError::TooNew(2))
    );
    let newer = RECORD_V1.replacen("\"schema\": 1", "\"schema\": 3", 1);
    assert_eq!(
        UndoRecord::from_bytes(newer.as_bytes()),
        Err(StateError::TooNew(3))
    );
    let none = STATE_V1.replacen("\"schema\": 1,", "", 1);
    assert_eq!(
        State::from_bytes(none.as_bytes()),
        Err(StateError::NoSchema)
    );
    assert_eq!(
        UndoRecord::from_bytes(b"{\"entries\": []}"),
        Err(StateError::NoSchema)
    );
}

#[test]
fn unknown_fields_and_broken_json_are_rejected() {
    let extra = STATE_V1.replacen("\"schema\": 1", "\"schema\": 1, \"future\": true", 1);
    assert!(matches!(
        State::from_bytes(extra.as_bytes()),
        Err(StateError::Invalid(_))
    ));
    assert!(matches!(
        State::from_bytes(b"{\"schema\": 1"),
        Err(StateError::Invalid(_))
    ));
    assert!(matches!(
        State::from_bytes(b"[]"),
        Err(StateError::Invalid(_))
    ));
    let typo = SELECTION_V1.replacen("\"retry\"", "\"retri\"", 1);
    assert!(matches!(
        Selection::from_bytes(typo.as_bytes()),
        Err(StateError::Invalid(_))
    ));
    let bad = RECORD_V1.replacen(
        "\"winutil\": \"26.12.13\" }",
        "\"winutil\": \"26.12.13\", \"x\": 1 }",
        1,
    );
    assert!(matches!(
        UndoRecord::from_bytes(bad.as_bytes()),
        Err(StateError::Invalid(_))
    ));
    assert_eq!(
        StateError::Invalid("x".into()).text(),
        "Los datos guardados están dañados y no se pueden leer."
    );
}

fn event(step: &str, status: StepStatus) -> Event {
    Event {
        t: 1_766_700_000,
        boot: "b1".into(),
        step: step.into(),
        status,
        code: Some(-1978334967),
        ms: 1200,
        tail: vec!["line 1".into(), "línea 2".into()],
        undo: vec![UndoEntry::Winrust {
            run: "r1".into(),
            step: step.into(),
            component: WinrustComponent::Topbar,
        }],
    }
}

#[test]
fn events_are_one_json_object_per_line() {
    let a = event("winrust:topbar", StepStatus::Started);
    let b = event("winrust:topbar", StepStatus::Ok);
    let line = a.to_line().expect("line");
    assert!(
        line.ends_with('\n') && line.matches('\n').count() == 1,
        "{line:?}"
    );
    let text = format!("{line}{}", b.to_line().expect("line"));
    assert_eq!(Log::parse(text.as_bytes()), Ok(vec![a, b]));
    let log = Log::from_lines(text.as_bytes()).expect("log");
    assert_eq!(log.status("winrust:topbar"), Some(StepStatus::Ok));
    assert_eq!(Log::from_lines(b""), Ok(Log::default()));
}

#[test]
fn a_truncated_last_line_is_skipped() {
    let ok = event("restore", StepStatus::Ok).to_line().expect("line");
    let cut = &event("drivers", StepStatus::Ok).to_line().expect("line")[..20];
    let text = format!("{ok}{cut}");
    let log = Log::from_lines(text.as_bytes()).expect("log");
    assert_eq!(log.status("restore"), Some(StepStatus::Ok));
    assert_eq!(log.status("drivers"), None);
    let whole = event("drivers", StepStatus::Ok).to_line().expect("line");
    let unterminated = format!("{ok}{}", whole.trim_end());
    assert_eq!(
        Log::from_lines(unterminated.as_bytes())
            .expect("log")
            .status("drivers"),
        Some(StepStatus::Ok)
    );
}

#[test]
fn a_bad_line_in_the_middle_is_an_error() {
    let ok = event("restore", StepStatus::Ok).to_line().expect("line");
    let text = format!("{ok}{{\"broken\"\n{ok}");
    assert!(matches!(
        Log::from_lines(text.as_bytes()),
        Err(LogError { line: 2, .. })
    ));
    let terminated = format!("{ok}{{\"broken\"\n");
    assert!(matches!(
        Log::from_lines(terminated.as_bytes()),
        Err(LogError { line: 2, .. })
    ));
    let unknown = format!("{ok}{}\n", ok.trim_end().replacen('{', "{\"extra\":1,", 1));
    assert!(matches!(
        Log::from_lines(unknown.as_bytes()),
        Err(LogError { line: 2, .. })
    ));
    let err: Box<dyn std::error::Error> = Box::new(LogError {
        line: 2,
        message: "eof".into(),
    });
    assert_eq!(err.to_string(), "event line 2: eof");
}

#[test]
fn a_line_cut_inside_a_character_counts_as_truncated() {
    let ok = event("restore", StepStatus::Ok).to_line().expect("line");
    let whole = event("drivers", StepStatus::Ok).to_line().expect("line");
    let cut = whole.find('í').expect("accent") + 1;
    let mut bytes = ok.clone().into_bytes();
    bytes.extend_from_slice(&whole.as_bytes()[..cut]);
    assert!(std::str::from_utf8(&bytes).is_err());
    let log = Log::from_lines(&bytes).expect("log");
    assert_eq!(log.status("restore"), Some(StepStatus::Ok));
    assert_eq!(log.status("drivers"), None);
    let mut middle = whole.as_bytes()[..cut].to_vec();
    middle.extend_from_slice(b"\n");
    middle.extend_from_slice(ok.as_bytes());
    assert!(matches!(
        Log::from_lines(&middle),
        Err(LogError { line: 1, .. })
    ));
}

#[test]
fn appending_after_a_power_cut_drops_the_partial_line() {
    let dir = scratch("append");
    let path = dir.join("worker.log");
    let first = event("restore", StepStatus::Ok);
    let second = event("drivers", StepStatus::Ok);
    append_line(&path, &first).expect("first");
    let line = first.to_line().expect("line");
    let mut bytes = fs::read(&path).expect("read");
    assert_eq!(bytes, line.as_bytes());
    bytes.extend_from_slice(&second.to_line().expect("line").as_bytes()[..30]);
    fs::write(&path, &bytes).expect("cut");
    append_line(&path, &second).expect("second");
    let events = Log::parse(&fs::read(&path).expect("read")).expect("events");
    assert_eq!(events, vec![first.clone(), second.clone()]);
    fs::write(&path, line.trim_end()).expect("unterminated");
    append_line(&path, &second).expect("after unterminated");
    let events = Log::parse(&fs::read(&path).expect("read")).expect("events");
    assert_eq!(events, vec![first, second]);
}

#[test]
fn schema_one_files_with_the_newer_fields_load() {
    let state = State::from_bytes(STATE_V1_FIELDS.as_bytes()).expect("state");
    assert!(state.installed["argus"].preexisting);
    assert!(!state.installed["glint"].preexisting);
    assert_eq!(state.applied.tweak_level, Some(TweakLevel::Basico));
    assert_eq!(state.applied.drivers.len(), 1);
    let bytes = state.to_bytes().expect("bytes");
    assert_eq!(State::from_bytes(&bytes), Ok(state));
    let record = UndoRecord::from_bytes(RECORD_V1_FIELDS.as_bytes()).expect("record");
    let from: Vec<Process> = record.recorded().iter().map(|r| r.from).collect();
    assert_eq!(from, [Process::Worker, Process::User, Process::User]);
    assert!(matches!(
        &record.entries()[1],
        UndoEntry::Registry { owner, target: Some(t), .. } if owner == "frame-rust" && t == "rust-explorer"
    ));
    assert!(record.recorded().iter().all(|r| r.sid.is_none()));
    let undo = undo_plan(&record, Some("S-1-5-21-1000"));
    let steps: Vec<&str> = undo.steps.iter().map(UndoEntry::step).collect();
    assert_eq!(steps, ["winrust:rust-explorer"]);
    let foreign: Vec<&str> = undo
        .cannot
        .iter()
        .filter(|(_, why)| *why == FOREIGN)
        .map(|(e, _)| e.step())
        .collect();
    assert_eq!(foreign, ["post:frame-rust"]);
    let bytes = record.to_bytes().expect("bytes");
    assert_eq!(UndoRecord::from_bytes(&bytes), Ok(record));
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("atomic")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

#[test]
fn atomic_write_replaces_the_file_and_leaves_no_temp() {
    let dir = scratch("replace");
    let path = dir.join("state.json");
    write_atomic(&path, b"first").expect("first write");
    assert_eq!(fs::read(&path).expect("read"), b"first");
    write_atomic(&path, b"second").expect("second write");
    assert_eq!(fs::read(&path).expect("read"), b"second");
    let names: Vec<String> = fs::read_dir(&dir)
        .expect("dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["state.json"]);
}

#[test]
fn atomic_write_into_a_missing_folder_fails_and_creates_nothing() {
    let dir = scratch("missing");
    let path = dir.join("nope").join("state.json");
    assert!(write_atomic(&path, b"x").is_err());
    assert!(!dir.join("nope").exists());
}

#[test]
fn a_saved_state_reads_back() {
    let dir = scratch("state");
    let path = dir.join("state.json");
    let state = State::from_bytes(STATE_V1.as_bytes()).expect("state v1");
    write_atomic(&path, &state.to_bytes().expect("bytes")).expect("write");
    assert_eq!(
        State::from_bytes(&fs::read(&path).expect("read")),
        Ok(state)
    );
}

#[test]
fn a_plan_survives_a_json_round_trip() {
    let cat = Catalog::embedded();
    let mut s = Selection {
        picked: [
            "argus",
            "glint",
            "kopuz",
            "paperbat",
            "zed",
            "rtaskmgr-win32",
            "frame-rust",
            "topbar",
            "rust-explorer",
        ]
        .iter()
        .map(|id| id.to_string())
        .collect(),
        tweak_level: Some(TweakLevel::Medio),
        drivers: vec!["11111111-1111-4111-8111-111111111111".into()],
        ..Selection::default()
    };
    s.appx_remove.insert("Microsoft.BingNews".into());
    let plan = match resolve(&cat, &s, &Env::default()) {
        Ok(Resolution::Plan(plan)) => plan,
        Ok(Resolution::Questions(q)) => {
            s.answers = q
                .iter()
                .map(|q| (q.role.clone(), q.default.clone()))
                .collect();
            match resolve(&cat, &s, &Env::default()) {
                Ok(Resolution::Plan(plan)) => plan,
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other:?}"),
    };
    assert!(plan.steps.len() > 10);
    let bytes = serde_json::to_vec(&plan).expect("json");
    let back: winosrust_core::plan::Plan = serde_json::from_slice(&bytes).expect("plan");
    assert_eq!(back, plan);
    let text = String::from_utf8(bytes).expect("utf8");
    assert!(text.contains("\"process\":\"user\""), "{text}");
}
