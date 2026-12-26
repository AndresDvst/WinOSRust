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

pub const CURL_STATUS: &str = "winosrust-http";

pub fn curl(
    system_root: &SystemRoot,
    url: &str,
    out: &str,
    headers: &BTreeMap<String, String>,
    max: Duration,
) -> Cmd {
    let mut args = strings(&[
        "--disable",
        "--silent",
        "--show-error",
        "--fail",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--connect-timeout",
        "30",
        "--max-time",
    ]);
    args.push(max.as_secs().to_string());
    for (name, value) in headers {
        args.push("--header".to_owned());
        args.push(format!("{name}: {value}"));
    }
    args.extend([
        "--output".to_owned(),
        out.to_owned(),
        "--write-out".to_owned(),
        format!("\\n{CURL_STATUS} %{{http_code}} %{{redirect_url}}\\n"),
        "--url".to_owned(),
        url.to_owned(),
    ]);
    Cmd {
        program: format!(r"{}\System32\curl.exe", system_root.base()),
        args,
    }
}

pub fn curl_status(tail: &[String]) -> Option<(u16, String)> {
    tail.iter().rev().find_map(|line| {
        let rest = line.strip_prefix(CURL_STATUS)?.strip_prefix(' ')?;
        let (code, redirect) = rest.split_once(' ').unwrap_or((rest, ""));
        Some((code.parse().ok()?, redirect.trim().to_owned()))
    })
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

pub fn plugin_launcher(
    launcher: &WinPath,
    pieces: &[WinrustComponent],
    dry_run: bool,
) -> Option<Cmd> {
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
        program: launcher.as_str().to_owned(),
        args,
    })
}
