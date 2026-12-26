#![cfg(unix)]

use std::time::{Duration, Instant};

use winosrust_core::args::Cmd;
use winosrust_worker::process::{ProcessRunner, Runner};

fn sh(script: &str) -> Cmd {
    Cmd {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
    }
}

#[test]
fn the_exit_code_and_the_last_lines_are_kept() {
    let mut runner = ProcessRunner { tail: 3 };
    let out = runner
        .run(
            &sh("echo one; echo two; echo; echo three; echo four; exit 7"),
            Duration::from_secs(10),
        )
        .expect("run");
    assert_eq!(out.code, Some(7));
    assert!(!out.timed_out);
    assert_eq!(out.tail, ["two", "three", "four"]);
    let err = runner
        .run(&sh("echo oops >&2; exit 1"), Duration::from_secs(10))
        .expect("run");
    assert_eq!((err.code, err.tail), (Some(1), vec!["oops".to_string()]));
}

#[test]
fn a_command_that_runs_too_long_is_killed() {
    let mut runner = ProcessRunner { tail: 3 };
    let start = Instant::now();
    let out = runner
        .run(&sh("echo started; sleep 30"), Duration::from_millis(300))
        .expect("run");
    assert!(out.timed_out);
    assert_eq!(out.code, None);
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(out.tail, ["started"]);
}

#[test]
fn a_missing_program_is_an_error() {
    let mut runner = ProcessRunner { tail: 3 };
    let missing = Cmd {
        program: "/no/such/program".into(),
        args: vec![],
    };
    assert!(runner.run(&missing, Duration::from_secs(1)).is_err());
}
