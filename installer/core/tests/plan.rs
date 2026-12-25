use std::collections::{BTreeMap, BTreeSet};

use winosrust_core::catalog::{Action, Catalog, Flag, Hardware, Hive, RegType};
use winosrust_core::plan::{Plan, Process, Step, StepAction, Warning};
use winosrust_core::rules::{Env, Resolution, Selection, TweakLevel, availability, resolve};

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
    s.drivers = strings(&["wu-1"]);
    let p = plan(&cat, &s);
    let restore = step(&p, "restore");
    assert_eq!((restore.phase, restore.process), (1, Process::Worker));
    assert_eq!(restore.action, StepAction::RestorePoint);
    for (id, phase) in [
        ("tweaks", 2),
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
    assert_eq!(
        step(&p, "tweaks").action,
        StepAction::Tweaks(TweakLevel::Medio)
    );
    assert_eq!(
        step(&p, "appx-remove").action,
        StepAction::AppxRemove(strings(&["Microsoft.BingNews"]))
    );
    assert_eq!(
        step(&p, "drivers").action,
        StepAction::Drivers(strings(&["wu-1"]))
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
    assert_eq!(ids, ["restore", "install:git", "install:smooth", "summary"]);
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
        .map(|role| {
            let members: Vec<String> = cat
                .apps
                .iter()
                .filter(|a| a.roles.contains(&role.id))
                .map(|a| a.id.clone())
                .collect();
            subsets(&members)
        })
        .collect();
    let mut plans = 0;
    let mut checked = 0;
    for i in 0..per_role.len() {
        for j in i..per_role.len() {
            for a in &per_role[i] {
                let others: &[Vec<String>] = if i == j { &[vec![]] } else { &per_role[j] };
                for b in others {
                    let picked: BTreeSet<String> = a.iter().chain(b).cloned().collect();
                    let mut s = Selection {
                        picked: picked.clone(),
                        ..Selection::default()
                    };
                    checked += 1;
                    assert_eq!(availability(&cat, &s, &env), availability(&cat, &s, &env));
                    let first = resolve(&cat, &s, &env);
                    assert_eq!(first, resolve(&cat, &s, &env), "{picked:?}");
                    let resolved = match first {
                        Ok(Resolution::Questions(questions)) => {
                            s.answers = questions
                                .into_iter()
                                .map(|q| (q.role, q.default))
                                .collect::<BTreeMap<_, _>>();
                            let again = resolve(&cat, &s, &env);
                            assert_eq!(again, resolve(&cat, &s, &env), "{picked:?}");
                            again
                        }
                        other => other,
                    };
                    match resolved {
                        Ok(Resolution::Plan(p)) => {
                            plans += 1;
                            check_plan(&p, &picked);
                        }
                        Ok(Resolution::Questions(q)) => {
                            panic!("{picked:?}: answered but still asks {q:?}")
                        }
                        Err(_) => {}
                    }
                }
            }
        }
    }
    assert!(checked > 7_000, "{checked}");
    assert!(plans > checked / 4, "{plans} of {checked}");
}
