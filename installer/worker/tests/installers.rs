use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot};
use winosrust_core::catalog::{Catalog, Format, Hive, RegType, Scope, Source};
use winosrust_core::fetch::{Sha256, hex};
use winosrust_core::plan::{Process, Step, StepAction};
use winosrust_core::run::StepStatus;
use winosrust_core::state::{UndoEntry, UndoRecord};
use winosrust_worker::config::Settings;
use winosrust_worker::download::{fetch_icon, sha256_file};
use winosrust_worker::exec::{Attempt, Executor, Outcome};
use winosrust_worker::files::record_path;
use winosrust_worker::installers::{Dirs, MISMATCH, removable};
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::system::System;
use winosrust_worker::verify;

const GUID: &str = "{0A1B2C3D-4E5F-6071-8293-A4B5C6D7E8F9}";

#[derive(Default)]
struct Fake {
    seen: Vec<(Cmd, Duration)>,
    body: Vec<u8>,
    hops: VecDeque<(u16, String)>,
    curl: Option<CmdResult>,
    entries: Vec<&'static str>,
    #[cfg(unix)]
    link: Option<&'static str>,
    code: i32,
    installer: Option<CmdResult>,
    msi_log: Option<Vec<u8>>,
    signature: Vec<&'static str>,
    junk_header: bool,
}

fn ok(code: i32, tail: Vec<String>) -> io::Result<CmdResult> {
    Ok(CmdResult {
        code: Some(code),
        tail,
        timed_out: false,
    })
}

fn arg(cmd: &Cmd, flag: &str) -> PathBuf {
    let at = cmd.args.iter().position(|a| a == flag).expect(flag);
    PathBuf::from(&cmd.args[at + 1])
}

fn name(cmd: &Cmd) -> String {
    cmd.program
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

impl Runner for Fake {
    fn run(&mut self, cmd: &Cmd, timeout: Duration) -> io::Result<CmdResult> {
        self.seen.push((cmd.clone(), timeout));
        match name(cmd).as_str() {
            "curl.exe" => {
                if let Some(result) = self.curl.take() {
                    return Ok(result);
                }
                let (code, to) = self.hops.pop_front().unwrap_or((200, String::new()));
                let body: &[u8] = if code == 200 { &self.body } else { b"moved" };
                fs::write(arg(cmd, "--output"), body)?;
                let location = if to.is_empty() {
                    String::new()
                } else {
                    format!("Location: {to}\r\n")
                };
                let mut dump =
                    format!("HTTP/1.1 {code} X\r\nServer: fake\r\n{location}").into_bytes();
                if self.junk_header {
                    dump.extend(b"X-Junk: \xff\xfe caf\xe9\r\n");
                }
                dump.extend(b"\r\n");
                fs::write(arg(cmd, "--dump-header"), dump)?;
                ok(0, vec![])
            }
            "tar.exe" => {
                let dir = arg(cmd, "-C");
                for entry in &self.entries {
                    let path = dir.join(entry);
                    fs::create_dir_all(path.parent().expect("parent"))?;
                    fs::write(path, b"extracted")?;
                }
                #[cfg(unix)]
                if let Some(link) = self.link {
                    std::os::unix::fs::symlink("/etc", dir.join(link))?;
                }
                ok(0, vec![])
            }
            "msiexec.exe" => {
                if let Some(log) = &self.msi_log {
                    fs::write(arg(cmd, "/l*v"), log)?;
                }
                ok(self.code, vec![format!("msiexec {}", self.code)])
            }
            "powershell.exe" => {
                if cmd.args.iter().any(|a| a.ends_with("signature.ps1")) {
                    fs::write(arg(cmd, "-Out"), self.signature.join("\r\n"))?;
                    return ok(0, vec![]);
                }
                fs::write(arg(cmd, "-Link"), b"lnk")?;
                ok(0, vec![])
            }
            _ => match self.installer.take() {
                Some(result) => Ok(result),
                None => ok(self.code, vec![format!("installer {}", self.code)]),
            },
        }
    }
}

#[derive(Clone, Default)]
struct Reg(Arc<Mutex<BTreeMap<String, String>>>, Arc<AtomicBool>);

fn reg_key(hive: Hive, key: &str, name: &str) -> String {
    format!("{hive:?}\\{key}\\{name}").to_ascii_lowercase()
}

impl Settings for Reg {
    fn read(&self, hive: Hive, key: &str, name: &str) -> io::Result<Option<String>> {
        if self.1.load(Ordering::Relaxed) {
            return Err(io::Error::other("registry unavailable"));
        }
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(&reg_key(hive, key, name))
            .cloned())
    }

    fn write(
        &mut self,
        hive: Hive,
        key: &str,
        name: &str,
        _kind: RegType,
        value: &str,
    ) -> io::Result<()> {
        self.0
            .lock()
            .unwrap()
            .insert(reg_key(hive, key, name), value.to_owned());
        Ok(())
    }

    fn subkeys(&self, _hive: Hive, _key: &str) -> io::Result<Vec<String>> {
        Ok(vec![])
    }

    fn env_changed(&mut self) {}

    fn delete(&mut self, _: Hive, _: &str, _: &str) -> io::Result<()> {
        Err(io::Error::other("not used"))
    }
}

struct Case {
    sys: System<Fake>,
    dirs: Dirs,
    reg: Reg,
    machine: PathBuf,
}

