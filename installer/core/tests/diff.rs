use std::collections::BTreeSet;

use winosrust_core::catalog::{Action, Catalog, Hive, RegType};
use winosrust_core::diff::{Blocked, BlockedKind, Changes, Diff, OwnerChange, TweakChange, diff};
use winosrust_core::plan::{Process, StepAction};
use winosrust_core::rules::{Env, Resolution, Selection, TweakLevel, resolve};
use winosrust_core::run::{Event, Log, StepStatus};
use winosrust_core::state::{
    Installed, Mode, SourceKind, State, UndoEntry, UndoRecord, apply_event,
};

fn sel(ids: &[&str], answers: &[(&str, &str)]) -> Selection {
    Selection {
        picked: ids.iter().map(|id| id.to_string()).collect(),
        answers: answers
            .iter()
            .map(|(r, a)| (r.to_string(), a.to_string()))
            .collect(),
        ..Selection::default()
    }
}

fn event(step: &str, status: StepStatus, undo: Vec<UndoEntry>) -> Event {
    Event {
        t: 0,
        boot: "b1".into(),
        step: step.into(),
        status,
        code: None,
        ms: 0,
        tail: vec![],
        undo,
    }
}

fn applied_with(cat: &Catalog, s: &Selection, statuses: &[(&str, StepStatus)]) -> State {
    let Ok(Resolution::Plan(plan)) = resolve(cat, s, &Env::default()) else {
        panic!("no plan for {s:?}");
    };
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    let mut events = Vec::new();
    for step in &plan.steps {
        let status = statuses
            .iter()
            .find(|(id, _)| *id == step.id)
            .map_or(StepStatus::Ok, |(_, status)| *status);
        let undo = match step.id.as_str() {
            "tweaks" => vec![UndoEntry::Tweaks {
                run: "r1".into(),
                step: "tweaks".into(),
                ids: vec!["WPFTweaksTele".into()],
                winutil: "26.12.13".into(),
                undoable: true,
            }],
            "appx-remove" => vec![UndoEntry::Appx {
                run: "r1".into(),
                step: "appx-remove".into(),
                names: s.appx_remove.iter().cloned().collect(),
                undoable: false,
            }],
            _ => vec![],
        };
        events.push(event(&step.id, status, undo));
        let log = Log::from_events(&events);
        let last = events.last().expect("event");
        apply_event(
            &mut state,
            &mut record,
            cat,
            &plan,
            &log,
            step.process,
            "r1",
            last,
        )
        .expect("event");
    }
    state
}

fn applied(cat: &Catalog, s: &Selection) -> State {
    applied_with(cat, s, &[])
}

fn changes(cat: &Catalog, state: &State, s: &Selection) -> Changes {
    match diff(state, s, cat, &Env::default()) {
        Ok(Diff::Changes(c)) => *c,
        other => panic!("expected changes, got {other:?}"),
    }
}

fn step_ids(c: &Changes) -> Vec<&str> {
    c.plan.steps.iter().map(|s| s.id.as_str()).collect()
}

fn hkcu(name: &str) -> Action {
    Action::Registry {
        hive: Hive::Hkcu,
        key: r"Software\Classes\Folder".into(),
        name: name.into(),
        value_type: RegType::Dword,
        value: "1".into(),
        overwrite: vec![],
    }
}

fn own(key: &str, from: Option<&str>, to: Option<&str>) -> OwnerChange {
    OwnerChange {
        key: key.into(),
        from: from.map(Into::into),
        to: to.map(Into::into),
    }
}

fn installed(source: SourceKind) -> Installed {
    Installed {
        source,
        run: "r1".into(),
        preexisting: false,
    }
}

