use std::collections::BTreeSet;
use std::path::PathBuf;

use winosrust_core::assoc::assoc_xml;
use winosrust_core::catalog::{Action, Catalog, FileMode, Hardware, Hive};
use winosrust_core::config::{Roots, block, expand, json_merge};
use winosrust_core::plan::{Plan, Process, StepAction};
use winosrust_core::rules::{Env, Prompt, Resolution, Selection, Themes, resolve};

fn roots() -> Roots {
    Roots {
        appdata: PathBuf::from("/u/roaming"),
        local_appdata: PathBuf::from("/u/local"),
        profile: PathBuf::from("/u"),
        documents: PathBuf::from("/u/OneDrive/Documentos"),
    }
}

#[test]
fn expand_maps_each_root_and_rejects_anything_else() {
    let r = roots();
    for (path, expected) in [
        (
            r"%APPDATA%\Zed\settings.json",
            "/u/roaming/Zed/settings.json",
        ),
        (
            r"%LOCALAPPDATA%\rio\config.toml",
            "/u/local/rio/config.toml",
        ),
        (r"%USERPROFILE%\.wezterm.lua", "/u/.wezterm.lua"),
        (
            r"%DOCUMENTS%\PowerShell\Microsoft.PowerShell_profile.ps1",
            "/u/OneDrive/Documentos/PowerShell/Microsoft.PowerShell_profile.ps1",
        ),
    ] {
        assert_eq!(expand(path, &r), Some(PathBuf::from(expected)), "{path}");
    }
    for bad in [
        r"C:\Windows\win.ini",
        r"%APPDATA%",
        r"%APPDATA%\",
        r"%APPDATA%settings.json",
        r"%TEMP%\x",
        r"%appdata%\x",
        r"%APPDATA%\..\x",
        r"%APPDATA%\a\..\..\x",
        r"%APPDATA%\a\.\x",
        r"%APPDATA%\a\\x",
        r"%APPDATA%\a/../x",
        r"%APPDATA%\a:stream",
        r"%APPDATA%\%LOCALAPPDATA%\x",
        r"%APPDATA%\C:\x",
        "%APPDATA%\\a\u{0}b",
    ] {
        assert_eq!(expand(bad, &r), None, "{bad}");
    }
}

const START: &str = "# >>> winosrust:oh-my-posh >>>";
const END: &str = "# <<< winosrust:oh-my-posh <<<";

#[test]
fn block_appends_once_and_is_idempotent() {
    let body = "oh-my-posh init pwsh | Invoke-Expression";
    let first = block("", "oh-my-posh", body).expect("empty file");
    assert_eq!(first, format!("{START}\r\n{body}\r\n{END}\r\n"));
    assert_eq!(block(&first, "oh-my-posh", body), Some(first.clone()));

    let mine = "Set-Alias ll Get-ChildItem\r\n$env:EDITOR = 'zed'";
    let once = block(mine, "oh-my-posh", body).expect("user profile");
    assert!(once.starts_with("Set-Alias ll Get-ChildItem\r\n$env:EDITOR = 'zed'\r\n"));
    assert!(once.ends_with(&format!("{END}\r\n")));
    assert_eq!(block(&once, "oh-my-posh", body), Some(once.clone()));
    assert_eq!(once.matches(START).count(), 1);
}

#[test]
fn block_replaces_only_its_own_lines() {
    let before = format!(
        "Import-Module posh-git\n{START}\nold line\nanother\n{END}\nSet-Alias g git\n# >>> winosrust:fastfetch >>>\nfastfetch\n# <<< winosrust:fastfetch <<<\n"
    );
    let after = block(&before, "oh-my-posh", "new line").expect("well formed");
    assert_eq!(
        after,
        format!(
            "Import-Module posh-git\n{START}\r\nnew line\r\n{END}\r\nSet-Alias g git\n# >>> winosrust:fastfetch >>>\nfastfetch\n# <<< winosrust:fastfetch <<<\n"
        )
    );
    assert_eq!(block(&after, "oh-my-posh", "new line"), Some(after.clone()));
    let multi = block(&after, "oh-my-posh", "a\nb\r\nc").expect("again");
    assert!(multi.contains(&format!("{START}\r\na\r\nb\r\nc\r\n{END}\r\n")));
    assert!(multi.starts_with("Import-Module posh-git\n"));
    assert!(multi.ends_with("fastfetch\n# <<< winosrust:fastfetch <<<\n"));
}

