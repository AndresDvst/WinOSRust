use std::collections::BTreeSet;

use winosrust_core::catalog::{Action, App, Catalog, Hardware, Role, Source, Status};
use winosrust_core::hw::vendors;
use winosrust_core::plan::{HotkeyOwner, Plan, Process};
use winosrust_core::rules::{
    Avail, Env, Question, Reason, Resolution, RuleError, Selection, availability, fallback_text,
    next_screen, resolve,
};
use winosrust_core::text::fold;

fn sel(ids: &[&str]) -> Selection {
    Selection {
        picked: ids.iter().map(|id| id.to_string()).collect(),
        ..Selection::default()
    }
}

fn avail(cat: &Catalog, sel: &Selection, env: &Env, id: &str) -> Avail {
    availability(cat, sel, env)
        .remove(id)
        .unwrap_or_else(|| panic!("{id} has no availability"))
}

fn plan(cat: &Catalog, sel: &Selection) -> Plan {
    match resolve(cat, sel, &Env::default()) {
        Ok(Resolution::Plan(plan)) => plan,
        other => panic!("expected a plan, got {other:?}"),
    }
}

fn errors(cat: &Catalog, sel: &Selection) -> Vec<RuleError> {
    match resolve(cat, sel, &Env::default()) {
        Err(errors) => errors,
        other => panic!("expected errors, got {other:?}"),
    }
}

fn step_ids(plan: &Plan) -> Vec<&str> {
    plan.steps.iter().map(|s| s.id.as_str()).collect()
}

fn role<'c>(cat: &'c Catalog, id: &str) -> &'c Role {
    cat.roles.iter().find(|r| r.id == id).expect("role")
}

fn hotkey<'p>(plan: &'p Plan, key: &str) -> &'p HotkeyOwner {
    let owners: Vec<_> = plan.hotkeys.iter().filter(|h| h.key == key).collect();
    assert_eq!(owners.len(), 1, "{key}: {owners:?}");
    owners[0]
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|id| id.to_string()).collect()
}

#[test]
fn only_winrust_as_interface_forces_topbar() {
    let cat = Catalog::embedded();
    let s = sel(&["winrust"]);
    let topbar = avail(&cat, &s, &Env::default(), "topbar");
    assert_eq!(topbar, Avail::Forced(Reason::RequiredBy(ids(&["winrust"]))));
    if let Avail::Forced(reason) = topbar {
        assert_eq!(reason.text(&cat), "Lo necesita WinRust.");
    }
    assert!(step_ids(&plan(&cat, &s)).contains(&"winrust:topbar"));
}

#[test]
fn forced_by_two_lists_both_in_catalogue_order() {
    let cat = Catalog::embedded();
    let s = sel(&["rust-explorer", "winrust"]);
    let Avail::Forced(reason) = avail(&cat, &s, &Env::default(), "topbar") else {
        panic!("topbar is not forced");
    };
    assert_eq!(
        reason,
        Reason::RequiredBy(ids(&["winrust", "rust-explorer"]))
    );
    assert_eq!(reason.text(&cat), "Lo necesitan WinRust y rust-explorer.");
}

#[test]
fn norbanner_with_winrust_explorer_installs_the_app() {
    let cat = Catalog::embedded();
    let s = sel(&["norbanner", "rust-explorer"]);
    let env = Env::default();
    let topbar = avail(&cat, &s, &env, "topbar");
    assert_eq!(
        topbar,
        Avail::Off(Reason::Conflict {
            item: "topbar".into(),
            with: "norbanner".into()
        })
    );
    if let Avail::Off(reason) = topbar {
        assert_eq!(
            reason.text(&cat),
            "No se puede con Norbanner: las dos quieren la barra y la tecla Win."
        );
    }
    assert_eq!(
        avail(&cat, &s, &env, "rust-explorer"),
        Avail::Off(Reason::Needs("topbar".into()))
    );
    assert_eq!(
        avail(&cat, &s, &env, "rust-explorer-app"),
        Avail::Forced(Reason::Replaces("rust-explorer".into()))
    );
    let p = plan(&cat, &s);
    let steps = step_ids(&p);
    assert!(steps.contains(&"winrust:rust-explorer-app"), "{steps:?}");
    assert!(!steps.contains(&"winrust:rust-explorer"), "{steps:?}");
    assert!(!steps.contains(&"winrust:topbar"), "{steps:?}");
}

