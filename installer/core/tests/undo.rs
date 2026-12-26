use std::collections::BTreeMap;

use winosrust_core::catalog::{Hive, RegType, WinrustComponent};
use winosrust_core::plan::Process;
use winosrust_core::rules::{Selection, TweakLevel};
use winosrust_core::state::{Installed, Mode, Recorded, SourceKind, State, UndoEntry, UndoRecord};
use winosrust_core::undo::{UndoResult, accepted, forget, undo_plan, why};

const IFEO: &str =
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";

fn tweaks(step: &str, ids: &[&str], undoable: bool) -> UndoEntry {
    UndoEntry::Tweaks {
        run: "r1".into(),
        step: step.into(),
        ids: ids.iter().map(|id| (*id).to_owned()).collect(),
        winutil: "26.12.13".into(),
        undoable,
    }
}

fn piece(component: WinrustComponent) -> UndoEntry {
    UndoEntry::Winrust {
        run: "r1".into(),
        step: format!("winrust:{}", component.id()),
        component,
    }
}

fn reg(hive: Hive, key: &str, value_type: RegType, before: Option<&str>, owner: &str) -> UndoEntry {
    UndoEntry::Registry {
        run: "r1".into(),
        step: format!("claim:{owner}"),
        hive,
        key: key.into(),
        name: "Debugger".into(),
        value_type,
        before: before.map(str::to_owned),
        after: Some("1".into()),
        owner: owner.into(),
        target: None,
    }
}

fn file(path: &str, owner: &str) -> UndoEntry {
    UndoEntry::File {
        run: "r1".into(),
        step: format!("post:{owner}"),
        path: path.into(),
        before: None,
        owner: owner.into(),
        target: None,
    }
}

fn assoc(before: &str) -> UndoEntry {
    UndoEntry::Assoc {
        run: "r1".into(),
        step: "assoc".into(),
        before: before.into(),
    }
}

fn appx() -> UndoEntry {
    UndoEntry::Appx {
        run: "r1".into(),
        step: "appx-remove".into(),
        names: vec!["Microsoft.BingNews".into()],
        undoable: false,
    }
}

fn record(entries: &[(Process, &UndoEntry)]) -> UndoRecord {
    let mut record = UndoRecord::new();
    for (from, entry) in entries {
        record.push(*from, (*entry).clone());
    }
    record
}

const W: Process = Process::Worker;
const U: Process = Process::User;
const RT: &str = "rtaskmgr-win32";

#[test]
fn the_undo_splits_into_an_elevated_pass_and_a_pass_without_elevation() {
    let machine = tweaks("tweaks", &["WPFTweaksTele"], true);
    let widgets = tweaks("tweaks", &["WPFTweaksWidget"], false);
    let user = tweaks("tweaks-user", &["WPFTweaksEndTaskOnTaskbar"], true);
    let rt = piece(WinrustComponent::RtaskmgrWin32);
    let hklm = reg(Hive::Hklm, IFEO, RegType::Sz, None, RT);
    let hkcu = reg(
        Hive::Hkcu,
        r"Software\rtaskmgr",
        RegType::Dword,
        Some("0"),
        RT,
    );
    let own = file(r"%APPDATA%\WinRust\shortcuts.txt", RT);
    let app_claim = reg(Hive::Hklm, IFEO, RegType::Sz, None, "argus");
    let before = assoc("assoc-before.xml");
    let gone = appx();
    let r = record(&[
        (W, &machine),
        (W, &widgets),
        (U, &user),
        (W, &gone),
        (W, &rt),
        (W, &hklm),
        (U, &hkcu),
        (U, &own),
        (W, &app_claim),
        (W, &before),
    ]);
    let plan = undo_plan(&r);
    assert_eq!(
        plan.worker,
        [before.clone(), hklm.clone(), rt.clone(), machine.clone()]
    );
    assert_eq!(plan.user, [own.clone(), hkcu.clone(), user.clone()]);
    assert_eq!(plan.steps, [before, own, hkcu, hklm, rt, user, machine]);
    assert_eq!(plan.cannot, [gone, widgets]);
    assert!(plan.invalid.is_empty());
}

