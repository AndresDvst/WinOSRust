use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot};
use winosrust_core::catalog::{Catalog, Hive, RegType, Source};
use winosrust_core::config::Roots;
use winosrust_core::fetch::{Sha256, hex};
use winosrust_core::plan::{Plan, Process, Step, StepAction};
use winosrust_core::rules::{Env, Prompt, Resolution, Selection, Themes, resolve};
use winosrust_core::run::StepStatus;
use winosrust_core::state::{UndoEntry, backup_name};
use winosrust_worker::config::{Settings, UserDirs};
use winosrust_worker::exec::{Attempt, Executor, Outcome};
use winosrust_worker::installers::MISMATCH;
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::system::{INSTALL_TIMEOUT, System};
use winosrust_worker::user::display_icons;

#[derive(Clone, Default)]
struct Reg {
    values: Arc<Mutex<BTreeMap<String, String>>>,
    keys: Arc<Mutex<BTreeSet<String>>>,
    broken: Arc<Mutex<BTreeSet<String>>>,
    broadcasts: Arc<AtomicUsize>,
}

fn reg_key(hive: Hive, key: &str, name: &str) -> String {
    format!("{hive:?}\\{key}\\{name}").to_ascii_lowercase()
}

impl Reg {
    fn get(&self, hive: Hive, key: &str, name: &str) -> Option<String> {
        self.values
            .lock()
            .unwrap()
            .get(&reg_key(hive, key, name))
            .cloned()
    }

    fn set(&self, hive: Hive, key: &str, name: &str, value: &str) {
        self.keys.lock().unwrap().insert(format!("{hive:?}\\{key}"));
        self.values
            .lock()
            .unwrap()
            .insert(reg_key(hive, key, name), value.to_owned());
    }
}

impl Settings for Reg {
    fn read(&self, hive: Hive, key: &str, name: &str) -> io::Result<Option<String>> {
        if self
            .broken
            .lock()
            .unwrap()
            .contains(&reg_key(hive, key, name))
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "REG_BINARY"));
        }
        Ok(self.get(hive, key, name))
    }

    fn write(
        &mut self,
        hive: Hive,
        key: &str,
        name: &str,
        _kind: RegType,
        value: &str,
    ) -> io::Result<()> {
        self.set(hive, key, name, value);
        Ok(())
    }

    fn subkeys(&self, hive: Hive, key: &str) -> io::Result<Vec<String>> {
        let prefix = format!("{hive:?}\\{key}\\").to_ascii_lowercase();
        Ok(self
            .keys
            .lock()
            .unwrap()
            .iter()
            .filter(|k| k.to_ascii_lowercase().starts_with(&prefix))
            .map(|k| k[prefix.len()..].to_owned())
            .filter(|sub| !sub.contains('\\'))
            .collect())
    }

    fn env_changed(&mut self) {
        self.broadcasts.fetch_add(1, Ordering::Relaxed);
    }

    fn delete(&mut self, _: Hive, _: &str, _: &str) -> io::Result<()> {
        Err(io::Error::other("not used"))
    }
}

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

#[derive(Default)]
struct Fake {
    seen: Vec<(Cmd, Duration)>,
    body: Vec<u8>,
    redirect: Option<String>,
    installer_code: i32,
    installer_leaves_scoop: bool,
    scoop_works: bool,
    registers: Option<(Reg, &'static str, &'static str)>,
}

fn ok(code: i32) -> io::Result<CmdResult> {
    Ok(CmdResult {
        code: Some(code),
        tail: vec![format!("exit {code}")],
        timed_out: false,
    })
}

fn arg(cmd: &Cmd, flag: &str) -> PathBuf {
    let at = cmd.args.iter().position(|a| a == flag).expect(flag);
    PathBuf::from(&cmd.args[at + 1])
}

fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn script_of(cmd: &Cmd) -> String {
    cmd.args
        .iter()
        .position(|a| a == "-File")
        .map(|at| file_name(&cmd.args[at + 1]))
        .unwrap_or_default()
}

impl Runner for Fake {
    fn run(&mut self, cmd: &Cmd, timeout: Duration) -> io::Result<CmdResult> {
        self.seen.push((cmd.clone(), timeout));
        match file_name(&cmd.program).as_str() {
            "curl.exe" => {
                let (code, location) = match self.redirect.take() {
                    Some(to) => (302, format!("Location: {to}\r\n")),
                    None => (200, String::new()),
                };
                fs::write(arg(cmd, "--output"), &self.body)?;
                fs::write(
                    arg(cmd, "--dump-header"),
                    format!("HTTP/1.1 {code} X\r\n{location}\r\n"),
                )?;
                ok(0)
            }
            "powershell.exe" => match script_of(cmd).as_str() {
                "scoop-install.ps1" => {
                    if self.installer_leaves_scoop {
                        let shims = arg(cmd, "-ScoopDir").join("shims");
                        fs::create_dir_all(&shims)?;
                        fs::write(shims.join("scoop.ps1"), b"shim")?;
                    }
                    ok(self.installer_code)
                }
                "scoop.ps1" => {
                    let shim = arg(cmd, "-Scoop");
                    let root = shim.parent().and_then(Path::parent).expect("root");
                    let at = cmd.args.iter().position(|a| a == "-Scoop").expect("-Scoop");
                    let rest = &cmd.args[at + 2..];
                    if self.scoop_works {
                        match rest {
                            [verb, add, bucket] if verb == "bucket" && add == "add" => {
                                fs::create_dir_all(root.join("buckets").join(bucket))?;
                            }
                            [verb, full] if verb == "install" => {
                                let name = full.rsplit('/').next().expect("name");
                                let current = root.join("apps").join(name).join("current");
                                fs::create_dir_all(&current)?;
                                fs::write(current.join("install.json"), b"{}")?;
                            }
                            _ => {}
                        }
                    }
                    ok(0)
                }
                _ => ok(self.installer_code),
            },
            other if other.ends_with(".exe") && cmd.program.contains("downloads") => {
                if let Some((reg, key, display)) = &self.registers {
                    let at = format!(r"{UNINSTALL}\{key}");
                    reg.set(Hive::Hkcu, &at, "DisplayName", display);
                    reg.set(
                        Hive::Hkcu,
                        &at,
                        "UninstallString",
                        r#""C:\u\uninstall.exe""#,
                    );
                    reg.set(
                        Hive::Hkcu,
                        &at,
                        "QuietUninstallString",
                        r#""C:\u\uninstall.exe" /S"#,
                    );
                }
                ok(self.installer_code)
            }
            other => panic!("unexpected program {other}"),
        }
    }
}