fn tmp(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("installers")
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

fn case(tag: &str, id: &str, body: &[u8], hash: Option<&str>) -> Case {
    let base = tmp(tag);
    let machine = base.join("machine");
    let dirs = Dirs {
        apps: base.join("apps"),
        programs: base.join("programs"),
        startup: base.join("startup"),
        fonts: base.join("fonts"),
    };
    fs::create_dir_all(&dirs.programs).expect("programs");
    fs::create_dir_all(&dirs.startup).expect("startup");
    let mut catalog = Catalog::embedded();
    let app = catalog
        .apps
        .iter_mut()
        .find(|a| a.id == id)
        .expect("app in catalog");
    match &mut app.source {
        Some(Source::Github { sha256, scope, .. }) => {
            *sha256 = hash.map_or_else(|| sha(body), str::to_owned);
            *scope = Scope::Machine;
        }
        Some(Source::Vendor { sha256, .. }) => *sha256 = hash.map(str::to_owned),
        _ => {}
    }
    let mut sys = System::new(
        catalog,
        None,
        SystemRoot::new(r"C:\Windows").expect("root"),
        Fake {
            body: body.to_vec(),
            ..Fake::default()
        },
        machine.clone(),
    );
    sys.dirs = Some(dirs.clone());
    let reg = Reg::default();
    sys.settings = Some(Box::new(reg.clone()));
    Case {
        sys,
        dirs,
        reg,
        machine,
    }
}

fn install(id: &str) -> Step {
    Step {
        id: format!("install:{id}"),
        phase: 6,
        process: Process::Worker,
        action: StepAction::Install(id.into()),
        deps: vec![],
    }
}

impl Case {
    fn attempt(&self, id: &str) -> Attempt {
        Attempt::new(
            self.machine.parent().expect("base").join("attempts"),
            &format!("install:{id}"),
        )
    }

    fn run(&mut self, id: &str) -> Outcome {
        let attempt = self.attempt(id);
        self.sys.run("r1", &install(id), &attempt)
    }

    fn rerun(&mut self, id: &str) -> Outcome {
        self.attempt(id).mark().expect("mark");
        self.run(id)
    }

    fn ran(&self) -> Vec<String> {
        self.sys.runner.seen.iter().map(|(c, _)| name(c)).collect()
    }

    fn downloads(&self) -> PathBuf {
        self.machine.join("runs").join("r1").join("downloads")
    }
}

#[derive(Clone, Copy)]
struct Entry {
    name: &'static str,
    local: &'static str,
    made_by: u16,
    external: u32,
    central_extra: &'static [u8],
    local_extra: &'static [u8],
}

fn entry(name: &'static str, made_by: u16, external: u32) -> Entry {
    Entry {
        name,
        local: name,
        made_by,
        external,
        central_extra: &[],
        local_extra: &[],
    }
}

fn zip(entries: &[(&'static str, u16, u32)]) -> Vec<u8> {
    let entries: Vec<Entry> = entries.iter().map(|&(n, m, e)| entry(n, m, e)).collect();
    build_zip(&entries, &[], b"")
}

fn build_zip(entries: &[Entry], gap: &[u8], comment: &[u8]) -> Vec<u8> {
    build_zip_at(&[], entries, gap, comment)
}

fn build_zip_at(prefix: &[u8], entries: &[Entry], gap: &[u8], comment: &[u8]) -> Vec<u8> {
    let mut out = prefix.to_vec();
    let mut central = Vec::new();
    for e in entries {
        let offset = out.len() as u32;
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend([0u8; 12]);
        out.extend((e.local.len() as u16).to_le_bytes());
        out.extend((e.local_extra.len() as u16).to_le_bytes());
        out.extend(e.local.as_bytes());
        out.extend(e.local_extra);
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend(e.made_by.to_le_bytes());
        central.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        central.extend([0u8; 12]);
        central.extend((e.name.len() as u16).to_le_bytes());
        central.extend((e.central_extra.len() as u16).to_le_bytes());
        central.extend([0u8; 6]);
        central.extend(e.external.to_le_bytes());
        central.extend(offset.to_le_bytes());
        central.extend(e.name.as_bytes());
        central.extend(e.central_extra);
    }
    let at = out.len() as u32;
    let size = central.len() as u32;
    out.extend(central);
    out.extend(gap);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend((comment.len() as u16).to_le_bytes());
    out.extend(comment);
    out
}

fn good_zip() -> Vec<u8> {
    zip(&[
        ("hypertask.exe", 0x0014, 0x20),
        ("data/", 0x0014, 0x10),
        ("data/x.dat", 0x0014, 0x20),
    ])
}

fn shown(path: &Path) -> String {
    path.display().to_string()
}

#[test]
fn a_hash_mismatch_deletes_the_download_and_runs_nothing() {
    let mut c = case("mismatch", "hypertask", &good_zip(), Some(&"0".repeat(64)));
    let out = c.run("hypertask");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.tail.iter().any(|l| l == MISMATCH), "{:?}", out.tail);
    assert_eq!(c.ran(), ["curl.exe"]);
    assert!(!c.downloads().join("hypertask.zip").exists());
    assert!(!c.dirs.apps.join("hypertask").exists());
    assert!(out.undo.is_empty());
}

#[test]
fn unsafe_zip_entries_are_rejected_before_anything_is_extracted() {
    let unix_link = 0o120_777u32 << 16;
    for bad in [
        vec![("../evil.exe", 0x0014, 0x20)],
        vec![("data\\..\\..\\evil.exe", 0x0014, 0x20)],
        vec![("/evil.exe", 0x0314, 0o100_644 << 16)],
        vec![("\\evil.exe", 0x0014, 0x20)],
        vec![("C:evil.exe", 0x0014, 0x20)],
        vec![("hypertask.exe:stream", 0x0014, 0x20)],
        vec![("data/.. /evil.exe", 0x0014, 0x20)],
        vec![("link", 0x0314, unix_link)],
        vec![("point", 0x0014, 0x400)],
    ] {
        let mut entries = vec![("hypertask.exe", 0x0014u16, 0x20u32)];
        entries.extend(bad.iter().copied());
        let mut c = case("slip", "hypertask", &zip(&entries), None);
        c.sys.runner.entries = vec!["hypertask.exe"];
        let out = c.run("hypertask");
        assert_eq!(out.status, StepStatus::Failed, "{bad:?}");
        assert_eq!(c.ran(), ["curl.exe"], "{bad:?}");
        assert!(!c.dirs.apps.join("hypertask").exists(), "{bad:?}");
    }
    let mut c = case("garbage", "hypertask", b"not a zip at all", None);
    assert_eq!(c.run("hypertask").status, StepStatus::Failed);
    assert_eq!(c.ran(), ["curl.exe"]);
}

#[test]
fn zips_whose_local_headers_or_layout_disagree_are_rejected() {
    let exe = entry("hypertask.exe", 0x0014, 0x20);
    let unicode: &'static [u8] = &[0x75, 0x70, 5, 0, 1, 0, 0, 0, 0];
    let xl: &'static [u8] = &[0x78, 0x6c, 2, 0, 0, 0];
    let broken: &'static [u8] = &[0x0a, 0x00, 9, 0];
    let mut trailing = build_zip(&[exe], &[], b"");
    trailing.extend(b"trailing");
    let mut lying = build_zip(&[exe], &[], b"abc");
    lying.pop();
    let cases = [
        (
            "local name differs",
            build_zip(
                &[
                    exe,
                    Entry {
                        local: "../evil.exe",
                        ..entry("data/ok.dat", 0x0014, 0x20)
                    },
                ],
                &[],
                b"",
            ),
        ),
        (
            "unicode path in the index",
            build_zip(
                &[Entry {
                    central_extra: unicode,
                    ..exe
                }],
                &[],
                b"",
            ),
        ),
        (
            "unicode path in the local header",
            build_zip(
                &[Entry {
                    local_extra: unicode,
                    ..exe
                }],
                &[],
                b"",
            ),
        ),
        (
            "xl field",
            build_zip(
                &[Entry {
                    central_extra: xl,
                    ..exe
                }],
                &[],
                b"",
            ),
        ),
        (
            "extra field runs past its end",
            build_zip(
                &[Entry {
                    central_extra: broken,
                    ..exe
                }],
                &[],
                b"",
            ),
        ),
        (
            "bytes between index and end",
            build_zip(&[exe], b"junk", b""),
        ),
        ("bytes after the end", trailing),
        ("comment length lies", lying),
    ];
    for (why, zip) in cases {
        let mut c = case("layout", "hypertask", &zip, None);
        c.sys.runner.entries = vec!["hypertask.exe"];
        assert_eq!(c.run("hypertask").status, StepStatus::Failed, "{why}");
        assert_eq!(c.ran(), ["curl.exe"], "{why}");
    }
}

fn tar_header() -> Vec<u8> {
    let mut header = vec![0u8; 512];
    header[..13].copy_from_slice(b"hypertask.exe");
    header[100..108].copy_from_slice(b"0000644\0");
    header[124..136].copy_from_slice(b"00000000000\0");
    header[156] = b'0';
    header[257..263].copy_from_slice(b"ustar\0");
    header
}

#[test]
fn zips_that_tar_could_read_differently_are_rejected() {
    let exe = entry("hypertask.exe", 0x0014, 0x20);
    let mut locator = b"PK\x06\x07".to_vec();
    locator.extend([0u8; 16]);
    let locator: &'static [u8] = Box::leak(locator.into_boxed_slice());
    let big: &'static [u8] = Box::leak(vec![b'c'; 17 * 1024].into_boxed_slice());
    let hidden: &'static [u8] = &[0x0a, 0x00, 4, 0, b'P', b'K', 6, 7];
    let mut phantom = build_zip(&[exe], &[], b"");
    let at = phantom.len() - 2;
    phantom[at..].copy_from_slice(&3u16.to_le_bytes());
    for (why, zip) in [
        ("any comment", build_zip(&[exe], &[], b"a comment")),
        (
            "zip64 locator in the comment",
            build_zip(&[exe], &[], locator),
        ),
        ("comment over 16 KiB", build_zip(&[exe], &[], big)),
        ("comment length without a comment", phantom),
        (
            "zip64 locator in the index",
            build_zip(
                &[Entry {
                    central_extra: hidden,
                    ..exe
                }],
                &[],
                b"",
            ),
        ),
        (
            "tar header in front",
            build_zip_at(&tar_header(), &[exe], &[], b""),
        ),
    ] {
        let mut c = case("polyglot", "hypertask", &zip, None);
        c.sys.runner.entries = vec!["hypertask.exe"];
        assert_eq!(c.run("hypertask").status, StepStatus::Failed, "{why}");
        assert_eq!(c.ran(), ["curl.exe"], "{why}");
    }
}

#[test]
fn files_tar_extracts_beyond_the_zip_index_are_rejected() {
    let mut c = case("extra-file", "hypertask", &good_zip(), None);
    c.sys.runner.entries = vec!["hypertask.exe", "payload.dll"];
    let out = c.run("hypertask");
    assert_eq!(out.status, StepStatus::Failed, "{:?}", out.tail);
    assert!(
        out.tail.iter().any(|l| l.contains("payload.dll")),
        "{:?}",
        out.tail
    );
    assert!(!c.dirs.apps.join("hypertask").exists());
    assert!(!c.dirs.apps.join("hypertask.part").exists());
    assert_eq!(c.ran(), ["curl.exe", "tar.exe"]);

    let zip = zip(&[
        ("HyperTask.exe", 0x0014, 0x20),
        ("Data/Sub/X.DAT", 0x0014, 0x20),
    ]);
    let mut c = case("case", "hypertask", &zip, None);
    c.sys.runner.entries = vec!["hypertask.exe", "DATA/sub/x.Dat"];
    let out = c.run("hypertask");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
}

#[test]
fn a_zip_lands_in_its_own_folder_with_a_shortcut_and_an_undo_entry() {
    let mut c = case("zip", "hypertask", &good_zip(), None);
    c.sys.runner.entries = vec!["hypertask.exe", "data/x.dat"];
    let out = c.run("hypertask");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    let folder = c.dirs.apps.join("hypertask");
    assert!(folder.join("hypertask.exe").is_file());
    assert!(!c.dirs.apps.join("hypertask.part").exists());
    let link = c.dirs.programs.join("HyperTask.lnk");
    assert!(link.is_file());
    assert_eq!(c.ran(), ["curl.exe", "tar.exe", "powershell.exe"]);
    let tar = &c.sys.runner.seen[1].0;
    assert_eq!(tar.program, r"C:\Windows\System32\tar.exe");
    assert_eq!(arg(tar, "-f"), c.downloads().join("hypertask.zip"));
    let shortcut = &c.sys.runner.seen[2].0;
    assert_eq!(arg(shortcut, "-Target"), folder.join("hypertask.exe"));
    let recorded = vec![UndoEntry::App {
        run: "r1".into(),
        step: "install:hypertask".into(),
        paths: vec![shown(&folder), shown(&link)],
        product: None,
        sha256: None,
    }];
    assert_eq!(out.undo, recorded);
    assert!(!c.downloads().join("hypertask.zip").exists());

    fs::remove_file(&link).expect("drop link");
    c.sys.runner.seen.clear();
    let again = c.rerun("hypertask");
    assert_eq!(again.status, StepStatus::Ok, "{:?}", again.tail);
    assert_eq!(c.ran(), ["powershell.exe"]);
    assert!(link.is_file());
    assert_eq!(again.undo, recorded);
}

#[test]
fn a_shortcut_that_is_not_ours_is_left_alone() {
    let mut c = case("collision", "hypertask", &good_zip(), None);
    c.sys.runner.entries = vec!["hypertask.exe"];
    let link = c.dirs.programs.join("HyperTask.lnk");
    fs::write(&link, b"someone else").expect("lnk");
    let out = c.run("hypertask");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(fs::read(&link).expect("lnk"), b"someone else");
    assert_eq!(c.ran(), ["curl.exe", "tar.exe"]);
    assert!(
        out.tail.iter().any(|l| l.contains("acceso directo")),
        "{:?}",
        out.tail
    );
    let UndoEntry::App { paths, .. } = &out.undo[0] else {
        panic!("{:?}", out.undo);
    };
    assert_eq!(paths, &[shown(&c.dirs.apps.join("hypertask"))]);

    c.sys.runner.seen.clear();
    let again = c.rerun("hypertask");
    assert_eq!(again.status, StepStatus::Ok, "{:?}", again.tail);
    assert_eq!(fs::read(&link).expect("lnk"), b"someone else");
    assert!(c.ran().is_empty());
    assert!(again.tail.iter().any(|l| l.contains("acceso directo")));
}

#[test]
fn a_shortcut_from_our_own_record_is_refreshed_on_retry() {
    let mut c = case("own-link", "hypertask", &good_zip(), None);
    c.sys.runner.entries = vec!["hypertask.exe"];
    let link = c.dirs.programs.join("HyperTask.lnk");
    let home = c.dirs.apps.join("hypertask");
    fs::create_dir_all(&home).expect("home");
    fs::write(home.join("hypertask.exe"), b"x").expect("exe");
    fs::write(&link, b"ours, old").expect("lnk");
    let mut record = UndoRecord::new();
    record.push(
        Process::Worker,
        UndoEntry::App {
            run: "r0".into(),
            step: "install:hypertask".into(),
            paths: vec![shown(&home), shown(&link)],
            product: None,
            sha256: None,
        },
    );
    fs::create_dir_all(record_path(&c.machine).parent().expect("undo")).expect("undo dir");
    fs::write(record_path(&c.machine), record.to_bytes().expect("bytes")).expect("record");
    let out = c.rerun("hypertask");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(c.ran(), ["powershell.exe"]);
    assert_eq!(fs::read(&link).expect("lnk"), b"lnk");
}

#[test]
fn an_app_id_that_would_leave_the_apps_folder_is_refused() {
    let mut c = case("escape", "miro", b"bin", None);
    let app = c
        .sys
        .catalog
        .apps
        .iter_mut()
        .find(|a| a.id == "miro")
        .expect("miro");
    app.id = "../escape".into();
    let out = c.run("../escape");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(!c.dirs.apps.parent().expect("base").join("escape").exists());
    assert!(c.ran().is_empty());
}

#[test]
fn a_zip_without_the_expected_exe_fails_and_leaves_no_folder() {
    let mut c = case("noexe", "hypertask", &good_zip(), None);
    c.sys.runner.entries = vec!["other.exe"];
    let out = c.run("hypertask");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(!c.dirs.apps.join("hypertask").exists());
    assert!(!c.dirs.apps.join("hypertask.part").exists());
}

#[cfg(unix)]
#[test]
fn a_link_created_while_extracting_is_rejected() {
    let mut c = case("link", "hypertask", &good_zip(), None);
    c.sys.runner.entries = vec!["hypertask.exe"];
    c.sys.runner.link = Some("data");
    let out = c.run("hypertask");
    assert_eq!(out.status, StepStatus::Failed, "{:?}", out.tail);
    assert!(!c.dirs.apps.join("hypertask").exists());
    assert!(!c.dirs.apps.join("hypertask.part").exists());
    assert_eq!(c.ran(), ["curl.exe", "tar.exe"]);
}

#[test]
fn apps_already_in_place_are_left_alone_for_each_source() {
    let mut c = case("present", "hypertask", &good_zip(), None);
    fs::create_dir_all(c.dirs.apps.join("hypertask")).expect("folder");
    fs::write(c.dirs.apps.join("hypertask").join("hypertask.exe"), b"x").expect("exe");
    assert_eq!(c.run("hypertask").status, StepStatus::AlreadyDone);
    assert!(c.ran().is_empty());

    let mut c = case("present-bin", "miro", b"bin", None);
    fs::create_dir_all(c.dirs.apps.join("miro")).expect("folder");
    fs::write(c.dirs.apps.join("miro").join("miro-pdf.exe"), b"x").expect("exe");
    assert_eq!(c.run("miro").status, StepStatus::AlreadyDone);
    assert!(c.ran().is_empty());

    let mut c = case("present-msi", "tinycorder", b"msi", None);
    c.sys.runner.code = 1638;
    let out = c.run("tinycorder");
    assert_eq!(out.status, StepStatus::AlreadyDone, "{:?}", out.tail);
    assert!(out.undo.is_empty());

    let maintenance = format!(
        "Property(S): ProductCode = {GUID}\r\nProperty(S): Installed = 2026/12/26 10:00:00\r\n"
    );
    let mut c = case("same-msi", "tinycorder", b"msi", None);
    c.sys.runner.msi_log = Some(maintenance.clone().into_bytes());
    let out = c.run("tinycorder");
    assert_eq!(out.status, StepStatus::AlreadyDone, "{:?}", out.tail);
    assert!(out.undo.is_empty());

    let mut c = case("same-msi-ours", "tinycorder", b"msi", None);
    c.sys.runner.msi_log = Some(maintenance.into_bytes());
    let out = c.rerun("tinycorder");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(out.undo.len(), 1);

    let mut c = case("fresh-msi", "tinycorder", b"msi", None);
    c.sys.runner.msi_log = Some(
        format!("Property(S): Installed = \r\nProperty(S): ProductCode = {GUID}\r\n").into_bytes(),
    );
    let out = c.run("tinycorder");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(out.undo.len(), 1);
}

#[test]
fn an_msi_install_records_its_product_code() {
    let older = "{11111111-2222-3333-4444-555555555555}";
    for log in [
        format!(
            "Property(C): ProductCode = {older}\r\nMSI (s) (A0:B0) [10:00:00:000]: Property(S): ProductCode = {older}\r\nProperty(S): ProductCode = {GUID}\r\n"
        )
        .into_bytes(),
        std::iter::once(0xFEFFu16)
            .chain(format!("Property(S): ProductCode = {GUID}\r\n").encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect(),
    ] {
        let mut c = case("msi", "tinycorder", b"msi bytes", None);
        c.sys.runner.msi_log = Some(log);
        let out = c.run("tinycorder");
        assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
        let msi = &c.sys.runner.seen[1].0;
        assert_eq!(msi.program, r"C:\Windows\System32\msiexec.exe");
        assert_eq!(arg(msi, "/i"), c.downloads().join("tinycorder.msi"));
        assert_eq!(
            out.undo,
            vec![UndoEntry::App {
                run: "r1".into(),
                step: "install:tinycorder".into(),
                paths: vec![],
                product: Some(GUID.to_string()),
                sha256: None,
            }]
        );
        assert!(!c.downloads().join("tinycorder.msi").exists());
    }
    let mut c = case("msi-reboot", "tinycorder", b"msi bytes", None);
    c.sys.runner.code = 3010;
    c.sys.runner.msi_log = Some(b"ProductCode = {not-a-guid}".to_vec());
    let out = c.run("tinycorder");
    assert_eq!(out.status, StepStatus::RebootNeeded);
    assert!(out.undo.is_empty());

    for code in [3010, 1641] {
        let mut c = case("msi-maintenance-reboot", "tinycorder", b"msi bytes", None);
        c.sys.runner.code = code;
        c.sys.runner.msi_log = Some(
            format!("Property(S): Installed = 2026/12/26\r\nProperty(S): ProductCode = {GUID}\r\n")
                .into_bytes(),
        );
        let out = c.run("tinycorder");
        assert_eq!(out.status, StepStatus::RebootNeeded, "{code}");
        assert!(out.undo.is_empty());
    }
}

#[test]
fn exe_installers_run_from_the_run_folder_with_their_silent_args() {
    for (code, status) in [
        (0, StepStatus::Ok),
        (3010, StepStatus::RebootNeeded),
        (2, StepStatus::Failed),
    ] {
        let mut c = case("exe", "norbanner", b"setup", None);
        c.sys.runner.code = code;
        let out = c.run("norbanner");
        assert_eq!(out.status, status, "{code}");
        assert_eq!(out.code, Some(i64::from(code)));
        let setup = &c.sys.runner.seen[1];
        assert_eq!(
            PathBuf::from(&setup.0.program),
            c.downloads().join("norbanner.exe")
        );
        assert_eq!(setup.0.args, ["/S"]);
        assert!(setup.1 >= Duration::from_secs(20 * 60));
    }
}

#[test]
fn a_bin_is_copied_into_its_folder_and_recorded() {
    let mut c = case("bin", "miro", b"portable exe", None);
    let out = c.run("miro");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    let folder = c.dirs.apps.join("miro");
    assert_eq!(
        fs::read(folder.join("miro-pdf.exe")).expect("copied"),
        b"portable exe"
    );
    let UndoEntry::App { paths, .. } = &out.undo[0] else {
        panic!("{:?}", out.undo);
    };
    assert_eq!(paths[0], shown(&folder));
}

#[test]
fn a_long_signed_redirect_reaches_curl_whole() {
    let long = format!(
        "https://objects.githubusercontent.com/github-production-release-asset-2e65be/1?X-Amz-Signature={}",
        "f".repeat(950)
    );
    let mut c = case("long", "norbanner", b"setup", None);
    c.sys.runner.hops = VecDeque::from([(302, long.clone())]);
    assert_eq!(c.run("norbanner").status, StepStatus::Ok);
    assert_eq!(arg(&c.sys.runner.seen[1].0, "--url"), PathBuf::from(long));
}

#[test]
fn relative_redirects_resolve_against_the_current_url() {
    let mut c = case("relative", "norbanner", b"setup", None);
    c.sys.runner.hops = VecDeque::from([
        (
            302,
            "/NobodyNot543/Norbanner/releases/download/v2/x.exe".to_string(),
        ),
        (302, "//objects.githubusercontent.com/a?b=c".to_string()),
        (302, "next?d=e".to_string()),
    ]);
    c.sys.runner.junk_header = true;
    let out = c.run("norbanner");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    let urls: Vec<PathBuf> = c.sys.runner.seen[..4]
        .iter()
        .map(|(cmd, _)| arg(cmd, "--url"))
        .collect();
    assert_eq!(
        urls[1..],
        [
            PathBuf::from("https://github.com/NobodyNot543/Norbanner/releases/download/v2/x.exe"),
            PathBuf::from("https://objects.githubusercontent.com/a?b=c"),
            PathBuf::from("https://objects.githubusercontent.com/next?d=e"),
        ]
    );

    let mut c = case("relative-off", "nvidia-app", b"setup", None);
    c.sys.runner.hops = VecDeque::from([(302, "//evil.example/a".to_string())]);
    assert_eq!(c.run("nvidia-app").status, StepStatus::Failed);
    assert_eq!(c.ran(), ["curl.exe"]);
}

#[test]
fn redirects_are_followed_only_to_github_hosts() {
    let mut c = case("redirect", "norbanner", b"setup", None);
    c.sys.runner.hops = VecDeque::from([(
        302,
        "https://objects.githubusercontent.com/asset?x=1".to_string(),
    )]);
    assert_eq!(c.run("norbanner").status, StepStatus::Ok);
    let second = &c.sys.runner.seen[1].0;
    assert_eq!(
        arg(second, "--url"),
        PathBuf::from("https://objects.githubusercontent.com/asset?x=1")
    );

    let mut c = case("evil", "norbanner", b"setup", None);
    c.sys.runner.hops = VecDeque::from([(302, "https://evil.example/asset".to_string())]);
    let out = c.run("norbanner");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(
        out.tail.iter().any(|l| l.contains("evil.example")),
        "{:?}",
        out.tail
    );
    assert_eq!(c.ran(), ["curl.exe"]);

    let mut c = case("loop", "norbanner", b"setup", None);
    c.sys.runner.hops = (0..20)
        .map(|_| {
            (
                302,
                "https://github.com/a/b/releases/download/v1/x".to_string(),
            )
        })
        .collect();
    assert_eq!(c.run("norbanner").status, StepStatus::Failed);
    assert!(c.ran().len() <= 6);

    let mut c = case("notfound", "norbanner", b"setup", None);
    c.sys.runner.hops = VecDeque::from([(404, String::new())]);
    assert_eq!(c.run("norbanner").status, StepStatus::Failed);
    assert_eq!(c.ran(), ["curl.exe"]);
}

#[test]
fn logo_redirects_stay_on_the_logo_hosts_with_small_caps() {
    let root = SystemRoot::new(r"C:\Windows").expect("root");
    let out = tmp("logo-redirect").join("logo.part");
    let mut fake = Fake {
        body: b"logo".to_vec(),
        hops: VecDeque::from([(
            302,
            "https://raw.githubusercontent.com/a/b/c/logo.svg".to_string(),
        )]),
        ..Fake::default()
    };
    fetch_icon(
        &mut fake,
        &root,
        "https://avatars.githubusercontent.com/u/1",
        &out,
    )
    .expect("logo");
    assert_eq!(fs::read(&out).expect("kept"), b"logo");
    let (second, timeout) = &fake.seen[1];
    assert_eq!(
        arg(second, "--url"),
        PathBuf::from("https://raw.githubusercontent.com/a/b/c/logo.svg")
    );
    assert_eq!(arg(second, "--max-filesize"), PathBuf::from("2097152"));
    let seconds: u64 = arg(second, "--max-time")
        .to_string_lossy()
        .parse()
        .expect("seconds");
    assert!((1..=30).contains(&seconds), "{seconds}");
    assert!(*timeout <= Duration::from_secs(60), "{timeout:?}");

    let mut fake = Fake {
        body: b"logo".to_vec(),
        hops: VecDeque::from([(302, "https://evil.example/logo.png".to_string())]),
        ..Fake::default()
    };
    let err = fetch_icon(
        &mut fake,
        &root,
        "https://avatars.githubusercontent.com/u/1",
        &out,
    )
    .expect_err("evil redirect");
    assert_eq!(err.status, StepStatus::Failed);
    assert!(
        err.tail.iter().any(|l| l.contains("evil.example")),
        "{:?}",
        err.tail
    );
    assert_eq!(fake.seen.len(), 1);
    assert!(!out.exists());
}

#[test]
fn a_download_or_install_that_times_out_fails_with_a_reason() {
    let mut c = case("slow-download", "tinycorder", b"msi", None);
    c.sys.runner.curl = Some(CmdResult {
        code: None,
        tail: vec!["12%".into()],
        timed_out: true,
    });
    let out = c.run("tinycorder");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(
        out.tail.iter().any(|l| l.contains("tiempo")),
        "{:?}",
        out.tail
    );
    assert_eq!(c.ran(), ["curl.exe"]);

    let mut c = case("curl-error", "tinycorder", b"msi", None);
    c.sys.runner.curl = Some(CmdResult {
        code: Some(6),
        tail: vec!["curl: (6) Could not resolve host".into()],
        timed_out: false,
    });
    let out = c.run("tinycorder");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(
        out.tail.iter().any(|l| l.contains("resolve")),
        "{:?}",
        out.tail
    );
    assert_eq!(c.ran(), ["curl.exe"]);

    let mut c = case("slow-setup", "norbanner", b"setup", None);
    c.sys.runner.installer = Some(CmdResult {
        code: None,
        tail: vec![],
        timed_out: true,
    });
    let out = c.run("norbanner");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(
        out.tail.iter().any(|l| l.contains("tiempo")),
        "{:?}",
        out.tail
    );
}

const NVIDIA: &str =
    "subject=CN=NVIDIA Corporation, O=NVIDIA Corporation, L=Santa Clara, S=California, C=US";

fn trusted(subject: &'static str, version: &'static str) -> Vec<&'static str> {
    vec!["status=Valid", "chain=True", "root=True", subject, version]
}

#[test]
fn vendor_installers_need_a_valid_signature_from_the_publisher() {
    let mut c = case("vendor", "nvidia-app", b"nvidia setup", None);
    c.sys.runner.signature = trusted(NVIDIA, "version=11.0.9.603");
    let out = c.run("nvidia-app");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(c.ran(), ["curl.exe", "powershell.exe", "nvidia-app.exe"]);
    let curl = &c.sys.runner.seen[0].0;
    assert!(
        arg(curl, "--url")
            .to_string_lossy()
            .starts_with("https://us.download.nvidia.com/")
    );
    let check = &c.sys.runner.seen[1].0;
    assert_eq!(
        check.program,
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
    );
    assert_eq!(arg(check, "-Path"), c.downloads().join("nvidia-app.exe"));
    assert!(!c.downloads().join("nvidia-app.exe").exists());

    let mut c = case("vendor-newer", "nvidia-app", b"nvidia setup", None);
    c.sys.runner.signature = trusted(NVIDIA, "version=11.1.0.1");
    assert_eq!(c.run("nvidia-app").status, StepStatus::Ok);

    for signature in [
        vec![
            "status=HashMismatch",
            "chain=True",
            "root=True",
            NVIDIA,
            "version=11.0.9.603",
        ],
        vec![
            "status=Valid",
            "chain=False",
            "root=True",
            NVIDIA,
            "version=11.0.9.603",
        ],
        vec![
            "status=Valid",
            "chain=True",
            "root=False",
            NVIDIA,
            "version=11.0.9.603",
        ],
        trusted(
            "subject=CN=NVIDIA Corporation, O=Evil Corp, C=US",
            "version=11.0.9.603",
        ),
        trusted(
            "subject=CN=NVIDIA Corporation, O=NVIDIA Corporation, C=CN",
            "version=11.0.9.603",
        ),
        trusted(
            "subject=CN=NVIDIA Corporation, O=NVIDIA Corporation",
            "version=11.0.9.603",
        ),
        trusted(NVIDIA, "version=1.0.16.0"),
        trusted(
            "subject=CN=NVIDIA Corporation Evil, O=NVIDIA Corporation",
            "version=11.0.9.603",
        ),
        trusted(
            "subject=CN=NVIDIA Corporation, CN=Other, O=NVIDIA Corporation",
            "version=11.0.9.603",
        ),
        trusted(NVIDIA, "version=11.0.8.999"),
        trusted(NVIDIA, "version="),
        vec!["status=NotSigned"],
        vec![],
    ] {
        let mut c = case("vendor-bad", "nvidia-app", b"nvidia setup", None);
        c.sys.runner.signature = signature.clone();
        let out = c.run("nvidia-app");
        assert_eq!(out.status, StepStatus::Failed, "{signature:?}");
        assert_eq!(c.ran(), ["curl.exe", "powershell.exe"], "{signature:?}");
        assert!(!c.downloads().join("nvidia-app.exe").exists());
    }

    let mut c = case("vendor-redirect", "nvidia-app", b"nvidia setup", None);
    c.sys.runner.hops = VecDeque::from([(302, "https://objects.githubusercontent.com/a".into())]);
    assert_eq!(c.run("nvidia-app").status, StepStatus::Failed);
    assert_eq!(c.ran(), ["curl.exe"]);
}

#[test]
fn a_pinned_vendor_hash_is_checked_before_the_signature() {
    let body = b"amd setup";
    let mut c = case("amd-pin", "amd-software", body, Some(&"0".repeat(64)));
    let out = c.run("amd-software");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.tail.iter().any(|l| l == MISMATCH), "{:?}", out.tail);
    assert_eq!(c.ran(), ["curl.exe"]);
    let good = sha(body);
    let mut c = case("amd-pin-ok", "amd-software", body, Some(&good));
    c.sys.runner.signature = trusted(
        r#"subject=CN="Advanced Micro Devices, Inc.", O="Advanced Micro Devices, Inc.", C=US"#,
        "version=26.12.1.0",
    );
    let app = c
        .sys
        .catalog
        .apps
        .iter_mut()
        .find(|a| a.id == "amd-software")
        .expect("amd");
    if let Some(Source::Vendor { publisher, .. }) = &mut app.source {
        *publisher = "Advanced Micro Devices, Inc.".into();
    }
    let out = c.run("amd-software");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
}

#[test]
fn the_amd_download_sends_its_referer() {
    let mut c = case("amd", "amd-software", b"amd", None);
    c.sys.runner.signature = trusted(
        "subject=CN=Advanced Micro Devices, O=Advanced Micro Devices",
        "version=26.12.1",
    );
    c.run("amd-software");
    let curl = &c.sys.runner.seen[0].0;
    assert!(
        curl.args
            .windows(2)
            .any(|w| w == ["--header", "Referer: https://www.amd.com/"]),
        "{:?}",
        curl.args
    );
}

#[test]
fn without_its_folders_or_with_a_font_a_download_fails_clearly() {
    let mut c = case("nodirs", "tinycorder", b"msi", None);
    c.sys.dirs = None;
    let out = c.run("tinycorder");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(!out.tail.is_empty());
    assert!(c.ran().is_empty());
    let font = Catalog::embedded()
        .apps
        .into_iter()
        .find(|a| {
            matches!(
                a.source,
                Some(Source::Github {
                    format: Format::Font,
                    ..
                })
            )
        })
        .expect("a font");
    let mut c = case("font", &font.id, &font_zip(), None);
    c.sys.settings = None;
    assert_eq!(c.run(&font.id).status, StepStatus::Failed);
    assert!(c.ran().is_empty());
}

const FONTS_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";

fn font_zip() -> Vec<u8> {
    zip(&[
        ("ttf/", 0x0014, 0x10),
        ("ttf/CascadiaMonoNF.ttf", 0x0014, 0x20),
        ("ttf/CascadiaCode.ttf", 0x0014, 0x20),
    ])
}

#[test]
fn the_nerd_font_is_installed_for_everyone_and_registered() {
    let mut c = case("nerd", "cascadia-mono-nf", &font_zip(), None);
    c.sys.runner.entries = vec!["ttf/CascadiaMonoNF.ttf", "ttf/CascadiaCode.ttf"];
    let out = c.run("cascadia-mono-nf");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    assert_eq!(c.ran(), ["curl.exe", "tar.exe"]);
    let installed: Vec<_> = fs::read_dir(&c.dirs.fonts)
        .expect("fonts")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(installed, ["CascadiaMonoNF.ttf"]);
    assert_eq!(
        c.reg
            .read(Hive::Hklm, FONTS_KEY, "Cascadia Mono NF (TrueType)")
            .expect("read"),
        Some("CascadiaMonoNF.ttf".to_owned())
    );
    assert!(!c.downloads().join("cascadia-mono-nf.zip").exists());
    let target = c.dirs.fonts.join("CascadiaMonoNF.ttf");
    assert_eq!(
        out.undo,
        vec![
            UndoEntry::App {
                run: "r1".into(),
                step: "install:cascadia-mono-nf".into(),
                paths: vec![target.to_string_lossy().into_owned()],
                product: None,
                sha256: Some(sha256_file(&target).expect("font hash")),
            },
            UndoEntry::Registry {
                run: "r1".into(),
                step: "install:cascadia-mono-nf".into(),
                hive: Hive::Hklm,
                key: FONTS_KEY.into(),
                name: "Cascadia Mono NF (TrueType)".into(),
                value_type: RegType::Sz,
                before: None,
                after: Some("CascadiaMonoNF.ttf".into()),
                owner: "cascadia-mono-nf".into(),
                target: None,
            },
        ]
    );
    assert!(removable(&c.dirs, &target));

    let mut again = case("nerd2", "cascadia-mono-nf", &font_zip(), None);
    fs::create_dir_all(&again.dirs.fonts).expect("fonts");
    fs::write(again.dirs.fonts.join("CascadiaMonoNF.ttf"), b"font").expect("font");
    again
        .reg
        .write(
            Hive::Hklm,
            FONTS_KEY,
            "Cascadia Mono NF (TrueType)",
            RegType::Sz,
            "CascadiaMonoNF.ttf",
        )
        .expect("write");
    assert_eq!(
        again.run("cascadia-mono-nf").status,
        StepStatus::AlreadyDone
    );
    assert!(again.ran().is_empty());

    let mut stale = case("nerd3", "cascadia-mono-nf", &font_zip(), None);
    stale.sys.runner.entries = vec!["ttf/CascadiaMonoNF.ttf"];
    fs::create_dir_all(&stale.dirs.fonts).expect("fonts");
    fs::write(stale.dirs.fonts.join("CascadiaMonoNF.ttf"), b"extracted").expect("font");
    stale
        .reg
        .write(
            Hive::Hklm,
            FONTS_KEY,
            "Cascadia Mono NF (TrueType)",
            RegType::Sz,
            "Other.ttf",
        )
        .expect("write");
    let out = stale.run("cascadia-mono-nf");
    assert_eq!(out.status, StepStatus::Ok);
    assert_eq!(
        stale
            .reg
            .read(Hive::Hklm, FONTS_KEY, "Cascadia Mono NF (TrueType)")
            .expect("read"),
        Some("CascadiaMonoNF.ttf".to_owned())
    );
    assert!(matches!(
        &out.undo[..],
        [UndoEntry::Registry { before: Some(b), .. }] if b == "Other.ttf"
    ));

    let mut other = case("nerd4", "cascadia-mono-nf", &font_zip(), None);
    other.sys.runner.entries = vec!["ttf/CascadiaMonoNF.ttf"];
    fs::create_dir_all(&other.dirs.fonts).expect("fonts");
    fs::write(other.dirs.fonts.join("CascadiaMonoNF.ttf"), b"someone else").expect("font");
    let out = other.run("cascadia-mono-nf");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(out.undo.is_empty());
    assert_eq!(
        fs::read(other.dirs.fonts.join("CascadiaMonoNF.ttf")).expect("kept"),
        b"someone else"
    );
    assert_eq!(
        other
            .reg
            .read(Hive::Hklm, FONTS_KEY, "Cascadia Mono NF (TrueType)")
            .expect("read"),
        None
    );

    let mut blind = case("nerd5", "cascadia-mono-nf", &font_zip(), None);
    blind.sys.runner.entries = vec!["ttf/CascadiaMonoNF.ttf"];
    blind.reg.1.store(true, Ordering::Relaxed);
    assert_eq!(blind.run("cascadia-mono-nf").status, StepStatus::Failed);
    assert!(blind.ran().is_empty());
}

#[test]
fn a_font_zip_without_the_named_font_installs_nothing() {
    let mut c = case("nofont", "cascadia-mono-nf", &font_zip(), None);
    c.sys.runner.entries = vec!["ttf/CascadiaCode.ttf"];
    let out = c.run("cascadia-mono-nf");
    assert_eq!(out.status, StepStatus::Failed);
    assert!(!c.dirs.fonts.exists() || fs::read_dir(&c.dirs.fonts).expect("fonts").next().is_none());
    assert_eq!(
        c.reg
            .read(Hive::Hklm, FONTS_KEY, "Cascadia Mono NF (TrueType)")
            .expect("read"),
        None
    );
}

#[test]
fn interface_apps_also_start_with_windows() {
    let mut c = case("smooth", "smooth", b"smooth exe", None);
    let out = c.run("smooth");
    assert_eq!(out.status, StepStatus::Ok, "{:?}", out.tail);
    let start = c.dirs.startup.join("Smooth.lnk");
    assert!(start.is_file());
    assert!(c.dirs.programs.join("Smooth.lnk").is_file());
    let UndoEntry::App { paths, .. } = &out.undo[0] else {
        panic!("{:?}", out.undo);
    };
    assert!(paths.contains(&shown(&start)), "{paths:?}");

    let mut miro = case("nostart", "miro", b"portable exe", None);
    assert_eq!(miro.run("miro").status, StepStatus::Ok);
    assert_eq!(
        fs::read_dir(&miro.dirs.startup).expect("startup").count(),
        0
    );
}

#[test]
fn the_vendor_version_comes_from_the_product_version() {
    let script = include_str!("../scripts/signature.ps1");
    assert!(script.contains("ProductVersion"));
    assert!(!script.contains("FileMajorPart"));
    assert!(script.contains("TimeStamperCertificate"));
    assert!(script.contains("IgnoreNotTimeValid"));
    let report = |version: &str| {
        format!(
            "status=Valid\r\nchain=True\r\nroot=True\r\nsubject=CN=Advanced Micro Devices, O=Advanced Micro Devices, C=US\r\nversion={version}\r\n"
        )
    };
    let amd = "Advanced Micro Devices";
    assert!(verify::trusted(&report("26.12.1.0"), amd, Some("26.12.1")));
    assert!(verify::trusted(
        &report("11.0.9.603"),
        amd,
        Some("11.0.9.603")
    ));
    assert!(!verify::trusted(&report("1.7.0.0"), amd, Some("26.12.1")));
    assert!(!verify::trusted(
        &report("1.0.16.0"),
        amd,
        Some("11.0.9.603")
    ));
}

#[test]
fn only_our_folders_and_shortcuts_may_be_removed_later() {
    let c = case("removable", "miro", b"x", None);
    let d = &c.dirs;
    for good in [
        d.apps.join("miro"),
        d.programs.join("Miro.lnk"),
        d.startup.join("Smooth.lnk"),
        d.fonts.join("CascadiaMonoNF.ttf"),
        d.fonts.join("Inter.OTF"),
    ] {
        assert!(removable(d, &good), "{good:?}");
    }
    for bad in [
        d.apps.clone(),
        d.apps.join("miro").join("miro.exe"),
        d.programs.join("Miro.exe"),
        d.programs.clone(),
        d.startup.join("sub").join("x.lnk"),
        d.fonts.join("x.dll"),
        d.fonts.join("sub").join("x.ttf"),
        d.fonts.clone(),
        d.apps.join(".."),
        PathBuf::from("/etc/passwd"),
    ] {
        assert!(!removable(d, &bad), "{bad:?}");
    }
}
