#![cfg(unix)]

use std::time::{Duration, Instant};

use winosrust_core::args::Cmd;
use winosrust_worker::process::{LINE, ProcessRunner, Runner};

fn sh(script: &str) -> Cmd {
    Cmd {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
    }
}

#[test]
fn the_exit_code_and_the_last_lines_are_kept() {
    let mut runner = ProcessRunner { tail: 3, dir: None };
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
    let mut runner = ProcessRunner { tail: 3, dir: None };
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
    let mut runner = ProcessRunner { tail: 3, dir: None };
    let missing = Cmd {
        program: "/no/such/program".into(),
        args: vec![],
    };
    assert!(runner.run(&missing, Duration::from_secs(1)).is_err());
}

#[test]
fn carriage_returns_split_lines_and_long_lines_are_cut() {
    let mut runner = ProcessRunner { tail: 4, dir: None };
    let out = runner
        .run(
            &sh("printf '10%%\\r50%%\\r100%%\\r\\nok\\n'; head -c 100000 /dev/zero | tr '\\0' x"),
            Duration::from_secs(10),
        )
        .expect("run");
    assert_eq!(
        out.tail.len(),
        4,
        "{:?}",
        out.tail.iter().map(String::len).collect::<Vec<_>>()
    );
    assert_eq!(out.tail[..3], ["50%", "100%", "ok"]);
    assert_eq!(out.tail[3], "x".repeat(LINE));
}

#[test]
fn the_command_runs_in_the_given_folder() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let mut runner = ProcessRunner {
        tail: 1,
        dir: Some(dir.clone()),
    };
    let out = runner
        .run(&sh("pwd -P"), Duration::from_secs(10))
        .expect("run");
    let want = dir.canonicalize().expect("canonical");
    assert_eq!(out.tail, [want.display().to_string()]);
}
