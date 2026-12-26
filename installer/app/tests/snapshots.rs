mod common;

use slint::language::ColorScheme;
use slint::platform::Key;
use slint::{ComponentHandle, Model, ModelRc};
use winosrust_app::sys::fake;
use winosrust_app::ui::{self, Options};
use winosrust_app::{Card, CardState, DriverScan, LogoKind, Palette, Wizard};

use common::*;

#[test]
fn screens() {
    let h = harness();

    let app = h.open(Options::default());
    let wizard = app.global::<Wizard>();
    h.snapshot("s00-start");
    h.advance(ms(50));
    assert!(wizard.get_splash_started());
    h.advance(ms(300));
    h.snapshot("s00-anim");
    h.advance(ms(1450));
    assert_eq!(wizard.get_screen(), 0);
    h.snapshot("s00");

    h.advance(ms(300));
    assert_eq!(wizard.get_screen(), 1);
    h.advance(ms(400));
    h.snapshot("s01");

    wizard.invoke_next();
    assert_eq!(wizard.get_screen(), 2);
    assert_eq!(wizard.get_notices(), 2);
    h.snapshot("s02");

    wizard.invoke_next();
    assert_eq!(wizard.get_screen(), 3);
    h.snapshot("s03");

    assert_eq!(wizard.get_appx_checked(), 0);
    wizard.invoke_appx_set_all(true);
    assert_eq!(wizard.get_appx_checked(), 7);
    wizard.invoke_appx_toggled(5);
    wizard.invoke_appx_toggled(6);
    assert_eq!(wizard.get_appx_checked(), 5);
    wizard.invoke_appx_toggled(99);
    assert_eq!(wizard.get_appx_checked(), 5);
    wizard.set_appx_expanded(true);
    h.render();
    wizard.set_scroll(-2000.0);
    h.snapshot("s03-bottom");

    for (screen, name) in [(4, "s04"), (5, "s05"), (6, "s06"), (7, "s07"), (8, "s08")] {
        wizard.invoke_next();
        assert_eq!(wizard.get_screen(), screen);
        assert_eq!(wizard.get_scroll(), 0.0);
        h.snapshot(name);
    }
    wizard.invoke_next();
    assert_eq!(wizard.get_screen(), ui::PREVIEW);
    wizard.invoke_next();
    assert_eq!(wizard.get_screen(), ui::PREVIEW);
    for _ in 0..8 {
        wizard.invoke_back();
    }
    assert_eq!(wizard.get_screen(), 1);

    app.global::<Palette>().set_color_scheme(ColorScheme::Dark);
    for name in [
        "s02-dark", "s03-dark", "s04-dark", "s05-dark", "s06-dark", "s07-dark", "s08-dark",
    ] {
        wizard.invoke_next();
        h.snapshot(name);
    }
    app.global::<Palette>().set_color_scheme(ColorScheme::Light);
    drop(app);

    let app = h.open(Options {
        startup: true,
        reduce_motion: true,
        resume: false,
        undo: false,
    });
    let wizard = app.global::<Wizard>();
    h.snapshot("s00-static");
    h.advance(ui::SPLASH);
    assert_eq!(wizard.get_screen(), 1);
    h.snapshot("s01-startup");
}

#[test]
fn splash_ignores_input() {
    let h = harness();
    let app = h.open(Options::default());
    let wizard = app.global::<Wizard>();
    h.advance(ms(50));
    h.advance(ms(600));
    h.click(100.0, 440.0);
    h.key(Key::Return);
    h.key(Key::Tab);
    h.key(Key::Space);
    assert_eq!(wizard.get_screen(), 0);
    h.advance(ui::SPLASH);
    assert_eq!(wizard.get_screen(), 1);
}

