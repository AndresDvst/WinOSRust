use std::collections::BTreeMap;

use winosrust_core::catalog::{Hive, RegType, WinrustComponent};
use winosrust_core::plan::Process;
use winosrust_core::rules::{Selection, TweakLevel};
use winosrust_core::state::{Installed, Mode, Recorded, SourceKind, State, UndoEntry, UndoRecord};
use winosrust_core::undo::{FOREIGN, UndoResult, accepted, forget, undo_plan, why};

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
        sha256: None,
        written: Some(SHA.into()),
        owner: owner.into(),
        target: None,
    }
}

const SHA: &str = "4f2a1c0b9d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d4e3f2a";

fn saved(path: &str, owner: &str) -> UndoEntry {
    UndoEntry::File {
        run: "r1".into(),
        step: format!("post:{owner}"),
        path: path.into(),
        before: Some(format!(r"backups\{SHA}.bak")),
        sha256: Some(SHA.into()),
        written: Some(SHA.into()),
        owner: owner.into(),
        target: None,
    }
}

fn app(id: &str, paths: &[&str], product: Option<&str>) -> UndoEntry {
    UndoEntry::App {
        run: "r1".into(),
        step: format!("install:{id}"),
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        product: product.map(str::to_owned),
        sha256: None,
    }
}

fn scoop(id: &str, name: &str) -> UndoEntry {
    UndoEntry::Scoop {
        run: "r1".into(),
        step: format!("install:{id}"),
        app: name.into(),
    }
}

fn uninstall(id: &str, command: &str) -> UndoEntry {
    UndoEntry::Uninstall {
        run: "r1".into(),
        step: format!("install:{id}"),
        key: format!("{id}_is1"),
        command: command.into(),
        quiet: true,
    }
}

const ME: &str = "S-1-5-21-1000";
const OTHER: &str = "S-1-5-21-2000";

fn of(recorded: &[Recorded]) -> Vec<UndoEntry> {
    recorded.iter().map(|r| r.entry.clone()).collect()
}

fn signed(entries: &[(Process, &UndoEntry)], sid: &str) -> UndoRecord {
    let mut record = UndoRecord::new();
    for (from, entry) in entries {
        record.push(*from, (*entry).clone());
    }
    record.sign(0, sid);
    record
}