#[test]
fn norbanner_alone_offers_the_explorer_app() {
    let cat = Catalog::embedded();
    let s = sel(&["norbanner"]);
    let env = Env::default();
    assert_eq!(avail(&cat, &s, &env, "rust-explorer-app"), Avail::On);
    assert_eq!(
        avail(&cat, &s, &env, "rust-explorer"),
        Avail::Off(Reason::Needs("topbar".into()))
    );
}

#[test]
fn conflicts_switch_off_both_ways() {
    let cat = Catalog::embedded();
    let env = Env::default();
    let s = sel(&["topbar"]);
    assert_eq!(
        avail(&cat, &s, &env, "smooth"),
        Avail::Off(Reason::Conflict {
            item: "smooth".into(),
            with: "topbar".into()
        })
    );
    let s = sel(&["rust-explorer"]);
    assert_eq!(
        avail(&cat, &s, &env, "rust-explorer-app"),
        Avail::Off(Reason::Conflict {
            item: "rust-explorer-app".into(),
            with: "rust-explorer".into()
        })
    );
    let errs = errors(&cat, &sel(&["topbar", "smooth"]));
    assert!(
        errs.contains(&RuleError::Conflict {
            a: "smooth".into(),
            b: "topbar".into()
        }),
        "{errs:?}"
    );
}

#[test]
fn starship_and_oh_my_posh_are_exclusive() {
    let cat = Catalog::embedded();
    let errs = errors(&cat, &sel(&["starship", "oh-my-posh"]));
    assert!(
        errs.contains(&RuleError::Exclusive {
            role: "prompt".into(),
            items: ids(&["oh-my-posh", "starship"]),
        }),
        "{errs:?}"
    );
}

#[test]
fn three_terminals_exceed_the_maximum() {
    let cat = Catalog::embedded();
    let s = sel(&["alacritty", "wezterm", "rio"]);
    let errs = errors(&cat, &s);
    assert!(
        errs.contains(&RuleError::Max {
            role: "terminal".into(),
            max: 2,
            items: ids(&["alacritty", "wezterm", "rio"]),
        }),
        "{errs:?}"
    );
    let env = Env::default();
    let rio = avail(&cat, &s, &env, "rio");
    assert_eq!(rio, Avail::Off(Reason::Max(2)));
    if let Avail::Off(reason) = rio {
        assert_eq!(reason.text(&cat), "Ya tienes 2. Desmarca una.");
    }
    assert_eq!(avail(&cat, &s, &env, "alacritty"), Avail::On);
}

#[test]
fn two_terminals_lock_the_rest() {
    let cat = Catalog::embedded();
    let s = sel(&["alacritty", "wezterm"]);
    let env = Env::default();
    assert_eq!(avail(&cat, &s, &env, "warp"), Avail::Off(Reason::Max(2)));
    assert_eq!(
        avail(&cat, &s, &env, "windows-terminal"),
        Avail::Off(Reason::Max(2))
    );
    assert_eq!(avail(&cat, &s, &env, "wezterm"), Avail::On);
}

#[test]
fn one_candidate_owns_the_hotkey_without_asking() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["argus"]));
    assert_eq!(
        hotkey(&p, "ctrl-shift-esc"),
        &HotkeyOwner {
            key: "ctrl-shift-esc".into(),
            role: "task-manager".into(),
            owner: "argus".into(),
            released: vec![],
        }
    );
}

#[test]
fn two_candidates_ask_and_the_answer_releases_the_rest() {
    let cat = Catalog::embedded();
    let mut s = sel(&["rustyfiles", "glint"]);
    assert_eq!(
        resolve(&cat, &s, &Env::default()),
        Ok(Resolution::Questions(vec![Question {
            role: "explorer".into(),
            candidates: ids(&["glint", "rustyfiles"]),
            default: "glint".into(),
        }]))
    );
    s.answers.insert("explorer".into(), "rustyfiles".into());
    let p = plan(&cat, &s);
    let win_e = hotkey(&p, "win-e");
    assert_eq!(win_e.owner, "rustyfiles");
    assert_eq!(win_e.released, ids(&["glint"]));
    assert!(p.assoc.contains(&("folders".into(), "rustyfiles".into())));
}