struct User {
    sys: System<Fake>,
    reg: Reg,
    roots: Roots,
    home: PathBuf,
    base: PathBuf,
}

fn tmp(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("user-steps")
        .join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("tmp");
    dir
}

fn sha(bytes: &[u8]) -> String {
    let mut sha = Sha256::default();
    sha.update(bytes);
    hex(&sha.finish())
}

fn user(tag: &str) -> User {
    let base = tmp(tag);
    let roots = Roots {
        appdata: base.join("roaming"),
        local_appdata: base.join("local"),
        profile: base.join("home"),
        documents: base.join("docs"),
    };
    let home = roots.local_appdata.join("WinOSRust");
    let mut sys = System::new(
        Catalog::embedded(),
        None,
        SystemRoot::new(r"C:\Windows").expect("root"),
        Fake::default(),
        home.clone(),
    );
    let reg = Reg::default();
    sys.settings = Some(Box::new(reg.clone()));
    sys.user = Some(UserDirs {
        roots: roots.clone(),
        elevated: false,
    });
    User {
        sys,
        reg,
        roots,
        home,
        base,
    }
}

fn plan_for(ids: &[&str], themes: Themes) -> Plan {
    let sel = Selection {
        picked: ids.iter().map(|id| id.to_string()).collect(),
        themes,
        ..Selection::default()
    };
    match resolve(&Catalog::embedded(), &sel, &Env::default()) {
        Ok(Resolution::Plan(plan)) => plan,
        other => panic!("expected a plan, got {other:?}"),
    }
}

fn step_of(plan: &Plan, id: &str) -> Step {
    plan.steps
        .iter()
        .find(|s| s.id == id)
        .cloned()
        .unwrap_or_else(|| panic!("no {id} in {:?}", plan.steps))
}

impl User {
    fn attempt(&self, step: &str) -> Attempt {
        Attempt::new(self.base.join("attempts"), step)
    }

    fn run(&mut self, step: &Step) -> Outcome {
        let attempt = self.attempt(&step.id);
        self.sys.run("r1", step, &attempt)
    }

    fn scripts(&self) -> Vec<String> {
        self.sys
            .runner
            .seen
            .iter()
            .map(|(c, _)| script_of(c))
            .collect()
    }

    fn programs(&self) -> Vec<String> {
        self.sys
            .runner
            .seen
            .iter()
            .map(|(c, _)| file_name(&c.program))
            .collect()
    }

    fn scoop_root(&self) -> PathBuf {
        self.roots.profile.join("scoop")
    }

    fn with_scoop(&self) {
        let shims = self.scoop_root().join("shims");
        fs::create_dir_all(&shims).expect("shims");
        fs::write(shims.join("scoop.ps1"), b"shim").expect("shim");
    }

    fn pin_bootstrap(&mut self, body: &[u8]) {
        self.sys.runner.body = body.to_vec();
        self.sys.catalog.bootstrap.scoop.sha256 = sha(body);
    }

    fn pin_script(&mut self, id: &str, body: &[u8]) {
        self.sys.runner.body = body.to_vec();
        let app = self
            .sys
            .catalog
            .apps
            .iter_mut()
            .find(|a| a.id == id)
            .expect("app");
        if let Some(Source::Script { sha256, .. }) = &mut app.source {
            *sha256 = sha(body);
        }
    }
}

const ENV: &str = "Environment";

#[test]
fn an_env_value_is_written_to_the_user_environment_and_announced() {
    let mut u = user("env");
    let step = step_of(&plan_for(&["hyperbox"], Themes::default()), "post:hyperbox");
    let out = u.run(&step);
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(
        u.reg.get(Hive::Hkcu, ENV, "HYPERBOX_NO_ANALYTICS"),
        Some("1".to_owned())
    );
    assert_eq!(u.reg.broadcasts.load(Ordering::Relaxed), 1);
    assert_eq!(
        out.undo,
        vec![UndoEntry::Registry {
            run: "r1".into(),
            step: "post:hyperbox".into(),
            hive: Hive::Hkcu,
            key: ENV.into(),
            name: "HYPERBOX_NO_ANALYTICS".into(),
            value_type: RegType::Sz,
            before: None,
            after: Some("1".into()),
            owner: "hyperbox".into(),
            target: None,
        }]
    );
    let again = u.run(&step);
    assert_eq!(again.status, StepStatus::AlreadyDone);
    assert!(again.undo.is_empty());
    assert_eq!(u.reg.broadcasts.load(Ordering::Relaxed), 1);
    assert!(u.sys.runner.seen.is_empty());
}

#[test]
fn a_registry_value_keeps_its_previous_value_and_its_target() {
    let mut u = user("reg");
    u.reg
        .set(Hive::Hkcu, r"Software\rs-shell", "NativeDesktop", "0");
    let plan = plan_for(
        &["frame-rust", "topbar", "rust-explorer"],
        Themes::default(),
    );
    let out = u.run(&step_of(&plan, "post:frame-rust"));
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(
        u.reg.get(Hive::Hkcu, r"Software\rs-shell", "NativeDesktop"),
        Some("1".to_owned())
    );
    assert!(matches!(
        &out.undo[..],
        [UndoEntry::Registry { before: Some(b), after: Some(a), owner, target: Some(t), value_type: RegType::Dword, .. }]
            if b == "0" && a == "1" && owner == "frame-rust" && t == "rust-explorer"
    ));
}