#[test]
fn the_same_selection_changes_nothing() {
    let cat = Catalog::embedded();
    let mut s = sel(
        &["argus", "rustyfiles", "kopuz", "paperbat", "starship"],
        &[],
    );
    s.tweak_level = Some(TweakLevel::Medio);
    s.drivers = vec!["11111111-1111-4111-8111-111111111111".into()];
    s.appx_remove = BTreeSet::from(["Microsoft.BingNews".to_string()]);
    let state = applied(&cat, &s);
    let c = changes(&cat, &state, &s);
    assert!(c.plan.steps.is_empty(), "{:?}", c.plan.steps);
    assert!(c.install.is_empty() && c.uninstall.is_empty() && c.blocked.is_empty());
    assert!(c.owners.is_empty() && c.assoc.is_empty() && c.tweaks.is_none());
    assert!(c.plan.manual.is_empty() && c.plan.warnings.is_empty());
}

#[test]
fn moving_the_explorer_releases_the_old_owner_and_claims_the_new_one() {
    let mut cat = Catalog::embedded();
    for (id, release, claim) in [("glint", true, false), ("rustyfiles", false, true)] {
        let app = cat.apps.iter_mut().find(|a| a.id == id).expect(id);
        if release {
            app.release = vec![hkcu("Release")];
        }
        if claim {
            app.claim = vec![hkcu("Claim")];
        }
    }
    let before = sel(&["glint", "rustyfiles"], &[("explorer", "glint")]);
    let after = sel(&["glint", "rustyfiles"], &[("explorer", "rustyfiles")]);
    let c = changes(&cat, &applied(&cat, &before), &after);
    assert_eq!(
        step_ids(&c),
        ["release:glint", "claim:rustyfiles", "assoc", "summary"]
    );
    assert_eq!(
        c.owners,
        vec![own("win-e", Some("glint"), Some("rustyfiles"))]
    );
    assert_eq!(
        c.assoc,
        vec![own("folders", Some("glint"), Some("rustyfiles"))]
    );
    assert!(c.install.is_empty() && c.uninstall.is_empty());
    let assoc = c
        .plan
        .steps
        .iter()
        .find(|s| s.id == "assoc")
        .expect("assoc");
    assert_eq!(assoc.deps, Vec::<String>::new());
    assert_eq!(
        c.plan.manual,
        [
            "Por ahora se cambian a mano en Configuración › Aplicaciones › Aplicaciones predeterminadas: carpetas → RustyFiles."
        ]
    );
}

#[test]
fn an_old_owner_without_release_actions_gets_a_note() {
    let cat = Catalog::embedded();
    let before = sel(&["glint", "rustyfiles"], &[("explorer", "glint")]);
    let after = sel(&["glint", "rustyfiles"], &[("explorer", "rustyfiles")]);
    let c = changes(&cat, &applied(&cat, &before), &after);
    assert_eq!(step_ids(&c), ["assoc", "summary"]);
    assert_eq!(
        c.plan.manual,
        [
            "Por ahora se cambian a mano en Configuración › Aplicaciones › Aplicaciones predeterminadas: carpetas → RustyFiles.",
            "Desactiva el atajo Win+E en Glint: ahora lo usa RustyFiles.",
        ]
    );
}

