mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use slint::language::ColorScheme;
use slint::platform::Key;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use winosrust_app::choices::Choices;
use winosrust_app::sys::fake;
use winosrust_app::ui::{self, Options};
use winosrust_app::{AppWindow, Outcome, Palette, StepState, Wizard};
use winosrust_core::catalog::Catalog;
use winosrust_core::rules::{Prompt, Themes};

use common::*;

fn preview(h: &Harness) -> AppWindow {
    let app = h.open_past_splash(quiet());
    app.global::<Wizard>().invoke_go_to(ui::PREVIEW);
    h.render();
    app
}

fn run_out(h: &Harness, wizard: &Wizard) {
    for _ in 0..400 {
        if wizard.get_screen() != ui::PROGRESS {
            break;
        }
        h.advance(ui::TICK);
    }
}

fn state(wizard: &Wizard, id: &str) -> StepState {
    wizard
        .get_steps()
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no step {id}"))
        .state
}

fn title(app: &AppWindow) -> String {
    let wizard = app.global::<Wizard>();
    app.global::<Outcome>()
        .invoke_title(wizard.get_reboot_pending(), wizard.get_fail_count())
        .to_string()
}

fn resume(h: &Harness) -> AppWindow {
    let app = h.open(Options {
        resume: true,
        ..quiet()
    });
    h.advance(ms(50));
    h.advance(ui::SPLASH);
    h.advance(ms(400));
    app
}

fn counter() -> (Rc<Cell<u32>>, Rc<Cell<u32>>) {
    let n = Rc::new(Cell::new(0));
    (n.clone(), n)
}

#[test]
fn preview_shows_the_plan_maps_and_warnings() {
    let h = harness();
    let app = preview(&h);
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_screen(), ui::PREVIEW);
    let phases: Vec<i32> = wizard.get_phases().iter().map(|p| p.number).collect();
    assert_eq!(phases, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    let total: usize = wizard.get_phases().iter().map(|p| p.rows.row_count()).sum();
    assert_eq!(total as i32, wizard.get_plan_total());
    assert!(wizard.get_plan_total() > 30);
    let apps: Vec<String> = wizard
        .get_phases()
        .iter()
        .find(|p| p.number == 6)
        .unwrap()
        .rows
        .iter()
        .map(|r| r.name.to_string())
        .collect();
    assert!(apps.contains(&"Glint".to_owned()), "{apps:?}");

    let win = wizard
        .get_hotkeys()
        .iter()
        .find(|k| k.key == "win")
        .expect("win");
    assert_eq!(win.owner, "Norbanner");
    let task = wizard
        .get_hotkeys()
        .iter()
        .find(|k| k.key == "ctrl-shift-esc")
        .expect("ctrl-shift-esc");
    assert_eq!(task.owner, "Argus");
    assert_eq!(task.other, "rtaskmgr-win32");
    let pdf = wizard
        .get_files()
        .iter()
        .find(|f| f.key == ".pdf")
        .expect(".pdf");
    assert_eq!(pdf.owner, "Paperbat");
    let flags: Vec<String> = wizard
        .get_warnings()
        .iter()
        .map(|w| w.flag.to_string())
        .collect();
    assert!(flags.contains(&"sin-firmar".to_owned()), "{flags:?}");
    assert!(flags.contains(&"joven".to_owned()), "{flags:?}");
    assert!(wizard.get_reboot_ahead());
    assert_eq!(wizard.get_errors().row_count(), 0);
    h.snapshot("s09");

    wizard.set_scroll(-2000.0);
    h.snapshot("s09-bottom");
    wizard.set_scroll(0.0);
    h.resize(MIN_WIDTH, MIN_HEIGHT);
    h.snapshot("s09-min");
    h.resize(WIDTH, HEIGHT);
    app.global::<Palette>().set_color_scheme(ColorScheme::Dark);
    h.snapshot("s09-dark");
    app.global::<Palette>().set_color_scheme(ColorScheme::Light);
}