#[test]
fn json_merge_creates_or_merges_and_hands_back_what_it_cannot_read() {
    let mut u = user("zed");
    let step = step_of(&plan_for(&["zed"], Themes::default()), "post:zed");
    let settings = u.roots.appdata.join("Zed").join("settings.json");
    let out = u.run(&step);
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    let written: serde_json::Value =
        serde_json::from_slice(&fs::read(&settings).expect("created")).expect("json");
    assert_eq!(
        written,
        serde_json::json!({"telemetry": {"diagnostics": false, "metrics": false}})
    );
    assert!(
        matches!(&out.undo[..], [UndoEntry::File { before: None, path, owner, .. }]
        if path == r"%APPDATA%\Zed\settings.json" && owner == "zed")
    );
    let now = sha(&fs::read(&settings).expect("settings"));
    assert!(
        matches!(&out.undo[..], [UndoEntry::File { written: Some(w), .. }] if *w == now),
        "{:?}",
        out.undo
    );
    assert_eq!(u.run(&step).status, StepStatus::AlreadyDone);

    let mine = "{\"theme\": \"One Dark\", \"telemetry\": {\"metrics\": true}}";
    fs::write(&settings, mine).expect("user settings");
    let out = u.run(&step);
    assert_eq!(out.status, StepStatus::Ok);
    let merged: serde_json::Value =
        serde_json::from_slice(&fs::read(&settings).expect("merged")).expect("json");
    assert_eq!(merged["theme"], "One Dark");
    assert_eq!(merged["telemetry"]["metrics"], false);
    let [saved] = &out.undo[..] else {
        panic!("{:?}", out.undo);
    };
    assert_eq!(u.backup(saved).as_deref(), Some(mine.as_bytes()));
    let json = serde_json::to_string(&out.undo).expect("json");
    assert!(!json.contains("One Dark"), "{json}");

    let commented = "// Zed settings\n{\n  \"theme\": \"One Dark\"\n}\n";
    fs::write(&settings, commented).expect("commented");
    let out = u.run(&step);
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
    assert_eq!(fs::read_to_string(&settings).expect("kept"), commented);
    let text = out.tail.join("\n");
    assert!(text.contains(r"%APPDATA%\Zed\settings.json"), "{text}");
    assert!(text.contains("a mano"), "{text}");
    assert!(text.contains("\"metrics\":false"), "{text}");
}

fn omp_plan() -> Plan {
    plan_for(
        &["oh-my-posh", "fastfetch"],
        Themes {
            prompt: Some(Prompt::Omp("catppuccin_mocha".into())),
            fastfetch: Some("examples/13".into()),
        },
    )
}

#[test]
fn the_profile_block_lands_in_both_profiles_and_keeps_the_user_lines() {
    let mut u = user("profile");
    let five = u
        .roots
        .documents
        .join("WindowsPowerShell")
        .join("Microsoft.PowerShell_profile.ps1");
    let seven = u
        .roots
        .documents
        .join("PowerShell")
        .join("Microsoft.PowerShell_profile.ps1");
    fs::create_dir_all(seven.parent().unwrap()).expect("dir");
    fs::write(&seven, "Set-Alias ll Get-ChildItem\r\n").expect("user profile");
    let plan = omp_plan();
    let omp = step_of(&plan, "post:oh-my-posh");
    let out = u.run(&omp);
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    let five_text = fs::read_to_string(&five).expect("5.1 profile");
    let seven_text = fs::read_to_string(&seven).expect("7 profile");
    assert!(five_text.contains("catppuccin_mocha.omp.json"));
    assert!(seven_text.starts_with("Set-Alias ll Get-ChildItem\r\n# >>> winosrust:oh-my-posh >>>"));
    assert_eq!(
        u.reg.get(
            Hive::Hkcu,
            r"Software\Microsoft\PowerShell\1\ShellIds\Microsoft.PowerShell",
            "ExecutionPolicy"
        ),
        Some("RemoteSigned".to_owned())
    );
    let befores: Vec<Option<Vec<u8>>> = out
        .undo
        .iter()
        .filter_map(|e| match e {
            UndoEntry::File { .. } => Some(u.backup(e)),
            _ => None,
        })
        .collect();
    assert_eq!(
        befores,
        [None, Some(b"Set-Alias ll Get-ChildItem\r\n".to_vec())]
    );

    let fastfetch = u.run(&step_of(&plan, "post:fastfetch"));
    assert_eq!(fastfetch.status, StepStatus::Ok, "{:?}", fastfetch.tail);
    let both = fs::read_to_string(&seven).expect("7 profile");
    assert!(both.contains("catppuccin_mocha"));
    assert!(both.contains("fastfetch --config examples/13"));

    assert_eq!(u.run(&omp).status, StepStatus::AlreadyDone);
    assert_eq!(fs::read_to_string(&seven).expect("same"), both);
    assert!(u.sys.runner.seen.is_empty());
}