#[test]
fn keyboard_and_pointer() {
    let h = harness();
    let app = h.open_past_splash(Options::default());
    let wizard = app.global::<Wizard>();

    h.key_repeat(Key::Return);
    assert_eq!(wizard.get_screen(), 1);
    h.key(Key::Return);
    assert_eq!(wizard.get_screen(), 2);

    let about = flag();
    let seen = about.clone();
    wizard.on_about(move || seen.set(true));
    h.render();
    h.key(Key::Tab);
    h.key(Key::Return);
    assert!(about.get());
    assert_eq!(wizard.get_screen(), 2);

    wizard.invoke_next();
    assert_eq!(wizard.get_screen(), 3);
    h.render();
    assert_eq!(wizard.get_level(), 2);
    h.key(Key::RightArrow);
    assert_eq!(wizard.get_level(), 3);
    h.key(Key::RightArrow);
    assert_eq!(wizard.get_level(), 3);
    h.key(Key::LeftArrow);
    h.key(Key::UpArrow);
    assert_eq!(wizard.get_level(), 1);
    h.key(Key::DownArrow);
    assert_eq!(wizard.get_level(), 2);

    let (size, before) = h.render();
    let before = region(size, &before, 214, 250, 600);
    h.key(Key::Tab);
    h.key(Key::Tab);
    h.key(Key::Space);
    let (_, collapsed) = h.render();
    assert_ne!(region(size, &collapsed, 214, 250, 600), before);
    h.click(875.0, 170.0);
    assert_eq!(wizard.get_level(), 3);
    h.click(690.0, 200.0);
    assert_eq!(wizard.get_level(), 2);
    h.render();
    let (_, after) = h.render();
    assert_eq!(region(size, &after, 214, 250, 600), before);

    for _ in 0..4 {
        h.key(Key::Tab);
    }
    assert_eq!(wizard.get_appx_checked(), 0);
    h.key(Key::Space);
    assert_eq!(wizard.get_appx_checked(), 7);
    h.key(Key::Space);
    assert_eq!(wizard.get_appx_checked(), 0);
    h.key(Key::Return);
    assert_eq!(wizard.get_screen(), 4);
    wizard.invoke_back();
    assert_eq!(wizard.get_screen(), 3);
    h.render();

    h.click(690.0, 200.0);
    h.click(268.0, 554.0);
    assert_eq!(wizard.get_appx_checked(), 7);
    h.key(Key::Space);
    assert_eq!(wizard.get_appx_checked(), 0);
    h.key_repeat(Key::Space);
    assert_eq!(wizard.get_appx_checked(), 0);
}

#[test]
fn startup_buttons() {
    let h = harness();
    let app = h.open_past_splash(Options {
        startup: true,
        reduce_motion: true,
        resume: false,
        undo: false,
    });
    let wizard = app.global::<Wizard>();
    let quit = flag();
    let seen = quit.clone();
    wizard.on_quit(move || seen.set(true));
    let never = flag();
    let seen = never.clone();
    wizard.on_never_show(move || seen.set(true));

    h.key(Key::Tab);
    h.key(Key::Return);
    assert!(quit.get());
    assert!(!never.get());

    quit.set(false);
    h.key(Key::Tab);
    h.key(Key::Return);
    assert!(never.get());
    assert!(!quit.get());
}

#[test]
fn minimum_size_reaches_the_foot() {
    let h = harness();
    let app = h.open_past_splash(Options {
        startup: true,
        reduce_motion: true,
        resume: false,
        undo: false,
    });
    let wizard = app.global::<Wizard>();
    let about = flag();
    let seen = about.clone();
    wizard.on_about(move || seen.set(true));

    h.resize(MIN_WIDTH, MIN_HEIGHT);
    h.snapshot("s01-min");
    h.click(MIN_WIDTH - 70.0, MIN_HEIGHT - 24.0);
    assert!(about.get());

    wizard.invoke_next();
    h.snapshot("s02-min");
    h.click(MIN_WIDTH - 60.0, MIN_HEIGHT - 28.0);
    assert_eq!(wizard.get_screen(), 3);
    h.snapshot("s03-min");
    h.click(MIN_WIDTH - 160.0, MIN_HEIGHT - 28.0);
    assert_eq!(wizard.get_screen(), 2);

    wizard.invoke_go_to(5);
    h.snapshot("s05-min");
    h.click(MIN_WIDTH - 60.0, MIN_HEIGHT - 28.0);
    assert_eq!(wizard.get_screen(), 6);
}