#[test]
fn entries_from_the_wrong_side_or_with_bad_targets_are_never_replayed() {
    let bad = [
        (U, reg(Hive::Hklm, IFEO, RegType::Sz, None, RT)),
        (
            W,
            reg(Hive::Hkcu, r"Software\rtaskmgr", RegType::Sz, None, RT),
        ),
        (U, piece(WinrustComponent::RustSearch)),
        (U, assoc("assoc-before.xml")),
        (W, file(r"%APPDATA%\WinRust\shortcuts.txt", RT)),
        (U, file(r"%APPDATA%\..\..\Windows\win.ini", RT)),
        (U, file(r"%PROGRAMDATA%\WinOSRust\state.json", RT)),
        (U, file(r"C:\Windows\win.ini", RT)),
        (U, file(r"%APPDATA%\WinRust\a:b", RT)),
        (
            U,
            reg(Hive::Hkcu, r"Software\..\rtaskmgr", RegType::Sz, None, RT),
        ),
        (
            U,
            reg(Hive::Hkcu, r"\Software\rtaskmgr", RegType::Sz, None, RT),
        ),
        (
            U,
            reg(Hive::Hkcu, r"Software\\rtaskmgr", RegType::Sz, None, RT),
        ),
        (U, reg(Hive::Hkcu, "", RegType::Sz, None, RT)),
        (
            U,
            reg(
                Hive::Hkcu,
                r"Software\rtaskmgr",
                RegType::Dword,
                Some("x"),
                RT,
            ),
        ),
        (W, assoc(r"..\state.json")),
        (W, assoc("assoc-before.txt")),
        (W, tweaks("tweaks", &[], true)),
    ];
    let mut entries: Vec<(Process, &UndoEntry)> = bad.iter().map(|(p, e)| (*p, e)).collect();
    let rt = piece(WinrustComponent::RtaskmgrWin32);
    entries.insert(0, (W, &rt));
    let plan = undo_plan(&record(&entries));
    assert_eq!(plan.worker, [rt]);
    assert!(plan.user.is_empty(), "{:?}", plan.user);
    assert_eq!(plan.invalid.len(), bad.len());
    assert!(plan.cannot.is_empty());
}

#[test]
fn what_cannot_be_undone_says_why() {
    assert!(why(&appx()).contains("Microsoft Store"));
    assert!(why(&tweaks("tweaks", &["WPFTweaksWidget"], false)).contains("WinUtil"));
}

#[test]
fn undoing_forgets_what_was_reverted_and_keeps_the_rest() {
    let machine = tweaks("tweaks", &["WPFTweaksTele"], true);
    let widgets = tweaks("tweaks", &["WPFTweaksWidget"], false);
    let rt = piece(WinrustComponent::RtaskmgrWin32);
    let search = piece(WinrustComponent::RustSearch);
    let before = assoc("assoc-before.xml");
    let mut r = record(&[
        (W, &machine),
        (W, &widgets),
        (W, &rt),
        (W, &search),
        (W, &before),
    ]);
    let mut state = State::new(Mode::Installed, "0.1.0", Selection::default());
    state.tweaks = vec!["WPFTweaksTele".into(), "WPFTweaksWidget".into()];
    state.applied.tweak_level = Some(TweakLevel::Basico);
    for id in [RT, "rust-search", "argus"] {
        state.installed.insert(
            id.into(),
            Installed {
                source: SourceKind::Winrust,
                run: "r1".into(),
                preexisting: false,
            },
        );
    }
    state.winrust = [RT.to_owned(), "rust-search".to_owned()].into();
    state.owners = BTreeMap::from([
        ("ctrl-shift-esc".to_owned(), RT.to_owned()),
        ("win-e".to_owned(), "argus".to_owned()),
    ]);
    state.assoc = BTreeMap::from([(".pdf".to_owned(), "paperbat".to_owned())]);
    let done = [
        Recorded {
            from: W,
            entry: machine.clone(),
        },
        Recorded {
            from: W,
            entry: rt.clone(),
        },
        Recorded {
            from: W,
            entry: before.clone(),
        },
    ];
    assert!(!forget(&mut state, &mut r, &done));
    assert_eq!(state.tweaks, ["WPFTweaksWidget"]);
    assert_eq!(state.applied.tweak_level, None);
    assert_eq!(state.winrust, ["rust-search".to_owned()].into());
    assert!(!state.installed.contains_key(RT));
    assert!(state.installed.contains_key("argus"));
    assert_eq!(state.owners.len(), 1);
    assert!(state.assoc.is_empty());
    assert_eq!(r.entries(), [widgets.clone(), search.clone()]);
    let last = [Recorded {
        from: W,
        entry: search,
    }];
    assert!(forget(&mut state, &mut r, &last));
    assert_eq!(r.entries(), [widgets]);
    assert!(state.winrust.is_empty());
}

#[test]
fn only_successful_user_results_for_user_entries_in_the_record_count() {
    let user = tweaks("tweaks-user", &["WPFTweaksEndTaskOnTaskbar"], true);
    let machine = tweaks("tweaks", &["WPFTweaksTele"], true);
    let hkcu = reg(Hive::Hkcu, r"Software\rtaskmgr", RegType::Sz, None, RT);
    let r = record(&[(U, &user), (W, &machine), (U, &hkcu)]);
    let result = |from, entry: &UndoEntry, ok| UndoResult {
        entry: Recorded {
            from,
            entry: entry.clone(),
        },
        ok,
        tail: vec![],
    };
    let claims = [
        result(U, &user, true),
        result(U, &machine, true),
        result(W, &machine, true),
        result(U, &hkcu, false),
        result(U, &tweaks("tweaks-user", &["WPFTweaksOther"], true), true),
    ];
    assert_eq!(
        accepted(&r, &claims),
        [Recorded {
            from: U,
            entry: user
        }]
    );
    let bytes = serde_json::to_vec(&claims).expect("json");
    let back: Vec<UndoResult> = serde_json::from_slice(&bytes).expect("back");
    assert_eq!(back, claims);
}
