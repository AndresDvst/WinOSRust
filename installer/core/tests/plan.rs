use std::collections::{BTreeMap, BTreeSet};

use winosrust_core::catalog::{Action, Catalog, Flag, Hardware, Hive, RegType};
use winosrust_core::plan::{Plan, Process, Step, StepAction, Warning};
use winosrust_core::rules::{
    Env, Resolution, RuleError, Selection, TweakLevel, availability, resolve,
};

fn sel(ids: &[&str]) -> Selection {
    Selection {
        picked: ids.iter().map(|id| id.to_string()).collect(),
        ..Selection::default()
    }
}

fn plan(cat: &Catalog, sel: &Selection) -> Plan {
    let env = Env {
        vendors: BTreeSet::from([Hardware::Nvidia, Hardware::Amd, Hardware::Intel]),
        ..Env::default()
    };
    match resolve(cat, sel, &env) {
        Ok(Resolution::Plan(plan)) => plan,
        other => panic!("expected a plan, got {other:?}"),
    }
}

fn step<'p>(plan: &'p Plan, id: &str) -> &'p Step {
    plan.steps
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no step {id} in {:?}", plan.steps))
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn phases_follow_the_plan() {
    let cat = Catalog::embedded();
    let mut s = sel(&[
        "intel-dsa",
        "argus",
        "kopuz",
        "norbanner",
        "rust-search",
        "starship",
    ]);
    s.tweak_level = Some(TweakLevel::Medio);
    s.appx_remove = BTreeSet::from(["Microsoft.BingNews".to_string()]);
    s.drivers = strings(&["11111111-1111-4111-8111-111111111111"]);
    let p = plan(&cat, &s);
    let install = &p.steps[0];
    assert_eq!(install.id, "self-install");
    assert_eq!((install.phase, install.process), (1, Process::Worker));
    assert_eq!(install.action, StepAction::SelfInstall);
    assert!(install.deps.is_empty());
    let restore = step(&p, "restore");
    assert_eq!((restore.phase, restore.process), (1, Process::Worker));
    assert_eq!(restore.action, StepAction::RestorePoint);
    for (id, phase) in [
        ("tweaks", 2),
        ("tweaks-user", 2),
        ("appx-remove", 2),
        ("drivers", 3),
        ("install:intel-dsa", 4),
        ("install:git", 5),
        ("install:cascadia-mono-nf", 5),
        ("scoop", 5),
        ("install:argus", 6),
        ("install:kopuz", 6),
        ("install:starship", 6),
        ("install:norbanner", 7),
        ("winrust:rust-search", 7),
        ("summary", 9),
    ] {
        assert_eq!(step(&p, id).phase, phase, "{id}");
    }
    for id in ["tweaks", "appx-remove", "drivers"] {
        assert_eq!(step(&p, id).deps, strings(&["restore"]), "{id}");
    }
    assert_eq!(step(&p, "tweaks-user").deps, strings(&["tweaks"]));
    assert_eq!(
        step(&p, "tweaks").action,
        StepAction::Tweaks(TweakLevel::Medio)
    );
    assert_eq!(step(&p, "tweaks").process, Process::Worker);
    assert_eq!(
        step(&p, "tweaks-user").action,
        StepAction::TweaksUser(TweakLevel::Medio)
    );
    assert_eq!(step(&p, "tweaks-user").process, Process::User);
    assert_eq!(
        step(&p, "appx-remove").action,
        StepAction::AppxRemove(strings(&["Microsoft.BingNews"]))
    );
    assert_eq!(
        step(&p, "drivers").action,
        StepAction::Drivers(strings(&["11111111-1111-4111-8111-111111111111"]))
    );
    assert_eq!(step(&p, "scoop").process, Process::User);
    assert_eq!(step(&p, "scoop").deps, strings(&["install:git"]));
    assert_eq!(step(&p, "install:kopuz").process, Process::User);
    assert_eq!(step(&p, "install:kopuz").deps, strings(&["scoop"]));
    assert_eq!(step(&p, "install:argus").process, Process::Worker);
    assert_eq!(
        step(&p, "install:starship").deps,
        strings(&["install:cascadia-mono-nf"])
    );
    assert_eq!(step(&p, "summary").process, Process::User);
    let phases: Vec<u8> = p.steps.iter().map(|s| s.phase).collect();
    let mut sorted = phases.clone();
    sorted.sort();
    assert_eq!(phases, sorted);
}