#[test]
fn a_stale_answer_asks_again() {
    let cat = Catalog::embedded();
    let mut s = sel(&["rustyfiles", "glint"]);
    s.answers
        .insert("explorer".into(), "rust-explorer-app".into());
    assert!(matches!(
        resolve(&cat, &s, &Env::default()),
        Ok(Resolution::Questions(_))
    ));
}

#[test]
fn git_is_always_forced_and_in_phase_five() {
    let cat = Catalog::embedded();
    let s = sel(&[]);
    let git = avail(&cat, &s, &Env::default(), "git");
    assert_eq!(git, Avail::Forced(Reason::Always));
    if let Avail::Forced(reason) = git {
        assert_eq!(
            reason.text(&cat),
            "Se instala siempre: lo necesitan otras herramientas."
        );
    }
    let p = plan(&cat, &s);
    let step = p.steps.iter().find(|s| s.id == "install:git").expect("git");
    assert_eq!(step.phase, 5);
}

#[test]
fn rust_search_and_glint_index_share_one_owner() {
    let cat = Catalog::embedded();
    let mut s = sel(&["rust-search", "glint-index"]);
    let Ok(Resolution::Questions(questions)) = resolve(&cat, &s, &Env::default()) else {
        panic!("expected a question");
    };
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].role, "search");
    assert_eq!(questions[0].default, "glint-index");
    assert_eq!(
        avail(&cat, &s, &Env::default(), "glint"),
        Avail::Forced(Reason::RequiredBy(ids(&["glint-index"])))
    );
    s.answers.insert("search".into(), "rust-search".into());
    let p = plan(&cat, &s);
    for key in ["win-s", "alt-space"] {
        let owner = hotkey(&p, key);
        assert_eq!(owner.owner, "rust-search");
        assert_eq!(owner.released, ids(&["glint-index"]));
    }
}

#[test]
fn smooth_search_only_with_smooth_as_interface() {
    let cat = Catalog::embedded();
    let env = Env::default();
    for picked in [&[][..], &["winrust"][..], &["norbanner"][..]] {
        let a = avail(&cat, &sel(picked), &env, "smooth-search");
        assert_eq!(
            a,
            Avail::Off(Reason::OnlyWith {
                item: "smooth".into(),
                role: "interface".into()
            }),
            "{picked:?}"
        );
        if let Avail::Off(reason) = a {
            assert_eq!(reason.text(&cat), "Solo con Smooth como interfaz.");
        }
    }
    assert_eq!(
        avail(&cat, &sel(&["smooth"]), &env, "smooth-search"),
        Avail::On
    );
    let errs = errors(&cat, &sel(&["smooth-search"]));
    assert!(matches!(
        errs.as_slice(),
        [RuleError::Unavailable { item, .. }] if item == "smooth-search"
    ));
}

#[test]
fn amd_is_off_without_vendor_1002() {
    let cat = Catalog::embedded();
    let s = sel(&[]);
    let none = Env::default();
    let amd = avail(&cat, &s, &none, "amd-software");
    assert_eq!(amd, Avail::Off(Reason::NoHardware(Hardware::Amd)));
    if let Avail::Off(reason) = amd {
        assert_eq!(reason.text(&cat), "No hay hardware AMD.");
    }
    let env = Env {
        vendors: vendors(["PCI\\VEN_1002&DEV_73BF", "PCI\\VEN_8086&DEV_A780"]),
        ..Env::default()
    };
    assert_eq!(
        avail(&cat, &s, &env, "amd-software"),
        Avail::Off(Reason::Waiting("amd-software".into()))
    );
    assert_eq!(avail(&cat, &s, &env, "intel-dsa"), Avail::On);
    assert_eq!(
        avail(&cat, &s, &none, "intel-dsa"),
        Avail::Off(Reason::NoHardware(Hardware::Intel))
    );
}