#[test]
fn terminal_cards_follow_mouse_keyboard_and_the_limit() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(6);
    h.render();
    let term = |id: &str| card(wizard.get_terminals(), id);

    assert_eq!(wizard.get_terminals_picked(), 2);
    assert_eq!(term("rio").state, CardState::Off);
    assert_eq!(term("rio").reason, "Ya tienes 2. Desmarca una.");
    assert_eq!(term("windows-terminal").state, CardState::Off);
    assert_eq!(card(wizard.get_always(), "git").state, CardState::Forced);

    h.key(Key::Tab);
    h.key(Key::Tab);
    h.key(Key::Space);
    assert!(!term("alacritty").checked);
    assert_eq!(wizard.get_terminals_picked(), 1);
    assert_eq!(term("rio").state, CardState::On);
    h.key_repeat(Key::Space);
    assert!(!term("alacritty").checked);
    h.key(Key::Space);
    assert!(term("alacritty").checked);
    assert_eq!(term("rio").state, CardState::Off);

    h.click(850.0, 300.0);
    assert!(!term("rio").checked);
    h.click(600.0, 300.0);
    assert!(!term("wezterm").checked);
    assert_eq!(wizard.get_terminals_picked(), 1);
    assert_eq!(term("rio").state, CardState::On);
    h.click(850.0, 300.0);
    assert!(term("rio").checked);
    assert_eq!(wizard.get_terminals_picked(), 2);
    assert_eq!(term("wezterm").state, CardState::Off);
    assert_eq!(term("wezterm").reason, "Ya tienes 2. Desmarca una.");
    h.snapshot("s06-limit");
    h.key(Key::Return);
    assert_eq!(wizard.get_screen(), 7);
}

#[test]
fn interface_radio_moves_with_arrows_and_unlocks_pieces() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(5);
    h.render();
    let section = |key: &str| {
        wizard
            .get_personal()
            .iter()
            .find(|s| s.key == key)
            .unwrap()
            .cards
    };

    assert_eq!(wizard.get_interface_id(), "norbanner");
    assert_eq!(card(section("winrust"), "topbar").state, CardState::Off);
    assert_eq!(
        card(section("winrust"), "topbar").reason,
        "No se puede con Norbanner: las dos quieren la barra y la tecla Win."
    );
    let explorer = card(section("explorer"), "rust-explorer");
    assert_eq!(explorer.state, CardState::Off);
    assert_eq!(explorer.reason, "Necesita topbar.");
    assert_eq!(
        card(section("explorer"), "rust-explorer-app").state,
        CardState::On
    );
    assert_eq!(
        card(section("search"), "smooth-search").state,
        CardState::Off
    );
    assert!(wizard.get_personal_live().row_data(6).unwrap().nothing_left);

    h.key(Key::Tab);
    h.key(Key::Tab);
    h.key(Key::RightArrow);
    assert_eq!(wizard.get_interface_id(), "norbanner");
    h.key(Key::LeftArrow);
    assert_eq!(wizard.get_interface_id(), "smooth");
    assert_eq!(
        card(section("search"), "smooth-search").state,
        CardState::On
    );
    h.key(Key::UpArrow);
    assert_eq!(wizard.get_interface_id(), "winrust");
    let topbar = card(section("winrust"), "topbar");
    assert_eq!(topbar.state, CardState::Forced);
    assert!(topbar.checked);
    assert_eq!(topbar.reason, "Lo necesita WinRust.");
    assert_eq!(
        card(section("explorer"), "rust-explorer").state,
        CardState::On
    );
    h.snapshot("s05-winrust");

    h.click(420.0, 200.0);
    assert_eq!(wizard.get_interface_id(), "windows-shell");
    assert!(card(section("interface"), "windows-shell").checked);
    assert!(!card(section("interface"), "winrust").checked);
    assert_eq!(card(section("winrust"), "topbar").state, CardState::On);

    assert_eq!(wizard.get_scroll(), 0.0);
    for _ in 0..8 {
        h.key(Key::Tab);
    }
    assert!(wizard.get_scroll() < 0.0);
    h.snapshot("s05-tabbed");
}