#[test]
fn errors_block_the_install_button() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_go_to(5);
    wizard.invoke_pick("interface".into(), "smooth".into());
    wizard.invoke_toggled("smooth-search".into());
    wizard.invoke_pick("interface".into(), "norbanner".into());
    wizard.invoke_go_to(ui::PREVIEW);
    h.render();

    let errors: Vec<String> = wizard.get_errors().iter().map(|e| e.to_string()).collect();
    assert_eq!(
        errors,
        ["Búsqueda de Smooth: Solo con Smooth como interfaz."]
    );
    assert!(wizard.get_plan_total() > 0);
    h.snapshot("s09-errors");
    h.key(Key::Return);
    assert_eq!(wizard.get_screen(), ui::PREVIEW);
    h.click(921.0, 652.0);
    assert_eq!(wizard.get_screen(), ui::PREVIEW);
    wizard.invoke_install();
    assert_eq!(wizard.get_screen(), ui::PREVIEW);

    wizard.invoke_go_to(5);
    wizard.invoke_toggled("smooth-search".into());
    wizard.invoke_go_to(ui::PREVIEW);
    h.render();
    assert_eq!(wizard.get_errors().row_count(), 0);
    h.click(921.0, 652.0);
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
}

#[test]
fn install_runs_fake_events_into_the_summary() {
    let h = harness();
    let app = preview(&h);
    let wizard = app.global::<Wizard>();
    let total = wizard.get_plan_total();
    h.click(921.0, 652.0);
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
    assert_eq!(wizard.get_steps().row_count() as i32, total);
    assert_eq!(wizard.get_done(), 0);
    assert!(
        wizard
            .get_steps()
            .iter()
            .all(|s| s.state == StepState::Pending)
    );
    wizard.invoke_back();
    assert_eq!(wizard.get_screen(), ui::PROGRESS);

    for _ in 0..17 {
        h.advance(ui::TICK);
    }
    assert!(wizard.get_done() > 5 && wizard.get_done() < total);
    assert_eq!(wizard.get_current().state, StepState::Started);
    assert!(wizard.get_tail().row_count() > 0);
    assert_eq!(state(&wizard, "drivers"), StepState::RebootNeeded);
    assert_eq!(state(&wizard, "install:git"), StepState::AlreadyDone);
    h.snapshot("s10");
    h.resize(MIN_WIDTH, MIN_HEIGHT);
    h.snapshot("s10-min");
    h.resize(WIDTH, HEIGHT);
    app.global::<Palette>().set_color_scheme(ColorScheme::Dark);
    h.snapshot("s10-dark");
    app.global::<Palette>().set_color_scheme(ColorScheme::Light);

    run_out(&h, &wizard);
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    assert!(wizard.get_reboot_pending());
    let held: Vec<i32> = wizard.get_pending().iter().map(|p| p.number).collect();
    assert_eq!(held, [7, 8, 9]);
    let waiting = wizard
        .get_steps()
        .iter()
        .filter(|s| s.state == StepState::Pending)
        .count() as i32;
    assert!(waiting > 0);
    assert!(
        wizard
            .get_steps()
            .iter()
            .filter(|s| s.state == StepState::Pending)
            .all(|s| s.phase >= 7)
    );
    assert_eq!(wizard.get_done(), total - waiting);
    assert_eq!(title(&app), "Casi listo: falta reiniciar");
    assert_eq!(state(&wizard, "install:tinycorder"), StepState::Failed);
    let skipped: Vec<String> = wizard
        .get_steps()
        .iter()
        .filter(|s| s.state == StepState::Skipped)
        .map(|s| s.id.to_string())
        .collect();
    assert!(wizard.get_skip_count() >= 1);
    assert!(
        skipped.iter().all(|id| id.ends_with(":tinycorder")),
        "{skipped:?}"
    );
    assert_eq!(wizard.get_fail_count(), 1);
    assert_eq!(wizard.get_reboot_count(), 1);
    assert_eq!(
        wizard.get_ok_count()
            + wizard.get_fail_count()
            + wizard.get_skip_count()
            + wizard.get_reboot_count(),
        wizard.get_done()
    );
    wizard.invoke_back();
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    let (reboots, seen) = counter();
    wizard.on_reboot_now(move || seen.set(seen.get() + 1));
    h.render();
    h.click(921.0, 652.0);
    assert_eq!(reboots.get(), 1);
    h.snapshot("s11");
    wizard.set_scroll(-2000.0);
    h.snapshot("s11-bottom");
    wizard.set_scroll(0.0);
    h.resize(MIN_WIDTH, MIN_HEIGHT);
    h.snapshot("s11-min");
    h.resize(WIDTH, HEIGHT);
    app.global::<Palette>().set_color_scheme(ColorScheme::Dark);
    h.snapshot("s11-dark");
    app.global::<Palette>().set_color_scheme(ColorScheme::Light);
}