#[test]
fn waiting_items_are_off_with_their_reason() {
    let cat = Catalog::embedded();
    let s = sel(&[]);
    for (id, text) in [
        ("bolttorrent", "En espera: 9 días y sin firmar."),
        ("rowel", "En espera: contraseñas sin auditar."),
    ] {
        let a = avail(&cat, &s, &Env::default(), id);
        assert_eq!(a, Avail::Off(Reason::Waiting(id.into())));
        if let Avail::Off(reason) = a {
            assert_eq!(reason.text(&cat), text);
        }
    }
    let errs = errors(&cat, &sel(&["rowel"]));
    assert_eq!(
        errs,
        vec![RuleError::Unavailable {
            item: "rowel".into(),
            reason: Reason::Waiting("rowel".into())
        }]
    );
    for id in ["rustyrar", "mailcraft", "notecraft", "solidcraft"] {
        assert_eq!(avail(&cat, &s, &Env::default(), id), Avail::On, "{id}");
    }
}

#[test]
fn unknown_items_are_rejected() {
    let cat = Catalog::embedded();
    assert_eq!(
        errors(&cat, &sel(&["not-in-catalogue"])),
        vec![RuleError::UnknownItem("not-in-catalogue".into())]
    );
}

#[test]
fn every_item_has_an_availability() {
    let cat = Catalog::embedded();
    let map = availability(&cat, &sel(&[]), &Env::default());
    assert_eq!(map.len(), cat.apps.len());
    assert_eq!(map["windows-shell"], Avail::On);
    assert_eq!(map["alacritty"], Avail::On);
}

#[test]
fn fallback_text_follows_the_base_and_planned_removals() {
    let cat = Catalog::embedded();
    let notes = role(&cat, "notes");
    let with_notepad = Env {
        appx: BTreeSet::from(["Microsoft.WindowsNotepad".to_string()]),
        ..Env::default()
    };
    let none = BTreeSet::new();
    assert_eq!(
        fallback_text(notes, &with_notepad, &none).as_deref(),
        Some("Si no eliges nada: Bloc de notas de Windows.")
    );
    let removing = BTreeSet::from(["Microsoft.WindowsNotepad".to_string()]);
    assert_eq!(
        fallback_text(notes, &with_notepad, &removing).as_deref(),
        Some("No se instala nada.")
    );
    assert_eq!(
        fallback_text(notes, &Env::default(), &none).as_deref(),
        Some("No se instala nada.")
    );
    assert_eq!(
        fallback_text(role(&cat, "explorer"), &Env::default(), &none).as_deref(),
        Some("Si no eliges nada: Explorador de archivos de Windows.")
    );
    assert_eq!(
        fallback_text(role(&cat, "interface"), &Env::default(), &none),
        None
    );
}

#[test]
fn next_screen_skips_questions_when_there_are_none() {
    let questions = Resolution::Questions(vec![Question {
        role: "explorer".into(),
        candidates: ids(&["glint", "rustyfiles"]),
        default: "glint".into(),
    }]);
    let plan = Resolution::Plan(Plan::default());
    assert_eq!(next_screen(7, &plan), 9);
    assert_eq!(next_screen(7, &questions), 8);
    assert_eq!(next_screen(8, &plan), 9);
    assert_eq!(next_screen(6, &plan), 7);
    assert_eq!(next_screen(11, &plan), 11);
}

#[test]
fn fold_ignores_case_and_accents() {
    assert_eq!(fold("Búsqueda"), "busqueda");
    assert_eq!(fold("ÑANDÚ Pingüino Ç"), "nandu pinguino c");
    assert_eq!(fold("Administrador de Tareas"), "administrador de tareas");
    assert_eq!(fold("Bu\u{301}squeda"), "busqueda");
    assert_eq!(fold("N\u{303}andu\u{301}"), "nandu");
    assert_eq!(fold("İstanbul"), "istanbul");
}

#[test]
fn vendors_read_pci_vendor_ids() {
    assert_eq!(
        vendors([
            "PCI\\VEN_10DE&DEV_2484&SUBSYS_146B10DE",
            "pci\\ven_8086&dev_a780",
            "USB\\VID_1002&PID_0001",
            "PCI\\VEN_1022&DEV_1480",
        ]),
        BTreeSet::from([Hardware::Nvidia, Hardware::Intel])
    );
    assert_eq!(
        vendors(vec!["PCI\\VEN_1002&DEV_73BF".to_string()]),
        BTreeSet::from([Hardware::Amd])
    );
    assert!(vendors(Vec::<String>::new()).is_empty());
}