#[test]
fn new_apps_install_and_unpicked_clean_ones_uninstall() {
    let cat = Catalog::embedded();
    let before = sel(&["glint", "argus", "kopuz", "paperbat"], &[]);
    let mut state = applied_with(&cat, &before, &[("install:argus", StepStatus::AlreadyDone)]);
    state.appx_removed = BTreeSet::from(["Microsoft.BingNews".to_string()]);
    let after = sel(&["rustyfiles"], &[]);
    let c = changes(&cat, &state, &after);
    assert_eq!(c.install, vec!["rustyfiles".to_string()]);
    assert_eq!(c.uninstall, vec!["glint".to_string(), "kopuz".to_string()]);
    assert_eq!(
        c.blocked,
        vec![
            Blocked {
                kind: BlockedKind::App,
                id: "argus".into(),
                text:
                    "Ya la tenías antes de WinOSRust; desinstálala desde Configuración si quieres."
                        .into(),
            },
            Blocked {
                kind: BlockedKind::App,
                id: "paperbat".into(),
                text: "Instalada: quítala desde Configuración.".into(),
            },
            Blocked {
                kind: BlockedKind::Appx,
                id: "Microsoft.BingNews".into(),
                text: "Reinstálala desde la Microsoft Store.".into(),
            },
        ]
    );
    let ids = step_ids(&c);
    for id in [
        "uninstall:glint",
        "uninstall:kopuz",
        "install:rustyfiles",
        "assoc",
        "summary",
    ] {
        assert!(ids.contains(&id), "{id}: {ids:?}");
    }
    assert!(!ids.iter().any(|id| id.starts_with("release")), "{ids:?}");
    assert!(!ids.contains(&"uninstall:argus"), "{ids:?}");
    assert!(!ids.contains(&"install:git"), "{ids:?}");
    let uninstall = |id: &str| c.plan.steps.iter().find(|s| s.id == id).expect(id);
    assert_eq!(uninstall("uninstall:kopuz").process, Process::User);
    assert_eq!(uninstall("uninstall:glint").process, Process::Worker);
    assert_eq!(
        uninstall("uninstall:glint").action,
        StepAction::Uninstall("glint".into())
    );
    assert!(
        c.owners
            .contains(&own("win-e", Some("glint"), Some("rustyfiles")))
    );
    assert!(
        c.owners
            .contains(&own("ctrl-shift-esc", Some("argus"), None))
    );
    assert!(c.assoc.contains(&own(".pdf", Some("paperbat"), None)));
    let warned: BTreeSet<&str> = c
        .plan
        .warnings
        .iter()
        .flat_map(|w| w.items.iter().map(String::as_str))
        .collect();
    assert!(warned.iter().all(|id| *id == "rustyfiles"), "{warned:?}");
}

#[test]
fn tweak_levels_record_the_change_and_only_apply_upwards() {
    let cat = Catalog::embedded();
    let mut medio = sel(&[], &[]);
    medio.tweak_level = Some(TweakLevel::Medio);
    let mut basico = medio.clone();
    basico.tweak_level = Some(TweakLevel::Basico);
    let down = changes(&cat, &applied(&cat, &medio), &basico);
    assert_eq!(
        down.tweaks,
        Some(TweakChange {
            from: Some(TweakLevel::Medio),
            to: Some(TweakLevel::Basico),
        })
    );
    assert_eq!(step_ids(&down), ["summary"]);
    let up = changes(&cat, &applied(&cat, &basico), &medio);
    assert_eq!(
        step_ids(&up),
        ["restore", "tweaks", "tweaks-user", "summary"]
    );
    assert_eq!(
        up.plan.steps[1].action,
        StepAction::Tweaks(TweakLevel::Medio)
    );
}

#[test]
fn a_partial_tweaks_step_is_offered_again() {
    let cat = Catalog::embedded();
    let mut medio = sel(&[], &[]);
    medio.tweak_level = Some(TweakLevel::Medio);
    let state = applied_with(&cat, &medio, &[("tweaks", StepStatus::Failed)]);
    assert!(!state.tweaks.is_empty());
    let again = changes(&cat, &state, &medio);
    assert_eq!(
        again.tweaks,
        Some(TweakChange {
            from: None,
            to: Some(TweakLevel::Medio),
        })
    );
    assert_eq!(
        step_ids(&again),
        ["restore", "tweaks", "tweaks-user", "summary"]
    );
}

#[test]
fn a_failed_user_tweaks_pass_is_offered_again() {
    let cat = Catalog::embedded();
    let mut medio = sel(&[], &[]);
    medio.tweak_level = Some(TweakLevel::Medio);
    let state = applied_with(&cat, &medio, &[("tweaks-user", StepStatus::Failed)]);
    assert_eq!(state.applied.tweak_level, None);
    let again = changes(&cat, &state, &medio);
    assert_eq!(
        step_ids(&again),
        ["restore", "tweaks", "tweaks-user", "summary"]
    );
}