#[test]
fn the_running_step_moves_unless_motion_is_reduced() {
    let h = harness();
    for (reduce_motion, name) in [(false, "s10-motion"), (true, "s10-still")] {
        let app = h.open_past_splash(Options {
            reduce_motion,
            ..quiet()
        });
        let wizard = app.global::<Wizard>();
        wizard.invoke_go_to(ui::PREVIEW);
        h.render();
        h.click(921.0, 652.0);
        assert_eq!(wizard.get_screen(), ui::PROGRESS);
        for _ in 0..17 {
            h.advance(ui::TICK);
        }
        assert_eq!(wizard.get_current().state, StepState::Started);
        let (_, before) = h.render();
        h.advance(ms(120));
        let (_, after) = h.render();
        assert_eq!(before != after, !reduce_motion, "{name}");
        h.advance(ms(240));
        h.snapshot(name);
        run_out(&h, &wizard);
        assert_eq!(wizard.get_screen(), ui::SUMMARY);
        let (_, before) = h.render();
        h.advance(ms(120));
        let (_, after) = h.render();
        assert!(before == after, "{name} summary");
    }
}

#[test]
fn retry_takes_only_failed_items() {
    let h = harness();
    let app = preview(&h);
    let wizard = app.global::<Wizard>();
    wizard.invoke_install();
    run_out(&h, &wizard);
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    let before: Vec<StepState> = wizard.get_steps().iter().map(|s| s.state).collect();

    wizard.invoke_retry("glint".into());
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    let after: Vec<StepState> = wizard.get_steps().iter().map(|s| s.state).collect();
    assert_eq!(after, before);

    wizard.invoke_retry("tinycorder".into());
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
    assert_eq!(state(&wizard, "install:tinycorder"), StepState::Pending);
    assert_eq!(state(&wizard, "install:glint"), StepState::Ok);
    assert_eq!(state(&wizard, "install:git"), StepState::AlreadyDone);
    assert_eq!(state(&wizard, "drivers"), StepState::RebootNeeded);
    assert!(
        wizard
            .get_steps()
            .iter()
            .all(|s| s.state != StepState::Skipped)
    );
    run_out(&h, &wizard);
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    assert_eq!(state(&wizard, "install:tinycorder"), StepState::Ok);
    assert_eq!(wizard.get_fail_count(), 0);
}

#[test]
fn undo_asks_before_it_runs() {
    let h = harness();
    let app = preview(&h);
    let wizard = app.global::<Wizard>();
    let (undo, seen) = counter();
    wizard.on_undo(move || seen.set(seen.get() + 1));
    wizard.set_undo_lines(ModelRc::new(VecModel::from(vec![SharedString::from(
        "Ajustes de WinUtil: WPFTweaksTele",
    )])));
    wizard.invoke_install();
    run_out(&h, &wizard);
    h.render();

    wizard.set_undo_open(true);
    h.render();
    h.snapshot("s11-undo");
    h.key(Key::Escape);
    assert!(!wizard.get_undo_open());
    assert_eq!(undo.get(), 0);

    wizard.set_undo_open(true);
    h.render();
    h.key(Key::Return);
    assert!(!wizard.get_undo_open());
    assert_eq!(undo.get(), 0);

    wizard.set_undo_open(true);
    h.render();
    h.key(Key::Tab);
    h.key(Key::Tab);
    h.key(Key::Tab);
    h.key(Key::Return);
    assert!(!wizard.get_undo_open());
    assert_eq!(undo.get(), 1);
}

#[test]
fn resume_counts_down_and_continues() {
    let h = harness();
    let app = resume(&h);
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_screen(), ui::RESUME);
    assert_eq!(wizard.get_countdown(), 10);
    assert!(!wizard.get_reboot_pending());
    assert!(!wizard.get_resume_failed());
    let total = wizard.get_steps().row_count() as i32;
    assert!(wizard.get_done() > 0 && wizard.get_done() < total);
    h.snapshot("s10b");
    app.global::<Palette>().set_color_scheme(ColorScheme::Dark);
    h.snapshot("s10b-dark");
    app.global::<Palette>().set_color_scheme(ColorScheme::Light);
    h.resize(MIN_WIDTH, MIN_HEIGHT);
    h.snapshot("s10b-min");
    h.resize(WIDTH, HEIGHT);

    h.advance(Duration::from_secs(1));
    assert_eq!(wizard.get_countdown(), 9);
    for _ in 0..8 {
        h.advance(Duration::from_secs(1));
    }
    assert_eq!(wizard.get_screen(), ui::RESUME);
    assert_eq!(wizard.get_countdown(), 1);
    h.advance(Duration::from_secs(1));
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
    run_out(&h, &wizard);
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    assert!(!wizard.get_reboot_pending());
    assert_eq!(wizard.get_done(), total);
    assert_eq!(wizard.get_fail_count(), 1);
    assert_eq!(wizard.get_reboot_count(), 0);
    assert_eq!(state(&wizard, "drivers"), StepState::Ok);
    assert_eq!(
        wizard.get_ok_count() + wizard.get_fail_count() + wizard.get_skip_count(),
        total
    );
    assert_eq!(title(&app), "Terminado, con fallos");
    assert_eq!(
        app.global::<Outcome>().invoke_subtitle(false, 1),
        "Revisa lo que falló y las tareas a mano."
    );
    h.snapshot("s11-resumed");
}

