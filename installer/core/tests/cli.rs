use std::ffi::OsString;
use std::path::PathBuf;

use winosrust_core::cli::{CliError, Command, WorkerTask, parse};

fn run(args: &[&str]) -> Result<Command, CliError> {
    parse(args.iter().map(OsString::from))
}

#[test]
fn each_mode_has_its_flag() {
    assert_eq!(run(&[]), Ok(Command::Wizard));
    assert_eq!(run(&["--startup"]), Ok(Command::Startup));
    assert_eq!(run(&["--once"]), Ok(Command::Once));
    assert_eq!(run(&["--resume"]), Ok(Command::Resume));
    assert_eq!(run(&["--undo"]), Ok(Command::Undo));
    assert_eq!(run(&["--uninstall-self"]), Ok(Command::UninstallSelf));
}

#[test]
fn the_worker_applies_an_absolute_selection_or_undoes() {
    let path = r"C:\Users\a b\AppData\Local\WinOSRust\selection.json";
    assert_eq!(
        run(&["--worker", path]),
        Ok(Command::Worker(WorkerTask::Apply(PathBuf::from(path))))
    );
    assert_eq!(
        run(&["--worker", "--undo"]),
        Ok(Command::Worker(WorkerTask::Undo))
    );
    assert_eq!(
        run(&["--undo", "--worker"]),
        Ok(Command::Worker(WorkerTask::Undo))
    );
    assert_eq!(run(&["--worker"]), Err(CliError::MissingPath));
    for relative in [
        "selection.json",
        r"..\selection.json",
        r"C:selection.json",
        r"C:\a\..\b.json",
    ] {
        assert_eq!(
            run(&["--worker", relative]),
            Err(CliError::NotAbsolute(relative.into())),
            "{relative}"
        );
    }
    assert_eq!(
        run(&["--worker", r"C:\a.json", "--undo"]),
        Err(CliError::Conflict(
            "--worker <path>".into(),
            "--undo".into()
        ))
    );
}

#[test]
fn unknown_repeated_and_combined_flags_are_rejected() {
    assert_eq!(
        run(&["--debloat"]),
        Err(CliError::Unknown("--debloat".into()))
    );
    assert_eq!(
        run(&["selection.json"]),
        Err(CliError::Unknown("selection.json".into()))
    );
    assert_eq!(
        run(&["--once", "--once"]),
        Err(CliError::Repeated("--once".into()))
    );
    assert_eq!(
        run(&["--startup", "--once"]),
        Err(CliError::Conflict("--startup".into(), "--once".into()))
    );
    assert_eq!(
        run(&["--resume", "--undo"]),
        Err(CliError::Conflict("--resume".into(), "--undo".into()))
    );
    assert_eq!(
        run(&["--worker", r"C:\a.json", "--once"]),
        Err(CliError::Conflict(
            "--worker <path>".into(),
            "--once".into()
        ))
    );
    assert_eq!(
        run(&["--worker", "--undo", "--once"]),
        Err(CliError::Conflict(
            "--worker --undo".into(),
            "--once".into()
        ))
    );
    assert_eq!(
        run(&["--undo", "--worker", "--startup"]),
        Err(CliError::Conflict(
            "--worker --undo".into(),
            "--startup".into()
        ))
    );
    assert_eq!(
        run(&["--worker", r"C:\a.json", "--worker", r"C:\b.json"]),
        Err(CliError::Repeated("--worker".into()))
    );
}

#[test]
fn cli_errors_are_std_errors() {
    let err: Box<dyn std::error::Error> = Box::new(CliError::Unknown("--x".into()));
    assert_eq!(err.to_string(), "unknown argument \"--x\"");
    assert_eq!(
        CliError::Conflict("--startup".into(), "--once".into()).to_string(),
        "--startup cannot be used with --once"
    );
    assert_eq!(
        CliError::NotAbsolute("a.json".into()).to_string(),
        "--worker needs an absolute path, not \"a.json\""
    );
}

#[test]
fn the_resume_task_runs_the_worker_in_its_own_mode() {
    let path = r"C:\Users\a\AppData\Local\WinOSRust\runs\r1\selection.json";
    for args in [
        ["--worker", path, "--resume"],
        ["--resume", "--worker", path],
    ] {
        assert_eq!(
            run(&args),
            Ok(Command::Worker(WorkerTask::Resume(PathBuf::from(path))))
        );
    }
    assert_eq!(
        run(&["--worker", "--resume"]),
        Err(CliError::Conflict("--worker".into(), "--resume".into()))
    );
    assert_eq!(
        run(&["--worker", path, "--resume", "--once"]),
        Err(CliError::Conflict(
            "--worker <path> --resume".into(),
            "--once".into()
        ))
    );
}

#[test]
fn the_worker_uninstalls_itself_only_when_asked_together_with_the_flag() {
    assert_eq!(
        run(&["--worker", "--uninstall-self"]),
        Ok(Command::Worker(WorkerTask::UninstallSelf))
    );
    assert_eq!(
        run(&["--uninstall-self", "--worker"]),
        Ok(Command::Worker(WorkerTask::UninstallSelf))
    );
    assert_eq!(
        run(&["--worker", r"C:\a.json", "--uninstall-self"]),
        Err(CliError::Conflict(
            "--worker <path>".into(),
            "--uninstall-self".into()
        ))
    );
    assert_eq!(
        run(&["--worker", "--uninstall-self", "--undo"]),
        Err(CliError::Conflict(
            "--worker --uninstall-self".into(),
            "--undo".into()
        ))
    );
}