fn done(from: Process, sid: Option<&str>, entry: &UndoEntry) -> Recorded {
    Recorded {
        from,
        sid: sid.map(str::to_owned),
        entry: entry.clone(),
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
    signed(entries, ME)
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
    let plan = undo_plan(&r, Some(ME));
    assert_eq!(
        of(&plan.worker),
        [before.clone(), hklm.clone(), rt.clone(), machine.clone()]
    );
    assert_eq!(of(&plan.user), [own.clone(), hkcu.clone(), user.clone()]);
    assert!(plan.user.iter().all(|r| r.sid.as_deref() == Some(ME)));
    assert!(plan.worker.iter().all(|r| r.sid.is_none()));
    assert_eq!(plan.steps, [before, own, hkcu, hklm, rt, user, machine]);
    assert_eq!(
        plan.cannot,
        [(gone.clone(), why(&gone)), (widgets.clone(), why(&widgets))]
    );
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
        (W, scoop("ouch", "ouch")),
        (U, scoop("ouch", "ouch & calc")),
        (W, uninstall("rustyrar", r#""C:\Users\a\uninst.exe" /S"#)),
        (U, uninstall("rustyrar", "")),
        (U, uninstall("rustyrar", &"x".repeat(2000))),
        (
            U,
            app("argus", &[r"C:\Program Files\WinOSRust\apps\argus"], None),
        ),
        (W, app("argus", &[], None)),
        (W, app("argus", &[], Some("not-a-guid"))),
        (W, app("argus", &["relative\\path"], None)),
        (U, {
            let mut f = saved(r"%APPDATA%\WinRust\shortcuts.txt", RT);
            if let UndoEntry::File { sha256, .. } = &mut f {
                *sha256 = None;
            }
            f
        }),
        (U, {
            let mut f = saved(r"%APPDATA%\WinRust\shortcuts.txt", RT);
            if let UndoEntry::File { written, .. } = &mut f {
                *written = Some("not-a-hash".into());
            }
            f
        }),
        (W, {
            let mut a = app("argus", &[r"C:\Windows\Fonts\a.ttf"], None);
            if let UndoEntry::App { sha256, .. } = &mut a {
                *sha256 = Some("ABC".into());
            }
            a
        }),
        (U, {
            let mut f = saved(r"%APPDATA%\WinRust\shortcuts.txt", RT);
            if let UndoEntry::File { before, .. } = &mut f {
                *before = Some(r"..\..\evil.bak".into());
            }
            f
        }),
    ];
    let mut entries: Vec<(Process, &UndoEntry)> = bad.iter().map(|(p, e)| (*p, e)).collect();
    let rt = piece(WinrustComponent::RtaskmgrWin32);
    entries.insert(0, (W, &rt));
    let plan = undo_plan(&record(&entries), Some(ME));
    assert_eq!(of(&plan.worker), [rt]);
    assert!(plan.user.is_empty(), "{:?}", plan.user);
    assert_eq!(plan.invalid.len(), bad.len(), "{:?}", plan.invalid);
    assert!(plan.cannot.is_empty());
}

#[test]
fn user_entries_of_another_account_or_without_one_are_never_replayed() {
    let forged = file(
        r"%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\x.lnk",
        RT,
    );
    let theirs = reg(Hive::Hkcu, r"Software\rtaskmgr", RegType::Sz, None, RT);
    let old = tweaks("tweaks-user", &["WPFTweaksEndTaskOnTaskbar"], true);
    let ours = saved(r"%APPDATA%\WinRust\shortcuts.txt", RT);
    let rt = piece(WinrustComponent::RtaskmgrWin32);
    let mut r = signed(&[(W, &rt), (U, &forged), (U, &theirs)], OTHER);
    r.push(U, old.clone());
    let start = r.recorded().len();
    r.push(U, ours.clone());
    r.sign(start, ME);
    let plan = undo_plan(&r, Some(ME));
    assert_eq!(of(&plan.user), std::slice::from_ref(&ours));
    assert_eq!(of(&plan.worker), std::slice::from_ref(&rt));
    assert_eq!(
        plan.cannot,
        [
            (old.clone(), FOREIGN),
            (theirs.clone(), FOREIGN),
            (forged.clone(), FOREIGN)
        ]
    );
    assert!(FOREIGN.contains("hecho por otra cuenta"));
    assert!(!plan.steps.contains(&forged));
    let nobody = undo_plan(&r, None);
    assert!(nobody.user.is_empty());
    assert_eq!(nobody.cannot.len(), 4);
}

#[test]
fn signing_only_touches_new_user_entries() {
    let old = tweaks("tweaks-user", &["WPFTweaksEndTaskOnTaskbar"], true);
    let machine = tweaks("tweaks", &["WPFTweaksTele"], true);
    let new = reg(Hive::Hkcu, r"Software\rtaskmgr", RegType::Sz, None, RT);
    let mut r = UndoRecord::new();
    r.push(U, old.clone());
    let start = r.recorded().len();
    r.push(W, machine.clone());
    r.push(U, new.clone());
    r.sign(start, ME);
    r.sign(start, OTHER);
    assert_eq!(
        r.recorded(),
        [
            done(U, None, &old),
            done(W, None, &machine),
            done(U, Some(ME), &new)
        ]
    );
    let back = UndoRecord::from_bytes(&r.to_bytes().expect("bytes")).expect("parse");
    assert_eq!(back.recorded(), r.recorded());
}

#[test]
fn apps_and_their_settings_are_undone_on_the_right_side() {
    let font = r"C:\Windows\Fonts\JetBrainsMono.ttf";
    let portable = app(
        "argus",
        &[r"C:\Program Files\WinOSRust\apps\argus", font],
        None,
    );
    let msi = app("glint", &[], Some("{12345678-ABCD-1234-ABCD-1234567890AB}"));
    let fonts = reg(
        Hive::Hklm,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts",
        RegType::Sz,
        None,
        "argus",
    );
    let setting = saved(r"%APPDATA%\argus\config.toml", "argus");
    let other = saved(r"%APPDATA%\winget-app\config.toml", "winget-app");
    let bucket = scoop("ouch", "ouch");
    let user_app = uninstall(
        "rustyrar",
        r#""C:\Users\a\AppData\Local\rustyrar\uninst.exe" /S"#,
    );
    let r = record(&[
        (W, &portable),
        (W, &msi),
        (W, &fonts),
        (U, &setting),
        (U, &other),
        (U, &bucket),
        (U, &user_app),
    ]);
    let plan = undo_plan(&r, Some(ME));
    assert_eq!(
        of(&plan.worker),
        [fonts.clone(), msi.clone(), portable.clone()]
    );
    assert_eq!(
        of(&plan.user),
        [user_app.clone(), bucket.clone(), setting.clone()]
    );
    assert!(
        plan.cannot.is_empty() && plan.invalid.is_empty(),
        "{plan:?}"
    );
    assert!(!plan.steps.contains(&other));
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
    let reverted = [
        done(W, None, &machine),
        done(W, None, &rt),
        done(W, None, &before),
    ];
    assert!(!forget(&mut state, &mut r, &reverted, Some(ME)));
    assert_eq!(state.tweaks, ["WPFTweaksWidget"]);
    assert_eq!(state.applied.tweak_level, None);
    assert_eq!(state.winrust, ["rust-search".to_owned()].into());
    assert!(!state.installed.contains_key(RT));
    assert!(state.installed.contains_key("argus"));
    assert_eq!(state.owners.len(), 1);
    assert!(state.assoc.is_empty());
    assert_eq!(r.entries(), [widgets.clone(), search.clone()]);
    let last = [done(W, None, &search)];
    assert!(forget(&mut state, &mut r, &last, Some(ME)));
    assert_eq!(r.entries(), [widgets]);
    assert!(state.winrust.is_empty());
}

#[test]
fn another_accounts_entries_keep_the_record_and_removed_apps_leave_the_state() {
    let portable = app("argus", &[r"C:\Program Files\WinOSRust\apps\argus"], None);
    let bucket = scoop("ouch", "ouch");
    let theirs = reg(Hive::Hkcu, r"Software\rtaskmgr", RegType::Sz, None, RT);
    let rt = piece(WinrustComponent::RtaskmgrWin32);
    let mut r = signed(&[(W, &rt), (U, &theirs)], OTHER);
    let start = r.recorded().len();
    r.push(W, portable.clone());
    r.push(U, bucket.clone());
    r.sign(start, ME);
    let mut state = State::new(Mode::Installed, "0.1.0", Selection::default());
    for id in ["argus", "ouch", "glint"] {
        state.installed.insert(
            id.into(),
            Installed {
                source: SourceKind::Github,
                run: "r1".into(),
                preexisting: false,
            },
        );
    }
    let reverted = [
        done(W, None, &rt),
        done(W, None, &portable),
        done(U, Some(ME), &bucket),
    ];
    assert!(!forget(&mut state, &mut r, &reverted, Some(ME)));
    assert_eq!(r.entries(), std::slice::from_ref(&theirs));
    assert_eq!(of(r.undone()), [rt]);
    assert_eq!(undo_plan(&r, Some(OTHER)).user.len(), 1);
    assert_eq!(state.installed.keys().collect::<Vec<_>>(), ["glint"]);
}

#[test]
fn only_successful_user_results_for_user_entries_in_the_record_count() {
    let user = tweaks("tweaks-user", &["WPFTweaksEndTaskOnTaskbar"], true);
    let machine = tweaks("tweaks", &["WPFTweaksTele"], true);
    let hkcu = reg(Hive::Hkcu, r"Software\rtaskmgr", RegType::Sz, None, RT);
    let theirs = reg(Hive::Hkcu, r"Software\other", RegType::Sz, None, RT);
    let mut r = record(&[(U, &user), (W, &machine), (U, &hkcu)]);
    let start = r.recorded().len();
    r.push(U, theirs.clone());
    r.sign(start, OTHER);
    let result = |from, sid: Option<&str>, entry: &UndoEntry, ok| UndoResult {
        entry: done(from, sid, entry),
        ok,
        tail: vec![],
    };
    let claims = [
        result(U, Some(ME), &user, true),
        result(U, Some(ME), &machine, true),
        result(W, None, &machine, true),
        result(U, Some(ME), &hkcu, false),
        result(
            U,
            Some(ME),
            &tweaks("tweaks-user", &["WPFTweaksOther"], true),
            true,
        ),
        result(U, Some(OTHER), &theirs, true),
        result(U, Some(ME), &theirs, true),
    ];
    assert_eq!(accepted(&r, &claims, Some(ME)), [done(U, Some(ME), &user)]);
    assert!(accepted(&r, &claims, None).is_empty());
    let bytes = serde_json::to_vec(&claims).expect("json");
    let back: Vec<UndoResult> = serde_json::from_slice(&bytes).expect("back");
    assert_eq!(back, claims);
}

#[test]
fn a_piece_that_was_undone_stays_while_one_of_its_settings_failed() {
    let rt = piece(WinrustComponent::RtaskmgrWin32);
    let setting = file(r"%APPDATA%\WinRust\shortcuts.txt", RT);
    let mut r = signed(&[(W, &rt), (U, &setting)], ME);
    let mut state = State::new(Mode::Installed, "0.1.0", Selection::default());
    state.winrust = [RT.to_owned()].into();
    assert!(!forget(&mut state, &mut r, &[done(W, None, &rt)], Some(ME)));
    assert_eq!(r.entries(), std::slice::from_ref(&setting));
    let plan = undo_plan(&r, Some(ME));
    assert_eq!(of(&plan.user), std::slice::from_ref(&setting));
    assert!(plan.worker.is_empty(), "{:?}", plan.worker);
    assert!(!forget(&mut state, &mut r, &[], Some(ME)));
    assert_eq!(
        of(&undo_plan(&r, Some(ME)).user),
        std::slice::from_ref(&setting)
    );
    assert!(forget(
        &mut state,
        &mut r,
        &[done(U, Some(ME), &setting)],
        Some(ME)
    ));
    assert!(r.entries().is_empty());
    assert!(r.undone().is_empty());
    assert!(state.winrust.is_empty());
}

#[test]
fn the_same_change_is_kept_once_per_account() {
    let setting = file(r"%APPDATA%\WinRust\shortcuts.txt", RT);
    let machine = tweaks("tweaks", &["WPFTweaksTele"], true);
    let mut r = UndoRecord::new();
    for sid in [ME, ME, OTHER] {
        let start = r.recorded().len();
        r.push(W, machine.clone());
        r.push(U, setting.clone());
        r.push(U, setting.clone());
        r.sign(start, sid);
    }
    assert_eq!(
        r.recorded(),
        [
            done(W, None, &machine),
            done(U, Some(ME), &setting),
            done(U, Some(OTHER), &setting),
        ]
    );
}