#[test]
fn a_winrust_piece_is_not_the_default_answer() {
    let cat = Catalog::embedded();
    let s = sel(&["argus", "rtaskmgr-win32"]);
    assert_eq!(
        resolve(&cat, &s, &Env::default()),
        Ok(Resolution::Questions(vec![Question {
            role: "task-manager".into(),
            candidates: ids(&["rtaskmgr-win32", "argus"]),
            default: "argus".into(),
        }]))
    );
}

#[test]
fn forced_dependencies_do_not_own_hotkeys_or_folders() {
    let cat = Catalog::embedded();
    let alone = plan(&cat, &sel(&["glint-index"]));
    assert!(alone.steps.iter().any(|s| s.id == "install:glint"));
    assert!(alone.hotkeys.iter().all(|h| h.key != "win-e"), "{alone:?}");
    assert!(alone.assoc.iter().all(|(k, _)| k != "folders"), "{alone:?}");
    assert_eq!(hotkey(&alone, "win-s").owner, "glint-index");
    let both = plan(&cat, &sel(&["glint-index", "rustyfiles"]));
    let win_e = hotkey(&both, "win-e");
    assert_eq!(win_e.owner, "rustyfiles");
    assert!(win_e.released.is_empty(), "{win_e:?}");
    assert!(
        both.assoc
            .contains(&("folders".into(), "rustyfiles".into()))
    );
}

#[test]
fn topbar_forced_by_winrust_keeps_print_screen() {
    let cat = Catalog::embedded();
    assert!(
        cat.apps
            .iter()
            .any(|a| a.id == "topbar" && a.owns_when_required)
    );
    let p = plan(&cat, &sel(&["winrust"]));
    assert_eq!(hotkey(&p, "print-screen").owner, "topbar");
}

#[test]
fn another_interface_picked_leaves_winrust_on() {
    let cat = Catalog::embedded();
    let env = Env::default();
    for other in ["smooth", "norbanner"] {
        assert_eq!(
            avail(&cat, &sel(&[other]), &env, "winrust"),
            Avail::On,
            "{other}"
        );
        assert_eq!(
            avail(&cat, &sel(&[other]), &env, "topbar"),
            Avail::Off(Reason::Conflict {
                item: "topbar".into(),
                with: other.into()
            }),
            "{other}"
        );
    }
}

#[test]
fn selection_rejects_unknown_fields() {
    assert!(toml::from_str::<Selection>("picked = [\"argus\"]\n").is_ok());
    assert!(toml::from_str::<Selection>("picked = []\nrun_as = \"system\"\n").is_err());
}

#[test]
fn appx_removals_must_be_plain_package_names() {
    let cat = Catalog::embedded();
    for bad in ["*", "Microsoft.*", "", "Microsoft Bing", "a;b"] {
        let mut s = sel(&[]);
        s.appx_remove = BTreeSet::from([bad.to_string()]);
        assert_eq!(
            errors(&cat, &s),
            vec![RuleError::BadAppx(bad.into())],
            "{bad:?}"
        );
    }
    let mut s = sel(&[]);
    s.appx_remove = BTreeSet::from(["Microsoft.BingNews".to_string()]);
    assert!(plan(&cat, &s).steps.iter().any(|s| s.id == "appx-remove"));
}

#[test]
fn appx_removals_must_be_on_the_list() {
    let cat = Catalog::embedded();
    for bad in [
        "Microsoft.WindowsStore",
        "Microsoft.DesktopAppInstaller",
        "Microsoft.Bing_News-1",
        "microsoft.bingnews",
    ] {
        let mut s = sel(&[]);
        s.appx_remove = BTreeSet::from([bad.to_string()]);
        assert_eq!(
            errors(&cat, &s),
            vec![RuleError::BadAppx(bad.into())],
            "{bad:?}"
        );
    }
}