#[test]
fn a_replaced_pick_hides_and_an_off_pick_stays_checked() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(5);
    let section = |key: &str| {
        wizard
            .get_personal()
            .iter()
            .find(|s| s.key == key)
            .unwrap()
            .cards
    };

    wizard.invoke_pick("interface".into(), "winrust".into());
    wizard.invoke_toggled("rust-explorer".into());
    assert!(card(section("explorer"), "rust-explorer").checked);
    wizard.invoke_pick("interface".into(), "norbanner".into());
    assert!(!ids(section("explorer")).contains(&"rust-explorer".to_owned()));
    assert!(!ids(section("winrust")).contains(&"rust-explorer".to_owned()));
    let app_card = card(section("explorer"), "rust-explorer-app");
    assert_eq!(app_card.state, CardState::Replacing);
    assert!(app_card.checked);
    assert_eq!(app_card.reason, "Va en lugar de rust-explorer.");
    assert_eq!(wizard.get_shared_roles(), 2);

    wizard.invoke_toggled("rust-explorer-app".into());
    let app_card = card(section("explorer"), "rust-explorer-app");
    assert_eq!(app_card.state, CardState::On);
    assert!(!app_card.checked);
    let explorer = card(section("explorer"), "rust-explorer");
    assert_eq!(explorer.state, CardState::Off);
    assert!(!explorer.checked);

    let answer = |role: &str| {
        wizard
            .get_questions()
            .iter()
            .find(|q| q.role == role)
            .and_then(|q| q.cards.iter().find(|c| c.checked))
            .map(|c| c.id.to_string())
    };
    wizard.invoke_answer("task-manager".into(), "rtaskmgr-win32".into());
    assert_eq!(answer("task-manager").as_deref(), Some("rtaskmgr-win32"));

    wizard.invoke_pick("interface".into(), "smooth".into());
    wizard.invoke_toggled("smooth-search".into());
    assert!(card(section("search"), "smooth-search").checked);
    assert_eq!(wizard.get_shared_roles(), 3);
    wizard.invoke_pick("interface".into(), "norbanner".into());
    let search = card(section("search"), "smooth-search");
    assert_eq!(search.state, CardState::Off);
    assert!(search.checked);
    assert_eq!(search.reason, "Solo con Smooth como interfaz.");
    assert_eq!(wizard.get_shared_roles(), 2);
    assert_eq!(wizard.get_interface_id(), "norbanner");
    let roles: Vec<String> = wizard
        .get_questions()
        .iter()
        .map(|q| q.role.to_string())
        .collect();
    assert_eq!(roles, ["explorer", "task-manager", "terminal"]);
    assert_eq!(answer("task-manager").as_deref(), Some("rtaskmgr-win32"));
    assert_eq!(
        wizard
            .get_questions()
            .iter()
            .find(|q| q.role == "task-manager")
            .map(|q| ids(q.cards)),
        Some(vec!["argus".to_owned(), "rtaskmgr-win32".to_owned()])
    );
    wizard.invoke_toggled("smooth-search".into());
    let search = card(section("search"), "smooth-search");
    assert!(!search.checked);
    assert_eq!(search.state, CardState::Off);
    wizard.invoke_toggled("smooth-search".into());
    assert!(!card(section("search"), "smooth-search").checked);
}