#[test]
fn resume_continues_now_with_return() {
    let h = harness();
    let app = resume(&h);
    let wizard = app.global::<Wizard>();
    assert_eq!(wizard.get_screen(), ui::RESUME);
    h.key(Key::Return);
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
    h.advance(Duration::from_secs(11));
    assert_eq!(wizard.get_screen(), ui::PROGRESS);
}

#[test]
fn about_opens_from_the_rail_and_closes() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_next();
    h.render();
    h.click(82.0, 657.0);
    assert!(wizard.get_about_open());
    assert_eq!(wizard.get_version(), env!("CARGO_PKG_VERSION"));
    h.snapshot("about");
    h.key(Key::Escape);
    assert!(!wizard.get_about_open());

    wizard.invoke_about();
    assert!(wizard.get_about_open());
    app.global::<Palette>().set_color_scheme(ColorScheme::Dark);
    h.snapshot("about-dark");
    app.global::<Palette>().set_color_scheme(ColorScheme::Light);
    h.resize(MIN_WIDTH, MIN_HEIGHT);
    h.snapshot("about-min");
    h.key(Key::Return);
    assert!(!wizard.get_about_open());
    assert_eq!(wizard.get_screen(), 2);
}

#[test]
fn terminal_theme_picks_reach_the_selection() {
    let h = harness();
    let app = h.open(quiet());
    let wizard = app.global::<Wizard>();
    let cat = Catalog::embedded();
    let mut choices = Choices::new(&app);
    wizard.set_omp_theme(2);
    wizard.set_starship_theme(1);
    wizard.set_fastfetch_theme(3);
    assert_eq!(
        choices.themes(&app),
        Themes {
            prompt: Some(Prompt::Omp(cat.themes.omp[2].id.clone())),
            fastfetch: Some(cat.themes.fastfetch[3].id.clone()),
        }
    );
    assert!(choices.pick("prompt", "starship"));
    choices.refresh(&app);
    assert_eq!(
        choices.themes(&app).prompt,
        Some(Prompt::Starship(cat.themes.starship[1].id.clone()))
    );
    assert!(choices.toggle("fastfetch"));
    assert!(choices.pick("prompt", "prompt-none"));
    choices.refresh(&app);
    assert_eq!(choices.themes(&app), Themes::default());
}

#[test]
fn options_come_from_the_core_command_line() {
    let parse =
        |args: &[&str]| Options::from_args(args.iter().map(|a| std::ffi::OsString::from(*a)));
    assert!(matches!(parse(&[]), Ok(o) if !o.startup && !o.resume));
    assert!(matches!(parse(&["--startup"]), Ok(o) if o.startup && !o.resume));
    assert!(matches!(parse(&["--resume"]), Ok(o) if o.resume && !o.startup));
    assert!(parse(&["--bogus"]).is_err());
    assert!(parse(&["--startup", "--resume"]).is_err());
}

#[test]
fn summary_without_a_reboot_is_all_done() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    for update in fake::updates() {
        wizard.invoke_driver_toggled(update.id.as_str().into());
    }
    wizard.invoke_go_to(ui::PREVIEW);
    let total = wizard.get_plan_total();
    let (reboots, seen) = counter();
    wizard.on_reboot_now(move || seen.set(seen.get() + 1));
    wizard.invoke_install();
    run_out(&h, &wizard);
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    assert!(!wizard.get_reboot_pending());
    assert_eq!(wizard.get_reboot_count(), 0);
    assert_eq!(wizard.get_done(), total);
    assert_eq!(title(&app), "Terminado, con fallos");

    wizard.invoke_retry("tinycorder".into());
    run_out(&h, &wizard);
    assert_eq!(wizard.get_screen(), ui::SUMMARY);
    assert_eq!(wizard.get_fail_count(), 0);
    assert_eq!(title(&app), "Todo listo");
    assert_ne!(
        app.global::<Outcome>().invoke_subtitle(false, 0),
        "Revisa lo que falló y las tareas a mano."
    );
    h.render();
    h.click(921.0, 652.0);
    assert_eq!(reboots.get(), 0);
    h.snapshot("s11-done");
}