#[test]
fn optional_steps_are_left_out_when_not_chosen() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["windows-terminal", "smooth", "smooth-search"]));
    let ids: Vec<&str> = p.steps.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "self-install",
            "restore",
            "install:git",
            "install:smooth",
            "summary"
        ]
    );
}

#[test]
fn winrust_pieces_depend_on_what_they_require() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["winrust", "rust-explorer"]));
    assert_eq!(
        step(&p, "winrust:rust-explorer").deps,
        strings(&["winrust:topbar"])
    );
    assert_eq!(step(&p, "winrust:topbar").phase, 7);
}

#[test]
fn frame_rust_with_rust_explorer_gets_native_desktop_mode() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["topbar", "rust-explorer", "frame-rust"]));
    let post = step(&p, "post:frame-rust");
    assert_eq!(post.phase, 8);
    assert_eq!(post.process, Process::User);
    assert_eq!(
        post.deps,
        strings(&["install:frame-rust", "winrust:rust-explorer"])
    );
    assert_eq!(
        post.action,
        StepAction::Config {
            item: "frame-rust".into(),
            actions: vec![Action::Registry {
                hive: Hive::Hkcu,
                key: "Software\\rs-shell".into(),
                name: "NativeDesktop".into(),
                value_type: RegType::Dword,
                value: "1".into(),
                overwrite: vec![],
            }],
        }
    );
    assert!(
        p.manual
            .iter()
            .any(|m| m.starts_with("frame-rust con WinRust"))
    );
    let without = plan(&cat, &sel(&["frame-rust"]));
    assert!(without.steps.iter().all(|s| s.id != "post:frame-rust"));
}

#[test]
fn posts_split_into_steps_and_manual_tasks() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["hyperbox", "zed"]));
    assert_eq!(step(&p, "post:hyperbox").process, Process::User);
    assert!(matches!(
        &step(&p, "post:hyperbox").action,
        StepAction::Config { actions, .. } if matches!(actions.as_slice(), [Action::Env { .. }])
    ));
    assert_eq!(step(&p, "post:zed").deps, strings(&["install:zed"]));
    assert_eq!(p.manual.len(), 1);
    assert!(p.manual[0].starts_with("Hyperbox:"));
}

#[test]
fn interface_pieces_explain_how_to_open_them_without_new_steps() {
    let cat = Catalog::embedded();
    let ids = ["smooth", "rtaskmgr-win32", "wintools"];
    let p = plan(&cat, &sel(&ids));
    assert_eq!(
        p.manual,
        strings(&[
            "Smooth: arranca solo al iniciar sesión. Para verlo ya, cierra sesión y vuelve a entrar, o ábrelo desde Inicio.",
            "rtaskmgr: ábrelo desde Inicio.",
            "wintools: sus herramientas se abren desde Inicio; no sustituyen a las de Windows.",
        ])
    );
    assert!(
        p.steps.iter().all(|s| !s.id.starts_with("post:")),
        "{:?}",
        p.steps
    );
}

#[test]
fn associations_go_to_one_step() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["paperbat", "brave"]));
    let expected = vec![
        ("http".to_string(), "brave".to_string()),
        ("https".to_string(), "brave".to_string()),
        (".html".to_string(), "brave".to_string()),
        (".pdf".to_string(), "paperbat".to_string()),
    ];
    assert_eq!(p.assoc, expected);
    let assoc = step(&p, "assoc");
    assert_eq!(assoc.phase, 8);
    assert_eq!(assoc.action, StepAction::Assoc(expected));
    assert_eq!(assoc.deps, strings(&["install:brave", "install:paperbat"]));
    assert_eq!(
        p.manual,
        strings(&[
            "Por ahora se cambian a mano en Configuración › Aplicaciones › Aplicaciones predeterminadas: enlaces → Brave, .html → Brave, .pdf → Paperbat."
        ])
    );
}