#[test]
fn rule_errors_read_well_for_the_gui() {
    let cat = Catalog::embedded();
    let first = |s: &Selection| errors(&cat, s).remove(0);
    let prompt = first(&sel(&["starship", "oh-my-posh"]));
    assert_eq!(
        prompt.text(&cat),
        "Oh My Posh y Starship no pueden ir juntos: elige uno."
    );
    let max = first(&sel(&["alacritty", "wezterm", "rio"]));
    assert_eq!(max.text(&cat), "Ya tienes 2 terminales. Desmarca una.");
    let conflict = RuleError::Conflict {
        a: "smooth".into(),
        b: "topbar".into(),
    };
    assert_eq!(conflict.text(&cat), "Smooth no se puede con topbar.");
    assert_eq!(first(&sel(&["nada"])).text(&cat), "No se reconoce «nada».");
    assert_eq!(
        first(&sel(&["smooth-search"])).text(&cat),
        "Búsqueda de Smooth: Solo con Smooth como interfaz."
    );
    assert_eq!(
        RuleError::BadAppx("Microsoft.*".into()).text(&cat),
        "«Microsoft.*» no es un nombre de paquete válido."
    );
    assert_eq!(
        RuleError::BadAppx("Microsoft.WindowsStore".into()).text(&cat),
        "«Microsoft.WindowsStore» no está en la lista de apps que se pueden quitar."
    );
    let err: &dyn std::error::Error = &conflict;
    assert_eq!(err.to_string(), "smooth conflicts with topbar");
}

#[test]
fn winrust_with_another_interface_is_an_exclusive_choice() {
    let cat = Catalog::embedded();
    for (other, name) in [("smooth", "Smooth"), ("norbanner", "Norbanner")] {
        let errs = errors(&cat, &sel(&[other, "winrust"]));
        assert_eq!(
            errs,
            vec![RuleError::Exclusive {
                role: "interface".into(),
                items: ids(&["winrust", other]),
            }],
            "{other}"
        );
        assert_eq!(
            errs[0].text(&cat),
            format!("WinRust y {name} no pueden ir juntos: elige uno.")
        );
    }
}

fn app_mut<'c>(cat: &'c mut Catalog, id: &str) -> &'c mut App {
    cat.apps.iter_mut().find(|a| a.id == id).expect("app")
}

#[test]
fn a_builtin_meets_a_requirement_until_a_rival_is_picked() {
    let mut cat = Catalog::embedded();
    app_mut(&mut cat, "alacritty").requires = ids(&["prompt-none"]);
    let env = Env::default();
    assert_eq!(avail(&cat, &sel(&[]), &env, "alacritty"), Avail::On);
    assert_eq!(
        avail(&cat, &sel(&["alacritty"]), &env, "prompt-none"),
        Avail::On
    );
    assert_eq!(
        avail(&cat, &sel(&["starship"]), &env, "alacritty"),
        Avail::Off(Reason::OnlyWith {
            item: "prompt-none".into(),
            role: "prompt".into()
        })
    );
    assert_eq!(hotkey(&plan(&cat, &sel(&[])), "win").owner, "windows-shell");
}

#[test]
fn picked_items_keep_their_own_state() {
    let cat = Catalog::embedded();
    let env = Env::default();
    assert_eq!(
        avail(&cat, &sel(&["winrust", "topbar"]), &env, "topbar"),
        Avail::On
    );
    assert_eq!(
        avail(&cat, &sel(&["git"]), &env, "git"),
        Avail::Forced(Reason::Always)
    );
    let s = sel(&["norbanner", "rust-explorer", "rust-explorer-app"]);
    assert_eq!(avail(&cat, &s, &env, "rust-explorer-app"), Avail::On);
}

#[test]
fn a_blocked_alternative_or_always_item_is_an_error() {
    let mut cat = Catalog::embedded();
    app_mut(&mut cat, "rust-explorer-app").status = Status::EnEspera;
    app_mut(&mut cat, "git").status = Status::EnEspera;
    assert_eq!(
        errors(&cat, &sel(&["norbanner", "rust-explorer"])),
        vec![RuleError::Unavailable {
            item: "rust-explorer".into(),
            reason: Reason::Needs("topbar".into())
        }]
    );
    assert_eq!(
        errors(&cat, &sel(&["git"])),
        vec![RuleError::Unavailable {
            item: "git".into(),
            reason: Reason::Waiting("git".into())
        }]
    );
}

#[test]
fn every_blocked_pick_stops_counting_as_a_conflict_source() {
    let mut cat = Catalog::embedded();
    app_mut(&mut cat, "zed").requires = ids(&["topbar"]);
    app_mut(&mut cat, "helix").requires = ids(&["topbar"]);
    app_mut(&mut cat, "lapce").conflicts = ids(&["zed"]);
    app_mut(&mut cat, "dorion").conflicts = ids(&["helix"]);
    let s = sel(&["norbanner", "zed", "helix"]);
    let env = Env::default();
    assert_eq!(avail(&cat, &s, &env, "lapce"), Avail::On);
    assert_eq!(avail(&cat, &s, &env, "dorion"), Avail::On);
    assert_eq!(
        errors(&cat, &sel(&["norbanner", "zed"])),
        vec![RuleError::Unavailable {
            item: "zed".into(),
            reason: Reason::Needs("topbar".into())
        }]
    );
}

