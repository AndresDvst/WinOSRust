use std::collections::BTreeSet;

use winosrust_core::catalog::{Action, Catalog, Hive, RegType};
use winosrust_core::diff::{Blocked, BlockedKind, Changes, Diff, OwnerChange, TweakChange, diff};
use winosrust_core::plan::{Process, StepAction};
use winosrust_core::rules::{Env, Resolution, Selection, TweakLevel, resolve};
use winosrust_core::run::{Event, StepStatus};
use winosrust_core::state::{Mode, State, UndoRecord, apply_event};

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

fn applied(cat: &Catalog, s: &Selection) -> State {
    let Ok(Resolution::Plan(plan)) = resolve(cat, s, &Env::default()) else {
        panic!("no plan for {s:?}");
    };
    let mut state = State::new(Mode::Installed, "0.1.0", s.clone());
    let mut record = UndoRecord::new();
    for step in &plan.steps {
        let event = Event {
            t: 0,
            boot: "b1".into(),
            step: step.id.clone(),
            status: StepStatus::Ok,
            code: None,
            ms: 0,
            tail: vec![],
            undo: vec![],
        };
        apply_event(&mut state, &mut record, cat, &plan, "r1", &event).expect("event");
    }
    state.appx_removed = s.appx_remove.clone();
    state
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
    }
}

fn own(key: &str, from: Option<&str>, to: Option<&str>) -> OwnerChange {
    OwnerChange {
        key: key.into(),
        from: from.map(Into::into),
        to: to.map(Into::into),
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
    assert!(c.plan.manual.is_empty(), "{:?}", c.plan.manual);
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
        vec!["Desactiva el atajo Win+E en Glint: ahora lo usa RustyFiles.".to_string()]
    );
}

#[test]
fn new_apps_install_and_unpicked_clean_ones_uninstall() {
    let cat = Catalog::embedded();
    let before = sel(&["glint", "argus", "kopuz", "paperbat"], &[]);
    let mut state = applied(&cat, &before);
    state.appx_removed = BTreeSet::from(["Microsoft.BingNews".to_string()]);
    let after = sel(&["rustyfiles"], &[]);
    let c = changes(&cat, &state, &after);
    assert_eq!(c.install, vec!["rustyfiles".to_string()]);
    assert_eq!(
        c.uninstall,
        vec![
            "argus".to_string(),
            "glint".to_string(),
            "kopuz".to_string()
        ]
    );
    assert_eq!(
        c.blocked,
        vec![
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
        "uninstall:argus",
        "uninstall:glint",
        "uninstall:kopuz",
        "install:rustyfiles",
        "assoc",
        "summary",
    ] {
        assert!(ids.contains(&id), "{id}: {ids:?}");
    }
    assert!(!ids.iter().any(|id| id.starts_with("release")), "{ids:?}");
    assert!(!ids.contains(&"install:git"), "{ids:?}");
    let uninstall = |id: &str| c.plan.steps.iter().find(|s| s.id == id).expect(id);
    assert_eq!(uninstall("uninstall:kopuz").process, Process::User);
    assert_eq!(uninstall("uninstall:argus").process, Process::Worker);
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
            apply: vec![],
            undo: vec![],
        })
    );
    assert!(down.plan.steps.is_empty(), "{:?}", down.plan.steps);
    let up = changes(&cat, &applied(&cat, &basico), &medio);
    assert_eq!(step_ids(&up), ["restore", "tweaks", "summary"]);
    assert_eq!(
        up.plan.steps[1].action,
        StepAction::Tweaks(TweakLevel::Medio)
    );
}

#[test]
fn only_new_appx_names_are_removed() {
    let cat = Catalog::embedded();
    let mut before = sel(&[], &[]);
    before.appx_remove = BTreeSet::from(["Microsoft.BingNews".to_string()]);
    let mut after = before.clone();
    after.appx_remove.insert("Microsoft.ZuneMusic".to_string());
    let c = changes(&cat, &applied(&cat, &before), &after);
    assert_eq!(step_ids(&c), ["restore", "appx-remove", "summary"]);
    assert_eq!(
        c.plan.steps[1].action,
        StepAction::AppxRemove(vec!["Microsoft.ZuneMusic".to_string()])
    );
}

#[test]
fn questions_and_errors_pass_through() {
    let cat = Catalog::embedded();
    let state = applied(&cat, &sel(&[], &[]));
    assert!(matches!(
        diff(
            &state,
            &sel(&["glint", "rustyfiles"], &[]),
            &cat,
            &Env::default()
        ),
        Ok(Diff::Questions(_))
    ));
    assert!(
        diff(
            &state,
            &sel(&["starship", "oh-my-posh"], &[]),
            &cat,
            &Env::default()
        )
        .is_err()
    );
}
