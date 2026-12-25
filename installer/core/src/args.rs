use crate::catalog::{Source, WinrustComponent};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cmd {
    pub program: String,
    pub args: Vec<String>,
}

const WINGET: &str = "winget.exe";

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

pub fn winget_install(src: &Source) -> Option<Cmd> {
    let (id, source) = winget_target(src)?;
    Some(Cmd {
        program: WINGET.to_owned(),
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

pub fn winget_list(src: &Source) -> Option<Cmd> {
    let (id, source) = winget_target(src)?;
    Some(Cmd {
        program: WINGET.to_owned(),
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

pub fn msiexec(system_root: &str, msi: &str, log: &str) -> Cmd {
    Cmd {
        program: format!(r"{system_root}\System32\msiexec.exe"),
        args: strings(&["/i", msi, "/qn", "/norestart", "/l*v", log]),
    }
}

pub fn powershell(system_root: &str, script: &str, args: &[String]) -> Cmd {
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
        program: format!(r"{system_root}\System32\WindowsPowerShell\v1.0\powershell.exe"),
        args: all,
    }
}

pub fn plugin_launcher(launcher: &str, pieces: &[WinrustComponent], dry_run: bool) -> Cmd {
    let mut args = vec!["install".to_owned()];
    args.extend(pieces.iter().map(|p| p.id().to_owned()));
    let tail: &[&str] = if dry_run {
        &["--dry-run", "--json"]
    } else {
        &["--yes"]
    };
    args.extend(strings(tail));
    Cmd {
        program: launcher.to_owned(),
        args,
    }
}