#[test]
fn a_utf16_profile_stays_utf16() {
    let mut u = user("utf16");
    let five = u
        .roots
        .documents
        .join("WindowsPowerShell")
        .join("Microsoft.PowerShell_profile.ps1");
    fs::create_dir_all(five.parent().unwrap()).expect("dir");
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(
        "Set-Alias g git\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    fs::write(&five, &bytes).expect("utf16");
    let out = u.run(&step_of(&omp_plan(), "post:oh-my-posh"));
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    let after = fs::read(&five).expect("profile");
    assert_eq!(&after[..2], [0xFF, 0xFE]);
    let units: Vec<u16> = after[2..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let text = String::from_utf16(&units).expect("utf16");
    assert!(text.starts_with("Set-Alias g git\r\n# >>> winosrust:oh-my-posh >>>"));
}

#[test]
fn a_broken_or_binary_profile_is_left_alone() {
    let mut u = user("broken");
    let seven = u
        .roots
        .documents
        .join("PowerShell")
        .join("Microsoft.PowerShell_profile.ps1");
    fs::create_dir_all(seven.parent().unwrap()).expect("dir");
    let broken = "# >>> winosrust:oh-my-posh >>>\r\nhalf\r\n";
    fs::write(&seven, broken).expect("broken");
    let out = u.run(&step_of(&omp_plan(), "post:oh-my-posh"));
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(fs::read_to_string(&seven).expect("kept"), broken);
    assert!(
        out.tail.iter().any(|l| l.contains("a mano")),
        "{:?}",
        out.tail
    );
    fs::write(&seven, [0xC3, 0x28, 0x00]).expect("binary");
    let out = u.run(&step_of(&omp_plan(), "post:oh-my-posh"));
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(fs::read(&seven).expect("kept"), [0xC3, 0x28, 0x00]);
}

#[test]
fn create_if_missing_never_overwrites_a_terminal_config() {
    let mut u = user("alacritty");
    let step = step_of(
        &plan_for(&["alacritty", "oh-my-posh"], Themes::default()),
        "post:alacritty",
    );
    let config = u.roots.appdata.join("alacritty").join("alacritty.toml");
    let out = u.run(&step);
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert!(
        fs::read_to_string(&config)
            .expect("created")
            .contains("Cascadia Mono NF")
    );
    assert!(matches!(
        &out.undo[..],
        [UndoEntry::File { before: None, .. }]
    ));
    fs::write(&config, "mine").expect("user config");
    let again = u.run(&step);
    assert_eq!(again.status, StepStatus::AlreadyDone);
    assert!(again.undo.is_empty());
    assert_eq!(fs::read_to_string(&config).expect("kept"), "mine");
}

#[test]
fn config_without_user_folders_or_settings_fails_clearly() {
    let mut u = user("nodirs");
    u.sys.user = None;
    let out = u.run(&step_of(&plan_for(&["zed"], Themes::default()), "post:zed"));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(!out.tail.is_empty());
    let mut v = user("noreg");
    v.sys.settings = None;
    let out = v.run(&step_of(
        &plan_for(&["hyperbox"], Themes::default()),
        "post:hyperbox",
    ));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(!out.tail.is_empty());
}

#[test]
fn a_large_file_or_value_is_left_alone_with_the_steps_to_do_by_hand() {
    let mut u = user("large");
    let settings = u.roots.appdata.join("Zed").join("settings.json");
    fs::create_dir_all(settings.parent().unwrap()).expect("dir");
    let big = format!("{{\"pad\": \"{}\"}}", "x".repeat(256 << 10));
    fs::write(&settings, &big).expect("big");
    let out = u.run(&step_of(&plan_for(&["zed"], Themes::default()), "post:zed"));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
    assert_eq!(fs::read_to_string(&settings).expect("kept"), big);
    assert!(
        out.tail.iter().any(|l| l.contains("a mano")),
        "{:?}",
        out.tail
    );
    assert!(!u.home.join("backups").exists());

    let mut v = user("long-env");
    let long = "y".repeat(2048);
    v.reg.set(Hive::Hkcu, ENV, "HYPERBOX_NO_ANALYTICS", &long);
    let out = v.run(&step_of(
        &plan_for(&["hyperbox"], Themes::default()),
        "post:hyperbox",
    ));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
    assert_eq!(
        v.reg.get(Hive::Hkcu, ENV, "HYPERBOX_NO_ANALYTICS"),
        Some(long)
    );
    assert!(
        out.tail.iter().any(|l| l.contains("a mano")),
        "{:?}",
        out.tail
    );
}

#[test]
fn a_settings_file_of_another_shape_is_left_alone_with_its_own_reason() {
    let mut u = user("shape");
    let settings = u.roots.appdata.join("Zed").join("settings.json");
    fs::create_dir_all(settings.parent().unwrap()).expect("dir");
    let old = "{\"telemetry\": true}";
    fs::write(&settings, old).expect("old shape");
    let out = u.run(&step_of(&plan_for(&["zed"], Themes::default()), "post:zed"));
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(fs::read_to_string(&settings).expect("kept"), old);
    let text = out.tail.join("\n");
    assert!(text.contains("forma antigua o distinta"), "{text}");
    assert!(text.contains("no se ha cambiado nada"), "{text}");
    assert!(text.contains("no añadas"), "{text}");
    assert!(!text.contains("JSON (quizá"), "{text}");
}

#[cfg(unix)]
#[test]
fn a_linked_config_file_is_never_replaced() {
    let mut u = user("linked");
    let settings = u.roots.appdata.join("Zed").join("settings.json");
    fs::create_dir_all(settings.parent().unwrap()).expect("dir");
    let real = u.base.join("dotfiles.json");
    fs::write(&real, "{}").expect("dotfiles");
    std::os::unix::fs::symlink(&real, &settings).expect("link");
    let out = u.run(&step_of(&plan_for(&["zed"], Themes::default()), "post:zed"));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
    assert!(
        fs::symlink_metadata(&settings)
            .expect("link")
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&real).expect("kept"), "{}");
    assert!(
        out.tail.iter().any(|l| l.contains("a mano")),
        "{:?}",
        out.tail
    );
}

const POLICY: &str = r"Software\Microsoft\PowerShell\1\ShellIds\Microsoft.PowerShell";

#[test]
fn the_execution_policy_is_only_loosened_from_restricted_or_undefined() {
    for (before, after, recorded) in [
        ("Restricted", "RemoteSigned", true),
        ("Undefined", "RemoteSigned", true),
        ("AllSigned", "AllSigned", false),
        ("Bypass", "Bypass", false),
    ] {
        let mut u = user(&format!("policy-{before}"));
        u.reg.set(Hive::Hkcu, POLICY, "ExecutionPolicy", before);
        let out = u.run(&step_of(&omp_plan(), "post:oh-my-posh"));
        assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
        assert_eq!(
            u.reg.get(Hive::Hkcu, POLICY, "ExecutionPolicy").as_deref(),
            Some(after)
        );
        let policy = out
            .undo
            .iter()
            .any(|e| matches!(e, UndoEntry::Registry { name, .. } if name == "ExecutionPolicy"));
        assert_eq!(policy, recorded, "{before}");
    }
}

fn scoop_step() -> Step {
    step_of(&plan_for(&["ouch"], Themes::default()), "scoop")
}

#[test]
fn scoop_is_bootstrapped_from_the_pinned_installer_with_file() {
    let mut u = user("bootstrap");
    u.pin_bootstrap(b"pinned installer");
    u.sys.runner.installer_leaves_scoop = true;
    let out = u.run(&scoop_step());
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(u.programs(), ["curl.exe", "powershell.exe"]);
    let (cmd, timeout) = &u.sys.runner.seen[1];
    assert_eq!(*timeout, INSTALL_TIMEOUT);
    let script = arg(cmd, "-File");
    assert!(
        script.starts_with(u.home.join("runs").join("r1")),
        "{script:?}"
    );
    assert_eq!(arg(cmd, "-ScoopDir"), u.scoop_root());
    let curl = &u.sys.runner.seen[0].0;
    assert!(
        curl.args
            .iter()
            .any(|a| a.contains("ScoopInstaller/Install/"))
    );
    assert!(
        u.sys
            .runner
            .seen
            .iter()
            .flat_map(|(c, _)| c.args.iter())
            .all(|a| !a.contains("iex") && !a.contains("Invoke-Expression") && !a.contains("irm"))
    );

    let mut again = user("bootstrap2");
    again.with_scoop();
    assert_eq!(again.run(&scoop_step()).status, StepStatus::AlreadyDone);
    assert!(again.sys.runner.seen.is_empty());
}

#[test]
fn a_tampered_or_silent_scoop_installer_fails() {
    let mut u = user("tampered");
    u.pin_bootstrap(b"pinned installer");
    u.sys.runner.body = b"something else".to_vec();
    let out = u.run(&scoop_step());
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.tail.iter().any(|l| l == MISMATCH), "{:?}", out.tail);
    assert_eq!(u.programs(), ["curl.exe"]);

    let mut v = user("silent");
    v.pin_bootstrap(b"pinned installer");
    let out = v.run(&scoop_step());
    assert_eq!(out.status, StepStatus::Failed);
    assert!(
        out.tail.iter().any(|l| l.contains("scoop")),
        "{:?}",
        out.tail
    );

    let mut w = user("redirect");
    w.pin_bootstrap(b"pinned installer");
    w.sys.runner.redirect = Some("https://evil.example/install.ps1".into());
    assert_eq!(w.run(&scoop_step()).status, StepStatus::Failed);
    assert_eq!(w.programs(), ["curl.exe"]);
}

