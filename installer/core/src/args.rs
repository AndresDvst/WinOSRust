use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use crate::catalog::{Source, WinrustComponent};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cmd {
    pub program: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgError {
    NotAbsolute(String),
}

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArgError::NotAbsolute(path) => write!(f, "{path:?} is not an absolute Windows path"),
        }
    }
}

impl std::error::Error for ArgError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WinPath(String);

impl WinPath {
    pub fn new(path: &str) -> Result<WinPath, ArgError> {
        let bad = || ArgError::NotAbsolute(path.to_owned());
        let mut chars = path.chars();
        let drive = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
        if !drive || chars.next() != Some(':') || chars.next() != Some('\\') {
            return Err(bad());
        }
        let rest = &path[3..];
        let clean = !rest
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '"' | '<' | '>' | '|' | '?' | '*' | ':'))
            && !rest.split('\\').any(|part| part == "..");
        if clean {
            Ok(WinPath(path.to_owned()))
        } else {
            Err(bad())
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemRoot(WinPath);

impl SystemRoot {
    pub fn new(path: &str) -> Result<SystemRoot, ArgError> {
        WinPath::new(path).map(SystemRoot)
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    fn base(&self) -> &str {
        self.as_str().trim_end_matches('\\')
    }
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn winget_target(src: &Source) -> Option<(&str, &'static str)> {
    match src {
        Source::Winget { id } => Some((id, "winget")),
        Source::Msstore { id } => Some((id, "msstore")),
        _ => None,
    }
}

pub fn winget_install(winget: &WinPath, src: &Source) -> Option<Cmd> {
    let (id, source) = winget_target(src)?;
    Some(Cmd {
        program: winget.as_str().to_owned(),
        args: strings(&[
            "install",
            "--id",
            id,
            "--exact",
            "--source",
            source,
            "--silent",
            "--no-upgrade",
            "--accept-package-agreements",
            "--accept-source-agreements",
            "--disable-interactivity",
        ]),
    })
}

pub fn winget_install_machine(winget: &WinPath, src: &Source) -> Option<Cmd> {
    let mut cmd = winget_install(winget, src)?;
    cmd.args.extend(strings(&["--scope", "machine"]));
    Some(cmd)
}

pub fn winget_list(winget: &WinPath, src: &Source) -> Option<Cmd> {
    let (id, source) = winget_target(src)?;
    Some(Cmd {
        program: winget.as_str().to_owned(),
        args: strings(&[
            "list",
            "--id",
            id,
            "--exact",
            "--source",
            source,
            "--accept-source-agreements",
            "--disable-interactivity",
        ]),
    })
}

pub fn winget_source_update(winget: &WinPath) -> Cmd {
    Cmd {
        program: winget.as_str().to_owned(),
        args: strings(&["source", "update", "--disable-interactivity"]),
    }
}

pub fn msiexec(system_root: &SystemRoot, msi: &str, log: &str) -> Cmd {
    Cmd {
        program: format!(r"{}\System32\msiexec.exe", system_root.base()),
        args: strings(&["/i", msi, "/qn", "/norestart", "/l*v", log]),
    }
}

pub fn msiexec_uninstall(system_root: &SystemRoot, product: &str) -> Cmd {
    Cmd {
        program: format!(r"{}\System32\msiexec.exe", system_root.base()),
        args: strings(&["/x", product, "/qn", "/norestart"]),
    }
}

pub const MAX_DOWNLOAD: u64 = 2 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub max_size: u64,
    pub connect: Duration,
    pub budget: Duration,
}

pub const DOWNLOAD_CAPS: Caps = Caps {
    max_size: MAX_DOWNLOAD,
    connect: Duration::from_secs(30),
    budget: Duration::from_secs(30 * 60),
};

pub const ICON_CAPS: Caps = Caps {
    max_size: 2 << 20,
    connect: Duration::from_secs(10),
    budget: Duration::from_secs(30),
};

pub fn curl(
    system_root: &SystemRoot,
    url: &str,
    out: &str,
    dump: &str,
    headers: &BTreeMap<String, String>,
    caps: &Caps,
    max: Duration,
) -> Cmd {
    let mut args = strings(&[
        "--disable",
        "--silent",
        "--show-error",
        "--fail",
        "--globoff",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--connect-timeout",
    ]);
    args.push(caps.connect.as_secs().max(1).to_string());
    args.push("--max-filesize".to_owned());
    args.push(caps.max_size.to_string());
    args.push("--max-time".to_owned());
    args.push(max.as_secs().max(1).to_string());
    for (name, value) in headers {
        args.push("--header".to_owned());
        args.push(format!("{name}: {value}"));
    }
    args.extend(["--output", out, "--dump-header", dump, "--url", url].map(str::to_owned));
    Cmd {
        program: format!(r"{}\System32\curl.exe", system_root.base()),
        args,
    }
}

pub fn curl_response(headers: &str) -> Option<(u16, Option<String>)> {
    let mut last: Option<(u16, Option<String>)> = None;
    for line in headers.lines().map(|l| l.trim_end_matches('\r')) {
        if line.starts_with("HTTP/") {
            last = line
                .split_whitespace()
                .nth(1)
                .filter(|code| code.len() == 3)
                .and_then(|code| code.parse().ok())
                .map(|code| (code, None));
        } else if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("location")
            && let Some((_, location)) = &mut last
        {
            *location = Some(value.trim().to_owned());
        }
    }
    last
}

pub fn tar_extract(system_root: &SystemRoot, archive: &str, into: &str) -> Cmd {
    Cmd {
        program: format!(r"{}\System32\tar.exe", system_root.base()),
        args: strings(&["-x", "-f", archive, "-C", into]),
    }
}

pub fn reboot(system_root: &SystemRoot) -> Cmd {
    Cmd {
        program: format!(r"{}\System32\shutdown.exe", system_root.base()),
        args: strings(&["/r", "/t", "0"]),
    }
}

pub fn powershell(system_root: &SystemRoot, script: &str, args: &[String]) -> Cmd {
    let mut all = strings(&[
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        script,
    ]);
    all.extend(args.iter().cloned());
    Cmd {
        program: format!(
            r"{}\System32\WindowsPowerShell\v1.0\powershell.exe",
            system_root.base()
        ),
        args: all,
    }
}

pub fn plugin_rollback(launcher: &str) -> Cmd {
    Cmd {
        program: launcher.to_owned(),
        args: strings(&["rollback", "--yes"]),
    }
}

pub fn plugin_launcher(launcher: &str, pieces: &[WinrustComponent], dry_run: bool) -> Option<Cmd> {
    if pieces.is_empty() {
        return None;
    }
    let mut args = vec!["install".to_owned()];
    args.extend(pieces.iter().map(|p| p.id().to_owned()));
    let tail: &[&str] = if dry_run {
        &["--dry-run", "--json"]
    } else {
        &["--yes"]
    };
    args.extend(strings(tail));
    Some(Cmd {
        program: launcher.to_owned(),
        args,
    })
}
