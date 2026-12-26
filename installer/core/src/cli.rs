use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

use crate::args::WinPath;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerTask {
    Apply(PathBuf),
    Resume(PathBuf),
    Undo,
    UninstallSelf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Wizard,
    Startup,
    Once,
    Resume,
    Undo,
    UninstallSelf,
    Worker(WorkerTask),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    Unknown(String),
    Repeated(String),
    Conflict(String, String),
    MissingPath,
    NotAbsolute(String),
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliError::Unknown(arg) => write!(f, "unknown argument {arg:?}"),
            CliError::Repeated(flag) => write!(f, "{flag} given twice"),
            CliError::Conflict(a, b) => write!(f, "{a} cannot be used with {b}"),
            CliError::MissingPath => write!(f, "--worker needs the path of selection.json"),
            CliError::NotAbsolute(path) => {
                write!(f, "--worker needs an absolute path, not {path:?}")
            }
        }
    }
}

impl std::error::Error for CliError {}

const FLAGS: [&str; 6] = [
    "--startup",
    "--once",
    "--resume",
    "--undo",
    "--uninstall-self",
    "--worker",
];

pub fn parse<I: IntoIterator<Item = OsString>>(args: I) -> Result<Command, CliError> {
    let mut flags: Vec<&'static str> = Vec::new();
    let mut path: Option<OsString> = None;
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        let Some(flag) = FLAGS.into_iter().find(|f| arg.to_str() == Some(*f)) else {
            return Err(CliError::Unknown(arg.to_string_lossy().into_owned()));
        };
        if flags.contains(&flag) {
            return Err(CliError::Repeated(flag.to_owned()));
        }
        if flag == "--worker"
            && args
                .peek()
                .is_some_and(|next| !next.to_string_lossy().starts_with("--"))
        {
            path = args.next();
        }
        flags.push(flag);
    }
    let name = |flag: &str| {
        if flag == "--worker" && path.is_some() {
            "--worker <path>".to_owned()
        } else {
            flag.to_owned()
        }
    };
    let paired = match flags.as_slice() {
        _ if path.is_some() => None,
        ["--worker", "--undo", ..] | ["--undo", "--worker", ..] => {
            Some(("--undo", WorkerTask::Undo))
        }
        ["--worker", "--uninstall-self", ..] | ["--uninstall-self", "--worker", ..] => {
            Some(("--uninstall-self", WorkerTask::UninstallSelf))
        }
        _ => None,
    };
    if path.is_some()
        && flags.len() >= 2
        && flags[..2].contains(&"--worker")
        && flags[..2].contains(&"--resume")
    {
        if let Some(other) = flags.get(2) {
            return Err(CliError::Conflict(
                "--worker <path> --resume".to_owned(),
                name(other),
            ));
        }
        let text = path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        return WinPath::new(&text)
            .map(|_| Command::Worker(WorkerTask::Resume(PathBuf::from(&text))))
            .map_err(|_| CliError::NotAbsolute(text));
    }
    if let Some((flag, task)) = paired {
        return match flags.get(2) {
            None => Ok(Command::Worker(task)),
            Some(other) => Err(CliError::Conflict(format!("--worker {flag}"), name(other))),
        };
    }
    match flags.as_slice() {
        [] => Ok(Command::Wizard),
        [flag] => match *flag {
            "--startup" => Ok(Command::Startup),
            "--once" => Ok(Command::Once),
            "--resume" => Ok(Command::Resume),
            "--undo" => Ok(Command::Undo),
            "--uninstall-self" => Ok(Command::UninstallSelf),
            _ => {
                let path = path.ok_or(CliError::MissingPath)?;
                let text = path.to_string_lossy().into_owned();
                WinPath::new(&text)
                    .map(|_| Command::Worker(WorkerTask::Apply(PathBuf::from(path))))
                    .map_err(|_| CliError::NotAbsolute(text))
            }
        },
        [a, b, ..] => Err(CliError::Conflict(name(a), name(b))),
    }
}