#[test]
fn block_refuses_broken_markers() {
    for broken in [
        format!("{START}\nhalf"),
        format!("{END}\n{START}\n"),
        format!("{START}\n{END}\n{START}\n{END}\n"),
        format!("{START}\n{START}\n{END}\n"),
        format!("x\n{END}\n"),
    ] {
        assert_eq!(block(&broken, "oh-my-posh", "x"), None, "{broken:?}");
    }
    assert!(block(&format!("  {START}  \nx\n{END}\n"), "oh-my-posh", "y").is_some());
}

#[test]
fn json_merge_keeps_what_it_does_not_touch() {
    let patch = r#"{"telemetry":{"diagnostics":false,"metrics":false}}"#;
    let fresh = json_merge(None, patch).expect("missing file");
    let value: serde_json::Value = serde_json::from_str(&fresh).expect("json");
    assert_eq!(
        value,
        serde_json::from_str::<serde_json::Value>(patch).unwrap()
    );
    assert_eq!(json_merge(Some(&fresh), patch), Some(fresh.clone()));

    let user = r#"{"theme":"One Dark","telemetry":{"metrics":true,"other":1},"vim_mode":true}"#;
    let merged = json_merge(Some(user), patch).expect("object");
    let value: serde_json::Value = serde_json::from_str(&merged).expect("json");
    assert_eq!(
        value,
        serde_json::json!({
            "theme": "One Dark",
            "telemetry": {"metrics": false, "other": 1, "diagnostics": false},
            "vim_mode": true
        })
    );
    assert_eq!(json_merge(Some(&merged), patch), Some(merged.clone()));

    assert_eq!(json_merge(Some(r#"{"telemetry":true}"#), patch), None);

    assert!(json_merge(Some(""), patch).is_some());
    assert!(json_merge(Some("\u{feff}{}"), patch).is_some());
    for unreadable in [
        "// Zed settings\n{}",
        "[1, 2]",
        "{\"a\": 1,}",
        "not json",
        "\"text\"",
    ] {
        assert_eq!(json_merge(Some(unreadable), patch), None, "{unreadable}");
    }
    assert_eq!(json_merge(None, "[1]"), None);
}

#[test]
fn json_merge_never_replaces_a_value_of_another_type_with_an_object() {
    let patch = r#"{"profiles":{"defaults":{"font":{"face":"CaskaydiaMono NF"}}}}"#;
    let legacy = r#"{"profiles":[{"name":"PowerShell"}]}"#;
    assert_eq!(json_merge(Some(legacy), patch), None);
    assert_eq!(json_merge(Some(r#"{"profiles":"x"}"#), patch), None);
    assert_eq!(
        json_merge(Some(r#"{"profiles":{"defaults":[]}}"#), patch),
        None
    );
    assert!(json_merge(Some(r#"{"profiles":{"list":[]}}"#), patch).is_some());
}

fn plan_for(ids: &[&str], themes: Themes) -> Plan {
    let sel = Selection {
        picked: ids.iter().map(|id| id.to_string()).collect(),
        themes,
        ..Selection::default()
    };
    let env = Env {
        vendors: BTreeSet::from([Hardware::Nvidia]),
        ..Env::default()
    };
    match resolve(&Catalog::embedded(), &sel, &env) {
        Ok(Resolution::Plan(plan)) => plan,
        other => panic!("expected a plan, got {other:?}"),
    }
}

fn config_of<'p>(plan: &'p Plan, id: &str) -> (&'p [Action], Process, &'p [String]) {
    let step = plan
        .steps
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no {id} in {:?}", plan.steps));
    match &step.action {
        StepAction::Config { actions, .. } => (actions, step.process, &step.deps),
        other => panic!("{id} is {other:?}"),
    }
}

fn blocks(actions: &[Action]) -> Vec<(&str, &str)> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::File {
                path,
                mode: FileMode::Block,
                text,
                ..
            } => Some((path.as_str(), text.as_str())),
            _ => None,
        })
        .collect()
}

const PROFILE_5: &str = r"%DOCUMENTS%\WindowsPowerShell\Microsoft.PowerShell_profile.ps1";
const PROFILE_7: &str = r"%DOCUMENTS%\PowerShell\Microsoft.PowerShell_profile.ps1";

fn policy(actions: &[Action]) -> bool {
    actions.iter().any(|a| {
        matches!(a, Action::Registry { hive: Hive::Hkcu, key, name, value, overwrite, .. }
            if key == r"Software\Microsoft\PowerShell\1\ShellIds\Microsoft.PowerShell"
                && name == "ExecutionPolicy" && value == "RemoteSigned"
                && overwrite == &["Undefined".to_owned(), "Restricted".to_owned()])
    })
}

const NOT_ADMIN: &str = "if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {";

#[test]
fn the_chosen_prompt_and_fastfetch_preset_go_into_both_profiles() {
    let plan = plan_for(
        &["oh-my-posh", "fastfetch"],
        Themes {
            prompt: Some(Prompt::Omp("catppuccin_mocha".into())),
            fastfetch: Some("examples/13".into()),
        },
    );
    let (actions, process, deps) = config_of(&plan, "post:oh-my-posh");
    assert_eq!(process, Process::User);
    assert_eq!(deps, ["install:oh-my-posh".to_owned()]);
    assert!(policy(actions));
    let omp = blocks(actions);
    assert_eq!(
        omp.iter().map(|(p, _)| *p).collect::<Vec<_>>(),
        [PROFILE_5, PROFILE_7]
    );
    for (_, text) in &omp {
        assert!(text.starts_with(NOT_ADMIN), "{text}");
        assert!(text.ends_with("\n}"), "{text}");
        assert!(text.contains("oh-my-posh init pwsh"), "{text}");
        assert!(text.contains("catppuccin_mocha.omp.json"), "{text}");
    }
    let (actions, _, deps) = config_of(&plan, "post:fastfetch");
    assert_eq!(deps, ["install:fastfetch".to_owned()]);
    assert!(policy(actions));
    for (_, text) in blocks(actions) {
        assert_eq!(
            text,
            format!("{NOT_ADMIN}\nfastfetch --config examples/13\n}}")
        );
    }
}

#[test]
fn starship_gets_its_preset_without_overwriting_a_config() {
    let plan = plan_for(
        &["starship"],
        Themes {
            prompt: Some(Prompt::Starship("tokyo-night".into())),
            fastfetch: None,
        },
    );
    let (actions, _, _) = config_of(&plan, "post:starship");
    let found = blocks(actions);
    assert_eq!(found.len(), 2);
    for (_, text) in found {
        assert!(text.contains("starship preset tokyo-night -o"), "{text}");
        assert!(text.contains("Test-Path"), "{text}");
        assert!(text.contains("starship init powershell"), "{text}");
    }
    assert!(!plan.steps.iter().any(|s| s.id == "post:fastfetch"));
}

#[test]
fn no_theme_means_no_profile_change() {
    let plan = plan_for(&["oh-my-posh", "fastfetch"], Themes::default());
    assert!(
        !plan
            .steps
            .iter()
            .any(|s| s.id == "post:oh-my-posh" || s.id == "post:fastfetch")
    );
    let wrong = plan_for(
        &["oh-my-posh"],
        Themes {
            prompt: Some(Prompt::Starship("tokyo-night".into())),
            fastfetch: Some("examples/13".into()),
        },
    );
    assert!(
        !wrong
            .steps
            .iter()
            .any(|s| s.id == "post:oh-my-posh" || s.id == "post:fastfetch")
    );
}

#[test]
fn script_installers_run_in_the_user_process() {
    let plan = plan_for(&["hermes", "openclaw"], Themes::default());
    for id in ["install:hermes", "install:openclaw"] {
        let step = plan.steps.iter().find(|s| s.id == id).expect(id);
        assert_eq!(step.process, Process::User, "{id}");
    }
}

#[test]
fn terminals_get_the_nerd_font_when_it_is_installed() {
    let plan = plan_for(&["alacritty", "oh-my-posh"], Themes::default());
    let (actions, process, deps) = config_of(&plan, "post:alacritty");
    assert_eq!(process, Process::User);
    assert!(deps.contains(&"install:cascadia-mono-nf".to_owned()));
    assert!(actions.iter().any(|a| matches!(a,
        Action::File { mode: FileMode::CreateIfMissing, text, .. } if text.contains("Cascadia Mono NF"))));
    let plain = plan_for(&["alacritty"], Themes::default());
    assert!(!plain.steps.iter().any(|s| s.id == "post:alacritty"));
}

#[test]
fn association_xml_has_one_entry_per_extension_with_the_owner_progid() {
    let mut cat = Catalog::embedded();
    let paperbat = cat
        .apps
        .iter_mut()
        .find(|a| a.id == "paperbat")
        .expect("paperbat");
    paperbat
        .assoc
        .insert(".pdf".into(), "Paperbat.Document".into());
    let brave = cat
        .apps
        .iter_mut()
        .find(|a| a.id == "brave")
        .expect("brave");
    brave.assoc.insert("http".into(), "BraveHTML".into());
    brave.assoc.insert(".html".into(), "Brave<&\"HTML".into());
    let plan = vec![
        ("http".to_owned(), "brave".to_owned()),
        ("https".to_owned(), "brave".to_owned()),
        (".html".to_owned(), "brave".to_owned()),
        (".pdf".to_owned(), "paperbat".to_owned()),
    ];
    let (xml, manual) = assoc_xml(&cat, &plan);
    assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
    assert_eq!(xml.matches("<Association ").count(), 3, "{xml}");
    assert!(xml.contains(
        r#"<Association Identifier=".pdf" ProgId="Paperbat.Document" ApplicationName="Paperbat" />"#
    ));
    assert!(xml.contains(r#"Identifier="http" ProgId="BraveHTML""#));
    assert!(xml.contains(r#"ProgId="Brave&lt;&amp;&quot;HTML""#));
    assert!(!xml.contains("Identifier=\"https\""));
    assert_eq!(manual.len(), 1);
    assert!(
        manual[0].contains("https") && manual[0].contains("Brave"),
        "{manual:?}"
    );
    assert!(manual[0].contains("Aplicaciones predeterminadas"));

    let (_, all_manual) = assoc_xml(&Catalog::embedded(), &plan);
    assert_eq!(all_manual.len(), plan.len());
}

#[test]
fn per_user_installers_run_in_the_user_process() {
    let plan = plan_for(&["rustyrar", "norbanner", "tinycorder"], Themes::default());
    let process = |id: &str| plan.steps.iter().find(|s| s.id == id).expect(id).process;
    assert_eq!(process("install:rustyrar"), Process::User);
    assert_eq!(process("install:norbanner"), Process::User);
    assert_eq!(process("install:tinycorder"), Process::Worker);
    let cat = winosrust_core::catalog::Catalog::embedded();
    for (id, key) in [("rustyrar", "RustyRAR"), ("norbanner", "Norbanner")] {
        let app = cat.apps.iter().find(|a| a.id == id).expect(id);
        assert_eq!(
            app.check.as_ref().map(|c| c.uninstall.as_str()),
            Some(key),
            "{id}"
        );
    }
}