#[test]
fn resume_without_a_plan_says_so() {
    let h = harness();
    let app = h.open(Options {
        resume: true,
        ..quiet()
    });
    let wizard = app.global::<Wizard>();
    wizard.invoke_pick("interface".into(), "smooth".into());
    wizard.invoke_toggled("smooth-search".into());
    wizard.invoke_pick("interface".into(), "norbanner".into());
    h.advance(ms(50));
    h.advance(ui::SPLASH);
    h.advance(ms(400));
    assert_eq!(wizard.get_screen(), ui::RESUME);
    assert!(wizard.get_resume_failed());
    h.snapshot("s10b-error");
    h.advance(Duration::from_secs(11));
    assert_eq!(wizard.get_screen(), ui::RESUME);
    let (quits, seen) = counter();
    wizard.on_quit(move || seen.set(seen.get() + 1));
    h.key(Key::Return);
    assert_eq!(wizard.get_screen(), ui::RESUME);
    assert_eq!(quits.get(), 1);
    wizard.invoke_resume_now();
    assert_eq!(wizard.get_screen(), ui::RESUME);
}

#[test]
fn removed_appx_are_named_in_the_preview_and_the_undo_dialog() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_appx_toggled(0);
    wizard.invoke_appx_toggled(3);
    wizard.invoke_go_to(ui::PREVIEW);
    assert_eq!(wizard.get_removed_appx(), "Noticias y Clipchamp");
    wizard.set_scroll(-2000.0);
    h.snapshot("s09-appx");
    wizard.set_scroll(0.0);
    wizard.invoke_install();
    run_out(&h, &wizard);
    wizard.set_undo_open(true);
    h.render();
    h.snapshot("s11-undo-appx");
    assert_eq!(wizard.get_removed_appx(), "Noticias y Clipchamp");
    wizard.set_undo_open(false);
    wizard.invoke_retry("tinycorder".into());
    run_out(&h, &wizard);
    assert_eq!(wizard.get_removed_appx(), "Noticias y Clipchamp");
}

#[test]
fn about_scrolls_with_the_keyboard() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    let lines: Vec<String> = wizard
        .get_notice_lines()
        .iter()
        .map(|l| l.to_string())
        .collect();
    assert!(lines.len() > 1000);
    assert!(
        lines
            .iter()
            .any(|l| l == "Copyright (c) 2022 CT Tech Group LLC")
    );
    wizard.invoke_about();
    h.render();
    assert_eq!(wizard.get_about_scroll(), 0.0);
    h.key(Key::DownArrow);
    let down = wizard.get_about_scroll();
    assert!(down < 0.0, "{down}");
    h.key(Key::PageDown);
    let page = wizard.get_about_scroll();
    assert!(page < down - 100.0, "{page}");
    h.key(Key::UpArrow);
    assert!(wizard.get_about_scroll() > page);
    h.key(Key::End);
    let end = wizard.get_about_scroll();
    assert!(end < -10000.0, "{end}");
    h.key(Key::PageDown);
    assert_eq!(wizard.get_about_scroll(), end);
    h.key(Key::PageUp);
    assert!(wizard.get_about_scroll() > end);
    h.key(Key::Home);
    assert_eq!(wizard.get_about_scroll(), 0.0);
    h.key(Key::UpArrow);
    assert_eq!(wizard.get_about_scroll(), 0.0);
    assert!(wizard.get_about_open());
}

#[test]
fn closing_a_dialog_gives_focus_back_to_its_opener() {
    let h = harness();
    let app = h.open_past_splash(quiet());
    let wizard = app.global::<Wizard>();
    wizard.invoke_next();
    h.render();
    h.click(82.0, 657.0);
    assert!(wizard.get_about_open());
    h.render();
    h.key(Key::Escape);
    assert!(!wizard.get_about_open());
    h.render();
    h.key(Key::Return);
    assert!(wizard.get_about_open());
    assert_eq!(wizard.get_screen(), 2);
    h.key(Key::Escape);

    wizard.invoke_go_to(ui::PREVIEW);
    wizard.invoke_install();
    run_out(&h, &wizard);
    h.render();
    wizard.set_undo_open(true);
    h.render();
    h.key(Key::Escape);
    assert!(!wizard.get_undo_open());
    h.render();
    h.key(Key::Return);
    assert!(wizard.get_undo_open());
}