#[test]
fn warnings_group_flags_in_catalogue_order() {
    let cat = Catalog::embedded();
    let p = plan(
        &cat,
        &sel(&["winrar", "hyperbox", "norbanner", "rust-search"]),
    );
    assert_eq!(
        p.warnings,
        vec![
            Warning {
                flag: Flag::SinFirmar,
                items: strings(&["rust-search"]),
            },
            Warning {
                flag: Flag::Joven,
                items: strings(&["norbanner", "rust-search", "hyperbox"]),
            },
            Warning {
                flag: Flag::Privacidad,
                items: strings(&["hyperbox"]),
            },
            Warning {
                flag: Flag::DePago,
                items: strings(&["winrar"]),
            },
        ]
    );
}

fn position(plan: &Plan, id: &str) -> usize {
    plan.steps
        .iter()
        .position(|s| s.id == id)
        .unwrap_or_else(|| panic!("no step {id} in {:?}", plan.steps))
}

#[test]
fn a_step_comes_after_what_it_needs_in_the_same_phase() {
    let mut cat = Catalog::embedded();
    let zed = cat.apps.iter_mut().find(|a| a.id == "zed").expect("zed");
    zed.requires = strings(&["helix"]);
    let p = plan(&cat, &sel(&["zed", "lapce"]));
    assert_eq!(step(&p, "install:zed").deps, strings(&["install:helix"]));
    assert_eq!(
        step(&p, "install:helix").phase,
        step(&p, "install:zed").phase
    );
    assert!(position(&p, "install:helix") < position(&p, "install:zed"));
    assert!(position(&p, "install:zed") < position(&p, "install:lapce"));
}

fn answered(cat: &Catalog, ids: &[&str], role: &str, owner: &str) -> Plan {
    let mut s = sel(ids);
    s.answers = BTreeMap::from([(role.to_string(), owner.to_string())]);
    plan(cat, &s)
}

#[test]
fn losers_without_release_actions_get_a_manual_note() {
    let cat = Catalog::embedded();
    let p = answered(
        &cat,
        &["rust-search", "glint-index"],
        "search",
        "rust-search",
    );
    assert!(p.steps.iter().all(|s| !s.id.starts_with("release")));
    assert_eq!(
        p.manual,
        strings(&[
            "Desactiva los atajos Win+S y Alt+Espacio en Índice de Glint: ahora los usa rust-search."
        ])
    );
    let p = answered(&cat, &["argus", "rtaskmgr-win32"], "task-manager", "argus");
    assert_eq!(
        p.manual,
        strings(&[
            "rtaskmgr: ábrelo desde Inicio.",
            "Desactiva el atajo Ctrl+Mayús+Esc en rtaskmgr-win32: ahora lo usa Argus.",
        ])
    );
}

#[test]
fn losers_with_release_actions_get_a_step_and_no_note() {
    let mut cat = Catalog::embedded();
    let index = cat
        .apps
        .iter_mut()
        .find(|a| a.id == "glint-index")
        .expect("glint-index");
    index.release = vec![reg(Hive::Hkcu, "Release")];
    let p = answered(
        &cat,
        &["rust-search", "glint-index"],
        "search",
        "rust-search",
    );
    assert_eq!(
        step(&p, "release:glint-index").action,
        StepAction::Config {
            item: "glint-index".into(),
            actions: vec![reg(Hive::Hkcu, "Release")],
        }
    );
    assert!(p.manual.is_empty(), "{:?}", p.manual);
}

fn reg(hive: Hive, name: &str) -> Action {
    Action::Registry {
        hive,
        key: "Software\\Argus".into(),
        name: name.into(),
        value_type: RegType::Dword,
        value: "1".into(),
        overwrite: vec![],
    }
}