#[test]
fn scoop_steps_are_skipped_in_an_elevated_window() {
    let mut u = user("elevated");
    if let Some(dirs) = &mut u.sys.user {
        dirs.elevated = true;
    }
    u.with_scoop();
    let plan = plan_for(&["ouch"], Themes::default());
    for id in ["scoop", "install:ouch"] {
        let out = u.run(&step_of(&plan, id));
        assert_eq!(out.status, StepStatus::Skipped, "{id}");
        assert!(out.tail.iter().any(|l| l.contains("administrador")), "{id}");
    }
    assert!(u.sys.runner.seen.is_empty());
}

#[test]
fn a_scoop_app_adds_its_bucket_once_and_is_recorded_for_the_user() {
    let mut u = user("oculante");
    u.with_scoop();
    u.sys.runner.scoop_works = true;
    let step = step_of(
        &plan_for(&["oculante"], Themes::default()),
        "install:oculante",
    );
    assert_eq!(step.process, Process::User);
    let out = u.run(&step);
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(u.scripts(), ["scoop.ps1", "scoop.ps1"]);
    let shim = u.scoop_root().join("shims").join("scoop.ps1");
    let rest: Vec<Vec<String>> = u
        .sys
        .runner
        .seen
        .iter()
        .map(|(c, _)| {
            assert_eq!(arg(c, "-Scoop"), shim);
            let at = c.args.iter().position(|a| a == "-Scoop").unwrap();
            c.args[at + 2..].to_vec()
        })
        .collect();
    assert_eq!(
        rest,
        [
            vec!["bucket".to_owned(), "add".to_owned(), "extras".to_owned()],
            vec!["install".to_owned(), "extras/oculante".to_owned()],
        ]
    );
    let wrapper = arg(&u.sys.runner.seen[0].0, "-File");
    assert!(wrapper.starts_with(u.home.join("runs").join("r1")));
    let body = fs::read_to_string(&wrapper).expect("wrapper");
    assert!(body.contains("GetEnvironmentVariable('Path', 'Machine')"));
    assert_eq!(
        out.undo,
        vec![UndoEntry::Scoop {
            run: "r1".into(),
            step: "install:oculante".into(),
            app: "oculante".into(),
        }]
    );

    u.sys.runner.seen.clear();
    let retried = u.run(&step);
    assert_eq!(retried.status, StepStatus::Ok);
    assert_eq!(retried.undo, out.undo);
    fs::remove_file(u.base.join("attempts")).expect("new run");
    let again = u.run(&step);
    assert_eq!(again.status, StepStatus::AlreadyDone);
    assert!(again.undo.is_empty());
    assert!(u.sys.runner.seen.is_empty());
}