#[test]
fn requirements_are_followed_down_the_chain() {
    let mut cat = Catalog::embedded();
    app_mut(&mut cat, "lapce").requires = ids(&["helix"]);
    app_mut(&mut cat, "helix").requires = ids(&["zed"]);
    let p = plan(&cat, &sel(&["lapce"]));
    assert!(step_ids(&p).contains(&"install:zed"), "{p:?}");
    app_mut(&mut cat, "helix").source = Some(Source::Feature {});
    let p = plan(&cat, &sel(&["lapce"]));
    let lapce = p
        .steps
        .iter()
        .find(|s| s.id == "install:lapce")
        .expect("lapce");
    assert_eq!(lapce.deps, ids(&["install:zed"]));
}

#[test]
fn every_terminal_over_the_maximum_is_locked() {
    let cat = Catalog::embedded();
    let env = Env::default();
    let s = sel(&["alacritty", "wezterm", "rio", "warp"]);
    for id in ["rio", "warp"] {
        assert_eq!(
            avail(&cat, &s, &env, id),
            Avail::Off(Reason::Max(2)),
            "{id}"
        );
    }
    let s = sel(&["alacritty", "wezterm", "rio"]);
    assert_eq!(
        avail(&cat, &s, &env, "windows-terminal"),
        Avail::Off(Reason::Max(2))
    );
}

#[test]
fn the_owner_claims_and_only_the_losers_release() {
    let mut cat = Catalog::embedded();
    let env = |name: &str| Action::Env {
        name: name.into(),
        value: "1".into(),
    };
    for id in ["glint", "rustyfiles"] {
        let app = app_mut(&mut cat, id);
        app.claim = vec![env("CLAIM")];
        app.release = vec![env("RELEASE")];
    }
    let mut s = sel(&["glint", "rustyfiles"]);
    s.answers.insert("explorer".into(), "rustyfiles".into());
    let p = plan(&cat, &s);
    let config: Vec<&str> = step_ids(&p)
        .into_iter()
        .filter(|id| id.starts_with("claim") || id.starts_with("release"))
        .collect();
    assert_eq!(config, ["release:glint", "claim:rustyfiles"]);
}

#[test]
fn post_when_needs_only_one_of_its_items() {
    let mut cat = Catalog::embedded();
    app_mut(&mut cat, "frame-rust").post_when[0]
        .any
        .push("glint".into());
    let p = plan(&cat, &sel(&["frame-rust", "glint"]));
    assert!(step_ids(&p).contains(&"post:frame-rust"), "{p:?}");
}

#[test]
fn vendors_ignore_malformed_ids() {
    assert!(vendors(["PCI\\VEN_10", "PCI\\VEN_10é0", "8086&DEV_A780", ""]).is_empty());
}

#[test]
fn a_replacement_owns_hotkeys_like_a_pick() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["norbanner", "rust-explorer"]));
    assert_eq!(hotkey(&p, "win-e").owner, "rust-explorer-app");
}

#[test]
fn every_loser_is_released() {
    let cat = Catalog::embedded();
    let mut s = sel(&["glint", "rustyfiles", "rust-explorer-app"]);
    s.answers.insert("explorer".into(), "glint".into());
    let p = plan(&cat, &s);
    assert_eq!(hotkey(&p, "win-e").released.len(), 2);
}

#[test]
fn fold_covers_the_whole_table_and_combining_range() {
    assert_eq!(fold("áàäâãéèëêíìïîóòöôõúùüûñç"), "aaaaaeeeeiiiiooooouuuunc");
    assert_eq!(fold("a\u{300}c\u{327}"), "ac");
}