#[test]
fn an_empty_interface_shows_windows_and_takes_the_keyboard() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(5);
    wizard.invoke_pick("interface".into(), "windows-shell".into());
    h.render();
    let interface = || {
        wizard
            .get_personal()
            .iter()
            .find(|s| s.key == "interface")
            .unwrap()
            .cards
    };
    let checked: Vec<String> = interface()
        .iter()
        .filter(|c| c.checked)
        .map(|c| c.id.to_string())
        .collect();
    assert_eq!(checked, ["windows-shell"]);
    assert_eq!(wizard.get_interface_id(), "windows-shell");
    let (size, before) = h.render();
    let before = region(size, &before, 0, 150, 260);
    h.key(Key::Tab);
    h.key(Key::Tab);
    let (_, ringed) = h.render();
    assert!(region(size, &ringed, 0, 150, 260) != before);
    h.key(Key::Space);
    assert_eq!(wizard.get_interface_id(), "windows-shell");
    h.key(Key::RightArrow);
    assert_ne!(wizard.get_interface_id(), "windows-shell");
    h.key(Key::LeftArrow);
    assert_eq!(wizard.get_interface_id(), "windows-shell");
}

#[test]
fn prompt_radio_switches_and_falls_back_to_none() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(6);
    h.render();
    let prompt = |id: &str| card(wizard.get_prompts(), id);
    assert_eq!(wizard.get_prompt_id(), "oh-my-posh");
    assert!(prompt("oh-my-posh").checked);
    assert!(!prompt("prompt-none").checked);

    wizard.invoke_pick("prompt".into(), "starship".into());
    assert_eq!(wizard.get_prompt_id(), "starship");
    assert!(prompt("starship").checked);
    assert!(!prompt("oh-my-posh").checked);

    wizard.invoke_step("prompt".into(), -1);
    assert_ne!(wizard.get_prompt_id(), "starship");
    wizard.invoke_pick("prompt".into(), "prompt-none".into());
    assert_eq!(wizard.get_prompt_id(), "prompt-none");
    assert!(prompt("prompt-none").checked);
    assert_eq!(wizard.get_prompts().iter().filter(|c| c.checked).count(), 1);
    h.snapshot("s06-no-prompt");
}

#[test]
fn drivers_toggle_and_survive_a_rescan() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(4);
    h.render();
    let driver = |id: &str| card(wizard.get_updates(), id);
    let ids: Vec<String> = fake::updates().into_iter().map(|u| u.id).collect();
    let (nvidia, intel) = (ids[0].as_str(), ids[1].as_str());
    assert_eq!(wizard.get_updates().row_count(), 3);
    assert!(driver(intel).checked);
    assert_eq!(driver(nvidia).name, "NVIDIA GeForce RTX 3060");
    assert_eq!(driver(nvidia).desc, "Nuevo: 32.0.15.6094 · NVIDIA");
    assert_eq!(wizard.get_driver_scan(), DriverScan::Found);

    wizard.invoke_driver_toggled(intel.into());
    assert!(!driver(intel).checked);
    assert!(driver(nvidia).checked);
    wizard.invoke_rescan();
    assert_eq!(wizard.get_hardware().row_count(), 2);
    assert!(!driver(intel).checked);
    wizard.invoke_driver_toggled(intel.into());
    assert!(driver(intel).checked);

    let kinds: Vec<String> = wizard
        .get_hardware()
        .iter()
        .map(|hw| hw.kind.to_string())
        .collect();
    assert_eq!(kinds, ["gpu", "cpu"]);
    assert_eq!(
        common::ids(wizard.get_vendor_apps()),
        ["nvidia-app", "intel-dsa"]
    );
    let groups: Vec<String> = wizard
        .get_driver_groups()
        .iter()
        .map(|g| g.title.to_string())
        .collect();
    assert_eq!(groups, ["Gráfica", "Sonido", "Chipset y sistema", "Otros"]);
}