#[test]
fn a_half_installed_scoop_app_is_installed_again() {
    let mut u = user("ouch-half");
    u.with_scoop();
    u.sys.runner.scoop_works = true;
    let current = u.scoop_root().join("apps").join("ouch").join("current");
    fs::create_dir_all(&current).expect("half");
    let step = step_of(&plan_for(&["ouch"], Themes::default()), "install:ouch");
    let out = u.run(&step);
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(u.sys.runner.seen.len(), 1);
    assert!(current.join("install.json").is_file());
    assert_eq!(out.undo.len(), 1);
}

#[test]
fn a_main_bucket_app_installs_without_adding_a_bucket() {
    let mut u = user("ouch");
    u.with_scoop();
    u.sys.runner.scoop_works = true;
    let out = u.run(&step_of(
        &plan_for(&["ouch"], Themes::default()),
        "install:ouch",
    ));
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    let last = &u.sys.runner.seen.last().unwrap().0;
    assert_eq!(last.args[last.args.len() - 2..], ["install", "main/ouch"]);
    assert_eq!(u.sys.runner.seen.len(), 1);
}

#[test]
fn a_scoop_install_that_leaves_nothing_fails_and_records_nothing() {
    let mut u = user("noop");
    u.with_scoop();
    let out = u.run(&step_of(
        &plan_for(&["ouch"], Themes::default()),
        "install:ouch",
    ));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
    let mut v = user("noscoop");
    let out = v.run(&step_of(
        &plan_for(&["ouch"], Themes::default()),
        "install:ouch",
    ));
    assert_eq!(out.status, StepStatus::Failed);
    assert!(v.sys.runner.seen.is_empty());
}

#[test]
fn script_installers_are_pinned_and_run_with_file() {
    let mut u = user("hermes");
    u.pin_script("hermes", b"hermes installer");
    let step = step_of(&plan_for(&["hermes"], Themes::default()), "install:hermes");
    let out = u.run(&step);
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(u.programs(), ["curl.exe", "powershell.exe"]);
    let (cmd, timeout) = &u.sys.runner.seen[1];
    assert_eq!(*timeout, INSTALL_TIMEOUT);
    let file = arg(cmd, "-File");
    assert!(file.starts_with(u.home.join("runs").join("r1")), "{file:?}");
    assert_eq!(fs::read(&file).expect("kept"), b"hermes installer");
    let Some(Source::Script { args, .. }) = Catalog::embedded()
        .apps
        .into_iter()
        .find(|a| a.id == "hermes")
        .and_then(|a| a.source)
    else {
        panic!("hermes is a script");
    };
    let at = cmd.args.iter().position(|a| a == "-File").unwrap();
    assert_eq!(cmd.args[at + 2..], args[..]);
    assert!(out.undo.is_empty());
}

#[test]
fn a_script_installer_never_runs_elevated() {
    let mut u = user("hermes-elevated");
    u.pin_script("hermes", b"hermes installer");
    if let Some(dirs) = &mut u.sys.user {
        dirs.elevated = true;
    }
    let step = step_of(&plan_for(&["hermes"], Themes::default()), "install:hermes");
    assert_eq!(u.run(&step).status, StepStatus::Skipped);
    assert!(u.sys.runner.seen.is_empty());
}

#[test]
fn a_script_with_the_wrong_hash_or_exit_code_fails() {
    let mut u = user("hermes-bad");
    u.pin_script("hermes", b"hermes installer");
    u.sys.runner.body = b"changed upstream".to_vec();
    let step = step_of(&plan_for(&["hermes"], Themes::default()), "install:hermes");
    let out = u.run(&step);
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.tail.iter().any(|l| l == MISMATCH));
    assert_eq!(u.programs(), ["curl.exe"]);

    let mut v = user("openclaw");
    v.pin_script("openclaw", b"openclaw installer");
    v.sys.runner.installer_code = 1;
    let out = v.run(&step_of(
        &plan_for(&["openclaw"], Themes::default()),
        "install:openclaw",
    ));
    assert_eq!(out.status, StepStatus::Failed);
    assert_eq!(out.code, Some(1));

    let mut w = user("hermes-redirect");
    w.pin_script("hermes", b"hermes installer");
    w.sys.runner.redirect = Some("https://github.com/x/y".into());
    assert_eq!(w.run(&step).status, StepStatus::Failed);
    assert_eq!(w.programs(), ["curl.exe"]);

    let mut x = user("hermes-nodirs");
    x.sys.user = None;
    assert_eq!(x.run(&step).status, StepStatus::Failed);
    assert!(x.sys.runner.seen.is_empty());
}

#[test]
fn unknown_steps_still_fail_clearly() {
    let mut u = user("uninstall");
    let out = u.run(&Step {
        id: "uninstall".into(),
        phase: 8,
        process: Process::Worker,
        action: StepAction::Uninstall("brave".into()),
        deps: vec![],
    });
    assert_eq!(out.status, StepStatus::Failed);
    assert!(!out.tail.is_empty());
}

#[test]
fn associations_are_left_to_the_user_with_the_settings_path() {
    let mut u = user("assoc");
    let step = step_of(
        &plan_for(&["paperbat", "brave"], Themes::default()),
        "assoc",
    );
    let out = u.run(&step);
    assert_eq!(out.status, StepStatus::Skipped);
    assert_eq!(
        out.tail,
        [
            "Por ahora se cambian a mano en Configuración › Aplicaciones › Aplicaciones predeterminadas: enlaces → Brave, .html → Brave, .pdf → Paperbat."
        ]
    );
    assert!(out.undo.is_empty());
    assert!(u.sys.runner.seen.is_empty());
}

fn rustyrar() -> Step {
    step_of(
        &plan_for(&["rustyrar"], Themes::default()),
        "install:rustyrar",
    )
}

impl User {
    fn backup(&self, entry: &UndoEntry) -> Option<Vec<u8>> {
        let UndoEntry::File { before, sha256, .. } = entry else {
            panic!("{entry:?}");
        };
        let (Some(name), Some(hash)) = (before, sha256) else {
            assert_eq!((before, sha256), (&None, &None));
            return None;
        };
        assert_eq!(*name, backup_name(hash));
        let bytes =
            fs::read(self.home.join("backups").join(format!("{hash}.bak"))).expect("backup");
        assert_eq!(&sha(&bytes), hash);
        Some(bytes)
    }
}