#[test]
fn reasons_name_what_they_point_at() {
    let mut cat = Catalog::embedded();
    assert_eq!(
        Reason::Needs("topbar".into()).text(&cat),
        "Necesita topbar."
    );
    assert_eq!(
        Reason::Replaces("rust-explorer".into()).text(&cat),
        "Va en lugar de rust-explorer."
    );
    assert_eq!(
        Reason::NoHardware(Hardware::Nvidia).text(&cat),
        "No hay hardware NVIDIA."
    );
    assert_eq!(
        Reason::NoHardware(Hardware::Intel).text(&cat),
        "No hay hardware Intel."
    );
    assert_eq!(
        Reason::RequiredBy(ids(&["winrust", "rust-explorer", "norbanner"])).text(&cat),
        "Lo necesitan WinRust, rust-explorer y Norbanner."
    );
    app_mut(&mut cat, "rowel").why_off = None;
    assert_eq!(Reason::Waiting("rowel".into()).text(&cat), "En espera.");
}

#[test]
fn appx_names_are_ascii_and_matched_without_case() {
    let cat = Catalog::embedded();
    let mut s = sel(&[]);
    s.appx_remove = BTreeSet::from(["Microsoft.Ñews".to_string()]);
    assert_eq!(
        errors(&cat, &s),
        vec![RuleError::BadAppx("Microsoft.Ñews".into())]
    );
    let env = Env {
        appx: BTreeSet::from(["microsoft.windowsnotepad".to_string()]),
        ..Env::default()
    };
    assert_eq!(
        fallback_text(role(&cat, "notes"), &env, &BTreeSet::new()).as_deref(),
        Some("Si no eliges nada: Bloc de notas de Windows.")
    );
}

#[test]
fn torrent_links_are_associations_applied_by_the_worker() {
    let cat = Catalog::embedded();
    let p = plan(&cat, &sel(&["rqbit"]));
    assert!(p.hotkeys.iter().all(|h| h.key != "magnet"), "{p:?}");
    assert_eq!(
        p.assoc,
        [
            ("magnet".to_string(), "rqbit".to_string()),
            (".torrent".to_string(), "rqbit".to_string())
        ]
    );
    let assoc = p.steps.iter().find(|s| s.id == "assoc").expect("assoc");
    assert_eq!(assoc.process, Process::Worker);
}

const PROFILE: &str = r#"
catalog_version = "0.1.0"
picked = ["starship"]
retry = ["argus"]
tweak_level = "medio"

[themes]
prompt = { starship = "tokyo-night" }
fastfetch = "examples/13"
"#;

#[test]
fn an_exported_profile_loads() {
    use winosrust_core::rules::{Prompt, Themes};
    let s: Selection = toml::from_str(PROFILE).expect("profile");
    assert_eq!(s.catalog_version.as_deref(), Some("0.1.0"));
    assert_eq!(s.retry, ids(&["argus"]));
    assert_eq!(
        s.themes,
        Themes {
            prompt: Some(Prompt::Starship("tokyo-night".into())),
            fastfetch: Some("examples/13".into()),
        }
    );
    assert!(toml::from_str::<Selection>(&PROFILE.replace("fastfetch =", "fastfech =")).is_err());
    assert!(matches!(
        resolve(&Catalog::embedded(), &s, &Env::default()),
        Ok(Resolution::Plan(_))
    ));
}

#[test]
fn theme_ids_and_retry_items_come_from_the_catalogue() {
    use winosrust_core::rules::Prompt;
    let cat = Catalog::embedded();
    let mut s = sel(&["oh-my-posh"]);
    s.themes.prompt = Some(Prompt::Omp("tokyo-night".into()));
    s.themes.fastfetch = Some("examples/99".into());
    s.retry = ids(&["no-such-app"]);
    assert_eq!(
        errors(&cat, &s),
        vec![
            RuleError::UnknownItem("no-such-app".into()),
            RuleError::UnknownTheme {
                list: "omp".into(),
                id: "tokyo-night".into()
            },
            RuleError::UnknownTheme {
                list: "fastfetch".into(),
                id: "examples/99".into()
            },
        ]
    );
    assert_eq!(
        errors(&cat, &s)[1].text(&cat),
        "No se reconoce el tema «tokyo-night»."
    );
    s.themes.prompt = Some(Prompt::Omp("pure".into()));
    s.themes.fastfetch = Some("examples/13".into());
    s.retry = ids(&["oh-my-posh"]);
    assert!(matches!(
        resolve(&cat, &s, &Env::default()),
        Ok(Resolution::Plan(_))
    ));
}
