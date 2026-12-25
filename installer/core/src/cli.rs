use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Wizard,
    Startup,
    Once,
    Resume,
    Undo,
    UninstallSelf,
    Worker(Option<PathBuf>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    Unknown(String),
    Repeated(String),
    Conflict(String, String),
    MissingPath,
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliError::Unknown(arg) => write!(f, "unknown argument {arg:?}"),
            CliError::Repeated(flag) => write!(f, "{flag} given twice"),
            CliError::Conflict(a, b) => write!(f, "{a} cannot be used with {b}"),
            CliError::MissingPath => write!(f, "--worker needs the path of selection.json"),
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
    let mut path: Option<PathBuf> = None;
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
            path = args.next().map(PathBuf::from);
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
    match flags.as_slice() {
        [] => Ok(Command::Wizard),
        [flag] => match *flag {
            "--startup" => Ok(Command::Startup),
            "--once" => Ok(Command::Once),
            "--resume" => Ok(Command::Resume),
            "--undo" => Ok(Command::Undo),
            "--uninstall-self" => Ok(Command::UninstallSelf),
            _ => path
                .map(|p| Command::Worker(Some(p)))
                .ok_or(CliError::MissingPath),
        },
        ["--worker", "--undo"] | ["--undo", "--worker"] if path.is_none() => {
            Ok(Command::Worker(None))
        }
        [a, b, ..] => Err(CliError::Conflict(name(a), name(b))),
    }
}
