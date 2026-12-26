use std::fmt;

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

pub fn icacls(system_root: &SystemRoot, dir: &WinPath) -> Vec<Cmd> {
    let program = format!(r"{}\System32\icacls.exe", system_root.base());
    let dir = dir.as_str();
    vec![
        Cmd {
            program: program.clone(),
            args: strings(&[dir, "/setowner", "*S-1-5-32-544", "/Q"]),
        },
        Cmd {
            program,
            args: strings(&[
                dir,
                "/inheritance:r",
                "/grant:r",
                "*S-1-5-32-544:(OI)(CI)F",
                "*S-1-5-18:(OI)(CI)F",
                "*S-1-5-32-545:(OI)(CI)RX",
                "/Q",
            ]),
        },
    ]
}

pub fn msiexec(system_root: &SystemRoot, msi: &str, log: &str) -> Cmd {
    Cmd {
        program: format!(r"{}\System32\msiexec.exe", system_root.base()),
        args: strings(&["/i", msi, "/qn", "/norestart", "/l*v", log]),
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