#[test]
fn hklm_actions_go_to_the_worker_and_the_rest_to_the_user() {
    let mut cat = Catalog::embedded();
    let argus = cat
        .apps
        .iter_mut()
        .find(|a| a.id == "argus")
        .expect("argus");
    let env = Action::Env {
        name: "ARGUS".into(),
        value: "1".into(),
    };
    argus.claim = vec![reg(Hive::Hklm, "Claim")];
    argus.post = vec![
        reg(Hive::Hklm, "Machine"),
        reg(Hive::Hkcu, "User"),
        env.clone(),
    ];
    let p = plan(&cat, &sel(&["argus"]));
    let deps = strings(&["install:argus"]);
    let config = |actions| StepAction::Config {
        item: "argus".into(),
        actions,
    };
    for (id, process, actions) in [
        (
            "claim-hklm:argus",
            Process::Worker,
            vec![reg(Hive::Hklm, "Claim")],
        ),
        (
            "post:argus",
            Process::User,
            vec![reg(Hive::Hkcu, "User"), env],
        ),
        (
            "post-hklm:argus",
            Process::Worker,
            vec![reg(Hive::Hklm, "Machine")],
        ),
    ] {
        let s = step(&p, id);
        assert_eq!((s.phase, s.process), (8, process), "{id}");
        assert_eq!(s.action, config(actions), "{id}");
        assert_eq!(s.deps, deps, "{id}");
    }
    assert!(
        p.steps.iter().all(|s| s.id != "claim:argus"),
        "{:?}",
        p.steps
    );
}

fn subsets(items: &[String]) -> Vec<Vec<String>> {
    let mut out = vec![vec![]];
    for (i, a) in items.iter().enumerate() {
        out.push(vec![a.clone()]);
        for b in &items[i + 1..] {
            out.push(vec![a.clone(), b.clone()]);
        }
    }
    out
}

fn check_plan(plan: &Plan, picked: &BTreeSet<String>) {
    let mut keys = BTreeSet::new();
    for h in &plan.hotkeys {
        assert!(keys.insert(&h.key), "{picked:?}: {} has two owners", h.key);
        assert!(!h.released.contains(&h.owner), "{picked:?}: {h:?}");
    }
    let mut exts = BTreeSet::new();
    for (ext, _) in &plan.assoc {
        assert!(exts.insert(ext), "{picked:?}: {ext} has two owners");
    }
    let mut seen = BTreeSet::new();
    let mut last = 1;
    for s in &plan.steps {
        assert!((1..=9).contains(&s.phase), "{picked:?}: {s:?}");
        assert!(s.phase >= last, "{picked:?}: {} out of order", s.id);
        last = s.phase;
        for d in &s.deps {
            assert!(
                seen.contains(d.as_str()),
                "{picked:?}: {} needs {d} first",
                s.id
            );
        }
        assert!(seen.insert(s.id.as_str()), "{picked:?}: {} twice", s.id);
    }
}

fn check_owned(cat: &Catalog, plan: &Plan, picked: &BTreeSet<String>) {
    for s in &plan.steps {
        let StepAction::Install(id) = &s.action else {
            continue;
        };
        if !picked.contains(id) {
            continue;
        }
        let app = cat.apps.iter().find(|a| &a.id == id).expect("app");
        for role in cat.roles.iter().filter(|r| app.roles.contains(&r.id)) {
            for key in &role.owns {
                assert!(
                    plan.hotkeys.iter().any(|h| &h.key == key)
                        || plan.assoc.iter().any(|(k, _)| k == key),
                    "{picked:?}: {key} has no owner"
                );
            }
        }
    }
}

fn check_errors(errors: &[RuleError], picked: &BTreeSet<String>) {
    assert!(!errors.is_empty(), "{picked:?}");
    let has = |id: &String| picked.contains(id);
    for e in errors {
        let cause = match e {
            RuleError::Exclusive { items, .. } | RuleError::Max { items, .. } => {
                items.iter().all(has)
            }
            RuleError::Conflict { a, b } => has(a) || has(b),
            RuleError::Unavailable { item, .. } => has(item),
            RuleError::UnknownItem(_) | RuleError::BadAppx(_) | RuleError::UnknownTheme { .. } => {
                false
            }
        };
        assert!(cause, "{picked:?}: {e:?}");
    }
}