impl User {
    fn pin_github(&mut self, id: &str, body: &[u8]) {
        self.sys.runner.body = body.to_vec();
        let app = self
            .sys
            .catalog
            .apps
            .iter_mut()
            .find(|a| a.id == id)
            .expect("app");
        if let Some(Source::Github { sha256, .. }) = &mut app.source {
            *sha256 = sha(body);
        }
    }
}

#[test]
fn a_per_user_installer_runs_unelevated_and_records_its_uninstall_entry() {
    let mut u = user("rustyrar");
    u.pin_github("rustyrar", b"rustyrar setup");
    u.sys.runner.registers = Some((u.reg.clone(), "RustyRAR", "RustyRAR 0.3.13"));
    let step = rustyrar();
    assert_eq!(step.process, Process::User);
    let out = u.run(&step);
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(u.programs(), ["curl.exe", "rustyrar.exe"]);
    let (cmd, timeout) = &u.sys.runner.seen[1];
    assert_eq!(*timeout, INSTALL_TIMEOUT);
    assert!(
        PathBuf::from(&cmd.program).starts_with(u.home.join("runs").join("r1").join("downloads"))
    );
    assert_eq!(cmd.args, ["/S"]);
    assert_eq!(
        out.undo,
        vec![UndoEntry::Uninstall {
            run: "r1".into(),
            step: "install:rustyrar".into(),
            key: "RustyRAR".into(),
            command: r#""C:\u\uninstall.exe" /S"#.into(),
            quiet: true,
        }]
    );

    fs::remove_file(u.base.join("attempts")).expect("new run");
    u.sys.runner.seen.clear();
    let again = u.run(&step);
    assert_eq!(again.status, StepStatus::AlreadyDone);
    assert!(again.undo.is_empty());
    assert!(u.sys.runner.seen.is_empty());
}

#[test]
fn a_wrong_catalogue_key_falls_back_to_the_exact_name() {
    let mut u = user("rustyrar-fallback");
    u.pin_github("rustyrar", b"rustyrar setup");
    if let Some(app) = u.sys.catalog.apps.iter_mut().find(|a| a.id == "rustyrar") {
        app.check = Some(winosrust_core::catalog::Check {
            uninstall: "{renamed}".into(),
        });
    }
    let at = format!(r"{UNINSTALL}\RustyRAR");
    u.reg.set(Hive::Hkcu, &at, "DisplayName", "RustyRAR");
    u.reg.set(
        Hive::Hkcu,
        &at,
        "UninstallString",
        r#""C:\u\Uninstall.exe""#,
    );
    let out = u.run(&rustyrar());
    assert_eq!(out.status, StepStatus::AlreadyDone, "{:?}", out.tail);
    assert!(u.sys.runner.seen.is_empty());
}

#[test]
fn the_catalogue_key_name_wins_and_a_missing_entry_is_reported() {
    let mut u = user("rustyrar-key");
    u.pin_github("rustyrar", b"rustyrar setup");
    if let Some(app) = u.sys.catalog.apps.iter_mut().find(|a| a.id == "rustyrar") {
        app.check = Some(winosrust_core::catalog::Check {
            uninstall: "{1234-RUSTYRAR}".into(),
        });
    }
    u.reg.set(
        Hive::Hkcu,
        &format!(r"{UNINSTALL}\Other"),
        "DisplayName",
        "RustyRAR old copy",
    );
    u.sys.runner.registers = Some((u.reg.clone(), "{1234-RUSTYRAR}", "Something else"));
    let out = u.run(&rustyrar());
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert!(
        matches!(&out.undo[..], [UndoEntry::Uninstall { key, .. }] if key == "{1234-RUSTYRAR}")
    );

    let mut v = user("rustyrar-none");
    v.pin_github("rustyrar", b"rustyrar setup");
    let out = v.run(&rustyrar());
    assert_eq!(out.status, StepStatus::Ok);
    assert!(out.undo.is_empty());
    assert!(
        out.tail.iter().any(|l| l.contains("desinstalación")),
        "{:?}",
        out.tail
    );
}

#[test]
fn without_a_catalogue_key_only_the_exact_name_matches_and_odd_values_are_skipped() {
    let mut u = user("rustyrar-match");
    u.pin_github("rustyrar", b"rustyrar setup");
    if let Some(app) = u.sys.catalog.apps.iter_mut().find(|a| a.id == "rustyrar") {
        app.check = None;
    }
    for (key, display) in [
        ("A", "RustyRARX"),
        ("B", "RustyRAR"),
        ("C", "RustyRAR 0.3.13"),
    ] {
        let at = format!(r"{UNINSTALL}\{key}");
        u.reg.set(Hive::Hkcu, &at, "DisplayName", display);
        u.reg
            .set(Hive::Hkcu, &at, "UninstallString", &format!("{key}.exe"));
    }
    u.reg
        .broken
        .lock()
        .unwrap()
        .insert(format!(r"Hkcu\{UNINSTALL}\B\DisplayName").to_ascii_lowercase());
    let out = u.run(&rustyrar());
    assert_eq!(out.status, StepStatus::AlreadyDone, "{:?}", out.tail);
    assert!(u.sys.runner.seen.is_empty());

    let mut v = user("rustyrar-prefix");
    v.pin_github("rustyrar", b"rustyrar setup");
    if let Some(app) = v.sys.catalog.apps.iter_mut().find(|a| a.id == "rustyrar") {
        app.check = None;
    }
    v.reg.set(
        Hive::Hkcu,
        &format!(r"{UNINSTALL}\A"),
        "DisplayName",
        "RustyRARX",
    );
    v.reg.set(
        Hive::Hkcu,
        &format!(r"{UNINSTALL}\A"),
        "UninstallString",
        "A.exe",
    );
    v.sys.runner.registers = Some((v.reg.clone(), "C", "RustyRAR 0.3.13"));
    let out = v.run(&rustyrar());
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert!(matches!(&out.undo[..], [UndoEntry::Uninstall { key, .. }] if key == "C"));
}

