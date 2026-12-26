use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot};
use winosrust_core::catalog::{Catalog, Format, Source};
use winosrust_core::fetch::{Sha256, hex};
use winosrust_core::plan::{Process, Step, StepAction};
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;
use winosrust_worker::exec::{Attempt, Executor, Outcome};
use winosrust_worker::installers::{Dirs, MISMATCH};
use winosrust_worker::process::{CmdResult, Runner};
use winosrust_worker::system::System;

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
                ok(0, vec![format!("winosrust-http {code} {to}")])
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
                    return ok(0, self.signature.iter().map(|s| s.to_string()).collect());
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

struct Case {
    sys: System<Fake>,
    dirs: Dirs,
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
    let dirs = Dirs {
        machine: base.join("machine"),
        apps: base.join("apps"),
        programs: base.join("programs"),
    };
    fs::create_dir_all(&dirs.programs).expect("programs");
    let mut catalog = Catalog::embedded();
    let app = catalog
        .apps
        .iter_mut()
        .find(|a| a.id == id)
        .expect("app in catalog");
    if let Some(Source::Github { sha256, .. }) = &mut app.source {
        *sha256 = hash.map_or_else(|| sha(body), str::to_owned);
    }
    let mut sys = System::new(
        catalog,
        None,
        SystemRoot::new(r"C:\Windows").expect("root"),
        Fake {
            body: body.to_vec(),
            ..Fake::default()
        },
        dirs.machine.clone(),
    );
    sys.dirs = Some(dirs.clone());
    Case { sys, dirs }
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
    fn run(&mut self, id: &str) -> Outcome {
        let attempt = Attempt::new(
            self.dirs.machine.parent().expect("base").join("attempts"),
            &format!("install:{id}"),
        );
        self.sys.run("r1", &install(id), &attempt)
    }

    fn ran(&self) -> Vec<String> {
        self.sys.runner.seen.iter().map(|(c, _)| name(c)).collect()
    }

    fn downloads(&self) -> PathBuf {
        self.dirs.machine.join("runs").join("r1").join("downloads")
    }
}

fn zip(entries: &[(&str, u16, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, made_by, external) in entries {
        let offset = out.len() as u32;
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend([0u8; 12]);
        out.extend((name.len() as u16).to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(name.as_bytes());
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend(made_by.to_le_bytes());
        central.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        central.extend([0u8; 12]);
        central.extend((name.len() as u16).to_le_bytes());
        central.extend([0u8; 8]);
        central.extend(external.to_le_bytes());
        central.extend(offset.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let at = out.len() as u32;
    let size = central.len() as u32;
    out.extend(central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0u8; 2]);
    out
}

fn good_zip() -> Vec<u8> {
    zip(&[("hypertask.exe", 0x0014, 0x20), ("data/", 0x0014, 0x10)])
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
    assert_eq!(
        out.undo,
        vec![UndoEntry::App {
            run: "r1".into(),
            step: "install:hypertask".into(),
            paths: vec![shown(&folder), shown(&link)],
            uninstall: None,
        }]
    );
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
}

#[test]
fn an_msi_install_records_its_product_uninstall() {
    for log in [
        format!("MSI (s) (A0:B0) [10:00:00:000]: Property(S): ProductCode = {GUID}\r\n")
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
                uninstall: Some(format!(
                    r#""C:\Windows\System32\msiexec.exe" /x {GUID} /qn /norestart"#
                )),
            }]
        );
    }
    let mut c = case("msi-reboot", "tinycorder", b"msi bytes", None);
    c.sys.runner.code = 3010;
    c.sys.runner.msi_log = Some(b"ProductCode = {not-a-guid}".to_vec());
    let out = c.run("tinycorder");
    assert_eq!(out.status, StepStatus::RebootNeeded);
    assert!(out.undo.is_empty());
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

#[test]
fn vendor_installers_need_a_valid_signature_from_the_publisher() {
    let mut c = case("vendor", "nvidia-app", b"nvidia setup", None);
    c.sys.runner.signature = vec!["status=Valid", "signer=NVIDIA Corporation"];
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

    for signature in [
        vec!["status=HashMismatch", "signer=NVIDIA Corporation"],
        vec!["status=Valid", "signer=NVIDIA Corporation Evil"],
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
fn the_amd_download_sends_its_referer() {
    let mut c = case("amd", "amd-software", b"amd", None);
    c.sys.runner.signature = vec!["status=Valid", "signer=Advanced Micro Devices"];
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
    let mut c = case("font", &font.id, b"font", None);
    assert_eq!(c.run(&font.id).status, StepStatus::Failed);
    assert!(c.ran().is_empty());
}