fn check_selection(cat: &Catalog, env: &Env, picked: BTreeSet<String>) -> bool {
    let mut s = Selection {
        picked: picked.clone(),
        ..Selection::default()
    };
    assert_eq!(availability(cat, &s, env).len(), cat.apps.len());
    let first = resolve(cat, &s, env);
    assert_eq!(first, resolve(cat, &s, env), "{picked:?}");
    let resolved = match first {
        Ok(Resolution::Questions(questions)) => {
            s.answers = questions
                .into_iter()
                .map(|q| (q.role, q.default))
                .collect::<BTreeMap<_, _>>();
            let again = resolve(cat, &s, env);
            assert_eq!(again, resolve(cat, &s, env), "{picked:?}");
            again
        }
        other => other,
    };
    match resolved {
        Ok(Resolution::Plan(p)) => {
            check_plan(&p, &picked);
            check_owned(cat, &p, &picked);
            true
        }
        Ok(Resolution::Questions(q)) => panic!("{picked:?}: answered but still asks {q:?}"),
        Err(errors) => {
            check_errors(&errors, &picked);
            false
        }
    }
}

fn role_subsets(cat: &Catalog, role: &str) -> Vec<Vec<String>> {
    let members: Vec<String> = cat
        .apps
        .iter()
        .filter(|a| a.roles.iter().any(|r| r == role))
        .map(|a| a.id.clone())
        .collect();
    subsets(&members)
}

#[test]
fn every_pair_of_roles_gives_one_owner_per_hotkey_and_a_stable_plan() {
    let cat = Catalog::embedded();
    let env = Env {
        vendors: BTreeSet::from([Hardware::Nvidia, Hardware::Amd, Hardware::Intel]),
        ..Env::default()
    };
    let per_role: Vec<Vec<Vec<String>>> = cat
        .roles
        .iter()
        .map(|role| role_subsets(&cat, &role.id))
        .collect();
    let mut plans = 0;
    let mut checked = 0;
    for i in 0..per_role.len() {
        for j in i..per_role.len() {
            for a in &per_role[i] {
                let others: &[Vec<String>] = if i == j { &[vec![]] } else { &per_role[j] };
                for b in others {
                    checked += 1;
                    if check_selection(&cat, &env, a.iter().chain(b).cloned().collect()) {
                        plans += 1;
                    }
                }
            }
        }
    }
    assert!(checked > 7_000, "{checked}");
    assert!(plans > checked / 4, "{plans} of {checked}");
}

#[test]
fn interface_screenshot_and_explorer_cross_cleanly() {
    let cat = Catalog::embedded();
    let env = Env::default();
    let [interface, screenshot, explorer] =
        ["interface", "screenshot", "explorer"].map(|r| role_subsets(&cat, r));
    let mut plans = 0;
    let mut checked = 0;
    for a in &interface {
        for b in &screenshot {
            for c in &explorer {
                checked += 1;
                let picked = a.iter().chain(b).chain(c).cloned().collect();
                if check_selection(&cat, &env, picked) {
                    plans += 1;
                }
            }
        }
    }
    assert_eq!(checked, 484);
    assert!(plans > checked / 6, "{plans} of {checked}");
}

#[test]
fn only_windows_update_ids_reach_the_drivers_step() {
    let cat = Catalog::embedded();
    let good = "11111111-1111-4111-8111-111111111111";
    let mut s = sel(&[]);
    s.drivers = strings(&["bad'id", &good.to_uppercase(), good]);
    assert_eq!(
        step(&plan(&cat, &s), "drivers").action,
        StepAction::Drivers(strings(&[good]))
    );
    s.drivers = strings(&["d1"]);
    assert!(plan(&cat, &s).steps.iter().all(|x| x.id != "drivers"));
}

#[test]
fn drivers_all_installs_whatever_windows_update_offers() {
    let cat = Catalog::embedded();
    let mut s = sel(&[]);
    s.drivers_all = true;
    s.drivers = strings(&["11111111-1111-4111-8111-111111111111"]);
    let p = plan(&cat, &s);
    let drivers = step(&p, "drivers");
    assert_eq!(drivers.action, StepAction::DriversAll);
    assert_eq!((drivers.phase, drivers.process), (3, Process::Worker));
    assert_eq!(drivers.deps, strings(&["restore"]));
}
