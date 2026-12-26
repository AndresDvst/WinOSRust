#![cfg(unix)]

use std::time::{Duration, Instant};

use winosrust_core::args::{Cmd, SystemRoot, curl_response};
use winosrust_worker::process::{Folders, LINE, ProcessRunner, Runner, clean_env};

fn sh(script: &str) -> Cmd {
    Cmd {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
    }
}

#[test]
fn the_exit_code_and_the_last_lines_are_kept() {
    let mut runner = ProcessRunner {
        tail: 3,
        dir: None,
        env: None,
        kill_on_close: false,
    };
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
    let mut runner = ProcessRunner {
        tail: 3,
        dir: None,
        env: None,
        kill_on_close: false,
    };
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
    let mut runner = ProcessRunner {
        tail: 3,
        dir: None,
        env: None,
        kill_on_close: false,
    };
    let missing = Cmd {
        program: "/no/such/program".into(),
        args: vec![],
    };
    assert!(runner.run(&missing, Duration::from_secs(1)).is_err());
}

#[test]
fn carriage_returns_split_lines_and_long_lines_are_cut() {
    let mut runner = ProcessRunner {
        tail: 4,
        dir: None,
        env: None,
        kill_on_close: false,
    };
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
        env: None,
        kill_on_close: false,
    };
    let out = runner
        .run(&sh("pwd -P"), Duration::from_secs(10))
        .expect("run");
    let want = dir.canonicalize().expect("canonical");
    assert_eq!(out.tail, [want.display().to_string()]);
}

#[test]
fn a_clean_environment_replaces_everything_the_parent_had() {
    let mut runner = ProcessRunner {
        tail: 1,
        dir: None,
        env: Some(vec![("WINOSRUST_ONLY".into(), "yes".into())]),
        kill_on_close: false,
    };
    let out = runner
        .run(
            &sh("echo \"$WINOSRUST_ONLY|$HOME|$CARGO|$PSModulePath\""),
            Duration::from_secs(10),
        )
        .expect("run");
    assert_eq!(out.tail, ["yes|||"]);
}

#[test]
fn the_worker_environment_comes_only_from_known_folders() {
    let folders = Folders {
        system_root: SystemRoot::new(r"C:\Windows\").expect("root"),
        program_data: r"C:\ProgramData".into(),
        program_files: r"C:\Program Files".into(),
        program_files_x86: r"C:\Program Files (x86)".into(),
        profile: r"C:\Users\ana".into(),
        app_data: r"C:\Users\ana\AppData\Roaming".into(),
        local_app_data: r"C:\Users\ana\AppData\Local".into(),
        temp: r"C:\ProgramData\WinOSRust\temp".into(),
        common_files: r"C:\Program Files\Common Files".into(),
        common_files_x86: r"C:\Program Files (x86)\Common Files".into(),
        public: r"C:\Users\Public".into(),
        user_name: "ana".into(),
        user_domain: "PC-ANA".into(),
        computer_name: "PC-ANA".into(),
    };
    let env = clean_env(&folders);
    let get = |k: &str| {
        env.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(get("SystemRoot"), Some(r"C:\Windows"));
    assert_eq!(get("windir"), Some(r"C:\Windows"));
    assert_eq!(get("SystemDrive"), Some("C:"));
    assert_eq!(get("ComSpec"), Some(r"C:\Windows\System32\cmd.exe"));
    assert_eq!(
        get("PATH"),
        Some(
            r"C:\Windows\System32;C:\Windows\System32\Wbem;C:\Windows\System32\WindowsPowerShell\v1.0"
        )
    );
    assert!(get("PATHEXT").is_some_and(|p| p.starts_with(".COM;.EXE")));
    assert_eq!(get("ProgramData"), Some(r"C:\ProgramData"));
    assert_eq!(get("ProgramFiles"), Some(r"C:\Program Files"));
    assert_eq!(get("ProgramW6432"), Some(r"C:\Program Files"));
    assert_eq!(get("ProgramFiles(x86)"), Some(r"C:\Program Files (x86)"));
    assert_eq!(get("TEMP"), Some(r"C:\ProgramData\WinOSRust\temp"));
    assert_eq!(get("TMP"), get("TEMP"));
    assert_eq!(get("USERPROFILE"), Some(r"C:\Users\ana"));
    assert_eq!(
        get("CommonProgramFiles"),
        Some(r"C:\Program Files\Common Files")
    );
    assert_eq!(get("CommonProgramW6432"), get("CommonProgramFiles"));
    assert_eq!(
        get("CommonProgramFiles(x86)"),
        Some(r"C:\Program Files (x86)\Common Files")
    );
    assert_eq!(get("ALLUSERSPROFILE"), Some(r"C:\ProgramData"));
    assert_eq!(get("PUBLIC"), Some(r"C:\Users\Public"));
    assert_eq!(get("HOMEDRIVE"), Some("C:"));
    assert_eq!(get("HOMEPATH"), Some(r"\Users\ana"));
    assert_eq!(get("USERNAME"), Some("ana"));
    assert_eq!(get("USERDOMAIN"), Some("PC-ANA"));
    assert_eq!(get("COMPUTERNAME"), Some("PC-ANA"));
    let mut names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
    names.sort_unstable();
    let mut want = vec![
        "ALLUSERSPROFILE",
        "APPDATA",
        "COMPUTERNAME",
        "ComSpec",
        "CommonProgramFiles",
        "CommonProgramFiles(x86)",
        "CommonProgramW6432",
        "HOMEDRIVE",
        "HOMEPATH",
        "LOCALAPPDATA",
        "NUMBER_OF_PROCESSORS",
        "OS",
        "PATH",
        "PATHEXT",
        "PROCESSOR_ARCHITECTURE",
        "PUBLIC",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "SystemDrive",
        "SystemRoot",
        "TEMP",
        "TMP",
        "USERDOMAIN",
        "USERNAME",
        "USERPROFILE",
        "windir",
    ];
    want.sort_unstable();
    assert_eq!(names, want);
    for absent in [
        "PSModulePath",
        "COR_ENABLE_PROFILING",
        "COR_PROFILER_PATH",
        "COR_PROFILER",
        "PSExecutionPolicyPreference",
        "OneDrive",
    ] {
        assert_eq!(get(absent), None, "{absent}");
    }
    let mut keys: Vec<String> = env.iter().map(|(k, _)| k.to_ascii_lowercase()).collect();
    keys.sort();
    let all = keys.len();
    keys.dedup();
    assert_eq!(keys.len(), all);
}

#[test]
fn a_redirect_longer_than_a_log_line_survives_through_the_header_file() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("long-redirect");
    std::fs::create_dir_all(&dir).expect("dir");
    let headers = dir.join("a.headers");
    let long = format!(
        "https://objects.githubusercontent.com/a?sig={}",
        "b".repeat(1200)
    );
    let mut runner = ProcessRunner {
        tail: 3,
        dir: None,
        env: None,
        kill_on_close: false,
    };
    let script = format!(
        "printf 'HTTP/1.1 302 Found\\r\\nLocation: {long}\\r\\n\\r\\n' > '{}'; echo '{long}'",
        headers.display()
    );
    let out = runner
        .run(&sh(&script), Duration::from_secs(10))
        .expect("run");
    assert_eq!(out.code, Some(0));
    assert_eq!(out.tail[0].len(), LINE);
    let text = std::fs::read_to_string(&headers).expect("headers");
    assert_eq!(curl_response(&text), Some((302, Some(long))));
}