#[test]
fn an_owner_change_alone_still_ends_with_a_summary() {
    let cat = Catalog::embedded();
    let before = sel(&["argus", "hypertask"], &[("task-manager", "argus")]);
    let after = sel(&["argus", "hypertask"], &[("task-manager", "hypertask")]);
    let c = changes(&cat, &applied(&cat, &before), &after);
    assert_eq!(step_ids(&c), ["summary"]);
    assert_eq!(
        c.owners,
        vec![own("ctrl-shift-esc", Some("argus"), Some("hypertask"))]
    );
    assert_eq!(
        c.plan.manual,
        vec!["Desactiva el atajo Ctrl+Mayús+Esc en Argus: ahora lo usa HyperTask.".to_string()]
    );
}

#[test]
fn a_dropped_association_ends_with_a_summary_that_forgets_it() {
    let cat = Catalog::embedded();
    let mut state = applied(&cat, &sel(&["paperbat"], &[]));
    let c = changes(&cat, &state, &sel(&[], &[]));
    assert_eq!(c.assoc, vec![own(".pdf", Some("paperbat"), None)]);
    assert_eq!(step_ids(&c), ["summary"]);
    let mut record = UndoRecord::new();
    let summary = event("summary", StepStatus::Ok, vec![]);
    apply_event(
        &mut state,
        &mut record,
        &cat,
        &c.plan,
        &Log::default(),
        Process::User,
        "r2",
        &summary,
    )
    .expect("summary");
    assert!(state.assoc.is_empty(), "{:?}", state.assoc);
}

#[test]
fn ids_gone_from_the_catalogue_or_with_another_source_are_blocked() {
    let cat = Catalog::embedded();
    let mut state = applied(&cat, &sel(&["argus"], &[]));
    state
        .installed
        .insert("gone-from-catalog".into(), installed(SourceKind::Winget));
    state
        .installed
        .insert("rustyfiles".into(), installed(SourceKind::Scoop));
    let c = changes(&cat, &state, &sel(&["argus"], &[]));
    assert!(c.uninstall.is_empty(), "{:?}", c.uninstall);
    let blocked: Vec<&str> = c.blocked.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(blocked, ["gone-from-catalog", "rustyfiles"]);
    assert!(c.plan.steps.iter().all(|s| !s.id.starts_with("uninstall")));
}

#[test]
fn the_uninstall_process_follows_the_recorded_source() {
    let cat = Catalog::embedded();
    let mut state = applied(&cat, &sel(&[], &[]));
    state
        .installed
        .insert("kopuz".into(), installed(SourceKind::Scoop));
    let c = changes(&cat, &state, &sel(&[], &[]));
    let step = c
        .plan
        .steps
        .iter()
        .find(|s| s.id == "uninstall:kopuz")
        .expect("step");
    assert_eq!(step.process, Process::User);
}

#[test]
fn a_new_app_triggers_the_post_of_one_already_there() {
    let cat = Catalog::embedded();
    let before = sel(&["frame-rust", "topbar"], &[]);
    let after = sel(&["frame-rust", "topbar", "rust-explorer"], &[]);
    let c = changes(&cat, &applied(&cat, &before), &after);
    let ids = step_ids(&c);
    assert!(ids.contains(&"winrust:rust-explorer"), "{ids:?}");
    assert!(ids.contains(&"post:frame-rust"), "{ids:?}");
    let post = c
        .plan
        .steps
        .iter()
        .find(|s| s.id == "post:frame-rust")
        .expect("post");
    assert_eq!(post.deps, vec!["winrust:rust-explorer".to_string()]);
    assert!(
        c.plan
            .manual
            .iter()
            .any(|m| m.starts_with("frame-rust con WinRust")),
        "{:?}",
        c.plan.manual
    );
}