#[test]
fn a_per_user_installer_is_verified_and_never_runs_elevated() {
    let mut u = user("rustyrar-bad");
    u.pin_github("rustyrar", b"rustyrar setup");
    u.sys.runner.body = b"tampered".to_vec();
    let out = u.run(&rustyrar());
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.tail.iter().any(|l| l == MISMATCH));
    assert_eq!(u.programs(), ["curl.exe"]);

    let mut v = user("rustyrar-redirect");
    v.pin_github("rustyrar", b"rustyrar setup");
    v.sys.runner.redirect = Some("https://evil.example/x.exe".into());
    assert_eq!(v.run(&rustyrar()).status, StepStatus::Failed);
    assert_eq!(v.programs(), ["curl.exe"]);

    let mut w = user("rustyrar-elevated");
    if let Some(dirs) = &mut w.sys.user {
        dirs.elevated = true;
    }
    assert_eq!(w.run(&rustyrar()).status, StepStatus::Skipped);
    assert!(w.sys.runner.seen.is_empty());

    let mut x = user("rustyrar-worker");
    x.sys.user = None;
    assert_eq!(x.run(&rustyrar()).status, StepStatus::Failed);
    assert!(x.sys.runner.seen.is_empty());
}

#[test]
fn installed_apps_lend_their_icons_to_their_own_name_and_version() {
    let reg = Reg::default();
    let wow = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    for (hive, root, key, name, icon) in [
        (
            Hive::Hkcu,
            UNINSTALL,
            "Opera GX 115.0",
            "Opera GX 115.0.5322.68",
            r#""C:\Users\a\AppData\Local\Programs\Opera GX\opera.exe",0"#,
        ),
        (
            Hive::Hkcu,
            UNINSTALL,
            "Opera 115.0",
            "  opera 115.0.5322.68 ",
            r"C:\Users\a\AppData\Local\Programs\Opera\opera.exe",
        ),
        (
            Hive::Hklm,
            UNINSTALL,
            "7-Zip",
            "7-Zip 24.08 (x64)",
            r"C:\Program Files\7-Zip\7zFM.exe",
        ),
        (
            Hive::Hklm,
            wow,
            "WinRAR archiver",
            "WinRAR 7.01 (64-bit)",
            r"C:\Program Files\WinRAR\WinRAR.exe,-2",
        ),
        (
            Hive::Hklm,
            UNINSTALL,
            "Brave",
            "Brave",
            "%ProgramFiles%\\b.exe",
        ),
        (
            Hive::Hklm,
            wow,
            "Google Chrome",
            "Google Chrome",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe,0",
        ),
        (
            Hive::Hklm,
            UNINSTALL,
            "Firefox",
            "Mozilla Firefox",
            r"C:\f.exe",
        ),
    ] {
        let at = format!(r"{root}\{key}");
        reg.set(hive, &at, "DisplayName", name);
        reg.set(hive, &at, "DisplayIcon", icon);
    }
    let catalog = Catalog::embedded();
    let apps: Vec<_> = catalog
        .apps
        .iter()
        .filter(|a| {
            ["opera", "opera-gx", "7zip", "winrar", "brave", "chrome"].contains(&a.id.as_str())
        })
        .cloned()
        .collect();
    let mut found = display_icons(&reg, &apps);
    found.sort();
    assert_eq!(
        found,
        [
            (
                "7zip".to_owned(),
                PathBuf::from(r"C:\Program Files\7-Zip\7zFM.exe"),
                0
            ),
            (
                "chrome".to_owned(),
                PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
                0
            ),
            (
                "opera".to_owned(),
                PathBuf::from(r"C:\Users\a\AppData\Local\Programs\Opera\opera.exe"),
                0
            ),
            (
                "opera-gx".to_owned(),
                PathBuf::from(r"C:\Users\a\AppData\Local\Programs\Opera GX\opera.exe"),
                0
            ),
            (
                "winrar".to_owned(),
                PathBuf::from(r"C:\Program Files\WinRAR\WinRAR.exe"),
                -2
            ),
        ]
    );
}

#[test]
fn a_name_that_only_starts_like_an_app_or_a_bad_path_lends_nothing() {
    let reg = Reg::default();
    for (key, name, icon) in [
        (
            "Chrome Remote Desktop Host",
            "Chrome Remote Desktop Host",
            r"C:\Program Files (x86)\Google\Chrome Remote Desktop\remoting_host.exe",
        ),
        (
            "Opera GX Stable 116.0",
            "Opera GX Stable 116.0",
            r"C:\Users\a\AppData\Local\Programs\Opera GX\opera.exe",
        ),
        (
            "WinRAR archiver",
            "WinRAR 7.01 (64-bit)",
            r"1:\WinRAR\WinRAR.exe",
        ),
        ("7-Zip", "7-Zip 24.08 (x64)", "\u{202e}C:\\7-Zip\\7zFM.exe"),
        ("Brave", "Brave", r"\\server\share\brave.exe"),
    ] {
        let at = format!(r"{UNINSTALL}\{key}");
        reg.set(Hive::Hklm, &at, "DisplayName", name);
        reg.set(Hive::Hklm, &at, "DisplayIcon", icon);
    }
    let catalog = Catalog::embedded();
    let apps: Vec<_> = catalog
        .apps
        .iter()
        .filter(|a| {
            ["opera", "opera-gx", "7zip", "winrar", "brave", "chrome"].contains(&a.id.as_str())
        })
        .cloned()
        .collect();
    assert!(display_icons(&reg, &apps).is_empty());
}