#[test]
fn no_card_has_more_chips_than_the_flow_shows() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    let mut models: Vec<ModelRc<Card>> = vec![
        wizard.get_vendor_apps(),
        wizard.get_always(),
        wizard.get_terminals(),
        wizard.get_prompts(),
        wizard.get_fastfetch(),
        wizard.get_shells(),
        wizard.get_cli(),
    ];
    models.extend(wizard.get_personal().iter().map(|s| s.cards));
    models.extend(wizard.get_optional().iter().map(|s| s.cards));
    let most = models
        .iter()
        .flat_map(|m| m.iter())
        .map(|c| c.chips.row_count())
        .max()
        .unwrap();
    assert!(most <= 6, "{most}");
}

#[test]
fn search_folds_accents_across_the_list() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(7);
    h.render();
    let shown = || -> Vec<String> {
        wizard
            .get_optional()
            .iter()
            .flat_map(|s| ids(s.cards))
            .collect()
    };
    let all = shown().len();
    let (size, blank) = h.render();
    let placeholder = area(size, &blank, 700..960, 95..125);
    assert_eq!(wizard.get_optional_picked(), 4);

    h.click(830.0, 110.0);
    h.type_text("MUSICA");
    assert_eq!(wizard.get_query(), "MUSICA");
    assert_eq!(shown(), ["termusic", "loopcraft"]);
    assert_eq!(wizard.get_matches(), 2);

    for _ in 0..6 {
        h.key(Key::Backspace);
    }
    h.type_text("cráft");
    let found = shown();
    assert!(found.contains(&"photocraft".to_owned()));
    assert!(found.contains(&"craft-launcher".to_owned()));
    assert!(!found.contains(&"zed".to_owned()));
    h.snapshot("s07-search");

    for _ in 0..5 {
        h.key(Key::Backspace);
    }
    h.type_text("zzz");
    assert!(shown().is_empty());
    assert_eq!(wizard.get_matches(), 0);

    h.click(825.0, 652.0);
    assert_eq!(wizard.get_screen(), 6);
    h.render();
    h.click(921.0, 652.0);
    assert_eq!(wizard.get_screen(), 7);
    let (size, kept) = h.render();
    assert!(shown().is_empty());
    assert_eq!(wizard.get_query(), "zzz");
    assert!(area(size, &kept, 700..960, 95..125) != placeholder);

    wizard.invoke_search("".into());
    assert_eq!(shown().len(), all);
    assert_eq!(wizard.get_optional_picked(), 4);
}

#[test]
fn optional_apps_are_one_list_with_section_headings() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(7);
    h.render();
    let sections: Vec<(String, String)> = wizard
        .get_optional()
        .iter()
        .map(|s| (s.key.to_string(), s.heading.to_string()))
        .collect();
    let keys: Vec<&str> = sections.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        [
            "editors",
            "chat",
            "git-gui",
            "torrents",
            "more",
            "craft",
            "craft-image",
            "craft-video",
            "craft-office",
            "craft-other",
            "agents-terminal",
            "agents-desktop",
            "agents-local",
        ]
    );
    let headings: Vec<(&str, &str)> = sections
        .iter()
        .filter(|(_, h)| !h.is_empty())
        .map(|(k, h)| (k.as_str(), h.as_str()))
        .collect();
    assert_eq!(
        headings,
        [
            ("craft", "Suite Craft"),
            ("agents-terminal", "Agentes de IA")
        ]
    );
    h.snapshot("s07-top");
    let mut deepest = 0.0f32;
    for _ in 0..80 {
        h.key(Key::Tab);
        let scroll = wizard.get_scroll();
        if scroll < deepest {
            deepest = scroll;
            h.snapshot("s07-agents");
        }
    }
    assert!(deepest < -1500.0, "{deepest}");
}

#[test]
fn drivers_draw_monograms_for_the_vendor_brands() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(4);
    h.render();
    for (id, mono) in [("nvidia-app", "Nv"), ("intel-dsa", "In")] {
        let found = card(wizard.get_vendor_apps(), id);
        assert_eq!(found.logo, LogoKind::Mono, "{id}");
        assert_eq!(found.mono, mono, "{id}");
    }
    for found in wizard.get_updates().iter() {
        assert_eq!(found.logo, LogoKind::Mono, "{}", found.id);
        assert!(!found.mono.is_empty(), "{}", found.id);
    }
    assert!(wizard.get_hardware().iter().all(|hw| !hw.mono.is_empty()));
}