#[test]
fn a_machine_wide_post_is_triggered_too() {
    let mut cat = Catalog::embedded();
    let frame = cat
        .apps
        .iter_mut()
        .find(|a| a.id == "frame-rust")
        .expect("frame-rust");
    for action in frame.post_when.iter_mut().flat_map(|w| &mut w.actions) {
        if let Action::Registry { hive, .. } = action {
            *hive = Hive::Hklm;
        }
    }
    let before = sel(&["frame-rust", "topbar"], &[]);
    let after = sel(&["frame-rust", "topbar", "rust-explorer"], &[]);
    let c = changes(&cat, &applied(&cat, &before), &after);
    let ids = step_ids(&c);
    assert!(ids.contains(&"post-hklm:frame-rust"), "{ids:?}");
}

#[test]
fn a_failed_drivers_step_is_offered_again() {
    let cat = Catalog::embedded();
    let mut s = sel(&[], &[]);
    s.drivers = vec!["11111111-1111-4111-8111-111111111111".into()];
    let state = applied_with(&cat, &s, &[("drivers", StepStatus::Failed)]);
    let c = changes(&cat, &state, &s);
    assert_eq!(step_ids(&c), ["restore", "drivers", "summary"]);
}

#[test]
fn only_new_drivers_are_installed() {
    let cat = Catalog::embedded();
    let mut before = sel(&[], &[]);
    before.drivers = vec!["11111111-1111-4111-8111-111111111111".into()];
    let state = applied(&cat, &before);
    assert!(changes(&cat, &state, &before).plan.steps.is_empty());
    let mut after = before.clone();
    after
        .drivers
        .push("22222222-2222-4222-8222-222222222222".into());
    let c = changes(&cat, &state, &after);
    assert_eq!(step_ids(&c), ["restore", "drivers", "summary"]);
    assert_eq!(
        c.plan.steps[1].action,
        StepAction::Drivers(vec!["22222222-2222-4222-8222-222222222222".into()])
    );
}

#[test]
fn only_package_manager_apps_are_ever_uninstalled() {
    let cat = Catalog::embedded();
    let env = Env::default();
    let mut checked = 0;
    for app in &cat.apps {
        let s = sel(&[&app.id], &[]);
        if !matches!(resolve(&cat, &s, &env), Ok(Resolution::Plan(_))) {
            continue;
        }
        let state = applied(&cat, &s);
        let c = changes(&cat, &state, &sel(&[], &[]));
        for step in c
            .plan
            .steps
            .iter()
            .filter(|s| s.id.starts_with("uninstall:"))
        {
            let id = step.item().expect("item");
            assert!(state.installed[id].source.uninstallable(), "{id}");
            assert!(c.uninstall.iter().any(|u| u == id), "{id}");
        }
        for (id, entry) in state
            .installed
            .iter()
            .filter(|(id, _)| !c.plan.items.contains(id))
        {
            assert_eq!(
                c.uninstall.contains(id),
                entry.source.uninstallable(),
                "{id}"
            );
        }
        checked += 1;
    }
    assert!(checked > 60, "{checked}");
}

#[test]
fn only_new_appx_names_are_removed() {
    let cat = Catalog::embedded();
    let mut before = sel(&[], &[]);
    before.appx_remove = BTreeSet::from(["Microsoft.BingNews".to_string()]);
    let mut after = before.clone();
    after.appx_remove.insert("Clipchamp.Clipchamp".to_string());
    let c = changes(&cat, &applied(&cat, &before), &after);
    assert_eq!(step_ids(&c), ["restore", "appx-remove", "summary"]);
    assert_eq!(
        c.plan.steps[1].action,
        StepAction::AppxRemove(vec!["Clipchamp.Clipchamp".to_string()])
    );
}

#[test]
fn questions_and_errors_pass_through() {
    let cat = Catalog::embedded();
    let state = applied(&cat, &sel(&[], &[]));
    let env = Env::default();
    assert!(matches!(
        diff(&state, &sel(&["glint", "rustyfiles"], &[]), &cat, &env),
        Ok(Diff::Questions(_))
    ));
    assert!(diff(&state, &sel(&["starship", "oh-my-posh"], &[]), &cat, &env).is_err());
}