#[test]
fn new_personal_apps_are_offered_with_their_logos() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(5);
    h.render();
    let cards: Vec<Card> = wizard
        .get_personal()
        .iter()
        .flat_map(|s| s.cards.iter().collect::<Vec<_>>())
        .collect();
    let find = |id: &str| {
        cards
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("{id}"))
            .clone()
    };
    for (id, logo) in [
        ("rustyrar", LogoKind::Image),
        ("mailcraft", LogoKind::Image),
        ("notecraft", LogoKind::Mono),
    ] {
        let found = find(id);
        assert_eq!(found.logo, logo, "{id}");
        assert_ne!(found.state, CardState::Off, "{id}: {}", found.reason);
        assert!(!found.chips.iter().any(|c| c.text == "@en-espera"), "{id}");
    }
}

#[test]
fn questions_keep_the_default_and_take_an_answer() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    let answer = |role: &str| {
        wizard
            .get_questions()
            .iter()
            .find(|q| q.role == role)
            .and_then(|q| q.cards.iter().find(|c| c.checked))
            .map(|c| c.id.to_string())
    };
    wizard.invoke_go_to(8);
    h.render();
    let roles: Vec<String> = wizard
        .get_questions()
        .iter()
        .map(|q| q.role.to_string())
        .collect();
    assert_eq!(roles, ["explorer", "task-manager", "terminal"]);
    assert_eq!(answer("explorer").as_deref(), Some("glint"));
    assert_eq!(answer("task-manager").as_deref(), Some("argus"));
    assert_eq!(answer("terminal").as_deref(), Some("alacritty"));

    h.click(780.0, 188.0);
    assert_eq!(answer("explorer").as_deref(), Some("rustyfiles"));
    h.key(Key::LeftArrow);
    assert_eq!(answer("explorer").as_deref(), Some("glint"));
    h.key(Key::Tab);
    h.key(Key::RightArrow);
    assert_eq!(answer("task-manager").as_deref(), Some("rtaskmgr-win32"));
    h.key(Key::RightArrow);
    assert_eq!(answer("task-manager").as_deref(), Some("rtaskmgr-win32"));
    h.snapshot("s08-answered");

    for id in ["rustyfiles", "rtaskmgr-win32", "wezterm"] {
        wizard.invoke_toggled(id.into());
    }
    assert_eq!(wizard.get_questions().row_count(), 0);
    wizard.invoke_go_to(7);
    wizard.invoke_next();
    assert_eq!(wizard.get_screen(), ui::PREVIEW);
    wizard.invoke_back();
    assert_eq!(wizard.get_screen(), 7);
    wizard.invoke_toggled("wezterm".into());
    assert_eq!(wizard.get_questions().row_count(), 1);
    wizard.invoke_next();
    assert_eq!(wizard.get_screen(), 8);
}

#[test]
fn unchecking_an_off_card_with_space_lets_tab_move_on() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(5);
    wizard.invoke_pick("interface".into(), "smooth".into());
    wizard.invoke_toggled("smooth-search".into());
    wizard.invoke_pick("interface".into(), "norbanner".into());
    h.render();
    let search = || {
        wizard
            .get_personal()
            .iter()
            .find(|s| s.key == "search")
            .unwrap()
            .cards
    };
    assert_eq!(
        ids(search()),
        ["glint-index", "smooth-search", "rust-search"]
    );
    for _ in 0..13 {
        h.key(Key::Tab);
    }
    h.key(Key::Space);
    assert!(!card(search(), "smooth-search").checked);
    assert!(card(search(), "rust-search").checked);
    h.key(Key::Tab);
    h.key(Key::Space);
    assert!(!card(search(), "rust-search").checked);
    assert!(!card(search(), "smooth-search").checked);
}
