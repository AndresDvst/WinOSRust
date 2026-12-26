use std::ffi::OsString;

use winosrust_core::cli::{Command, parse};

const RUN: &str = include_str!("../../../scripts/run.ps1");
const REVERT: &str = include_str!("../../../scripts/revert.ps1");
const README: &str = include_str!("../../../README.md");
const README_EN: &str = include_str!("../../../docs/README.en.md");
const USAGE: &str = include_str!("../../../docs/usage.md");
const RELEASING: &str = include_str!("../../../docs/releasing.md");
const RELEASE: &str = "https://github.com/AndresDvst/WinOSRust/releases/latest/download";

type Check = fn(&str, &str, &Command);

const CHECKS: [Check; 9] = [
    flag_matches_cli,
    downloads_only_from_the_release,
    runs_only_after_the_checks,
    signature_switch,
    nothing_is_evaluated,
    guarded_folder,
    local_source,
    ascii_without_personal_paths,
    shares_the_body,
];

fn scripts() -> [(&'static str, &'static str, Command); 2] {
    [
        ("run.ps1", RUN, Command::Once),
        ("revert.ps1", REVERT, Command::Undo),
    ]
}

fn crlf(script: &str) -> String {
    script.replace("\r\n", "\n").replace('\n', "\r\n")
}

fn each(check: Check) {
    for (name, script, command) in scripts() {
        check(name, script, &command);
    }
}

fn split(script: &str) -> (Vec<&str>, &str) {
    let mut lines: Vec<&str> = script.lines().collect();
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    let call = lines.pop().unwrap_or_default();
    (lines, call)
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
}

fn position(name: &str, body: &str, needle: &str) -> usize {
    body.find(needle)
        .unwrap_or_else(|| panic!("{name} is missing {needle:?}"))
}

fn shares_the_body(name: &str, script: &str, command: &Command) {
    let (body, call) = split(script);
    let (run_body, _) = split(RUN);
    assert!(body.len() > 1, "{name} has no body");
    assert_eq!(body, run_body, "{name}");
    let flag = if *command == Command::Once {
        "--once"
    } else {
        "--undo"
    };
    assert_eq!(call.trim(), format!("}} '{flag}'"), "{name}");
}

fn flag_matches_cli(name: &str, script: &str, command: &Command) {
    let (_, call) = split(script);
    let flags: Vec<&str> = call
        .split('\'')
        .filter(|part| part.starts_with("--"))
        .collect();
    assert_eq!(flags.len(), 1, "{name}: {call}");
    assert_eq!(
        parse([OsString::from(flags[0])]).as_ref(),
        Ok(command),
        "{name}: {}",
        flags[0]
    );
}

fn downloads_only_from_the_release(name: &str, script: &str, _: &Command) {
    assert!(
        script.contains(&format!("'{RELEASE}'")),
        "{name} must pin the release URL"
    );
    for (i, _) in script.match_indices("http") {
        assert!(
            script[i..].starts_with(RELEASE),
            "{name} has another URL at byte {i}"
        );
    }
    assert!(!script.contains("http://"), "{name}");
    let tls = position(
        name,
        script,
        "if ([int][Net.ServicePointManager]::SecurityProtocol -ne 0) {",
    );
    let tls12 = position(name, script, "[Net.SecurityProtocolType]::Tls12");
    let download = position(name, script, "Invoke-WebRequest");
    assert!(
        tls < tls12 && tls12 < download,
        "{name} sets TLS 1.2 after downloading"
    );
    assert!(
        script.contains("\"$Release/winosrust.exe\"") && script.contains("\"$Release/SHA256SUMS\""),
        "{name}"
    );
}

fn runs_only_after_the_checks(name: &str, script: &str, _: &Command) {
    let sums = position(name, script, "Get-Content -LiteralPath $Sums");
    let open = position(
        name,
        script,
        "[IO.File]::Open($Exe, 'Open', 'Read', 'Read')",
    );
    let hash = position(name, script, "[Security.Cryptography.SHA256]::Create()");
    let compare = position(name, script, "if ($Actual -ne $Expected[0]) { throw");
    let signature = position(name, script, "Get-AuthenticodeSignature -LiteralPath $Exe");
    let product = position(
        name,
        script,
        "(Get-Item -LiteralPath $Exe).VersionInfo.ProductName -ne 'WinOSRust'",
    );
    let start = position(
        name,
        script,
        "Start-Process -FilePath $Exe -ArgumentList $Flag -WorkingDirectory ([Environment]::SystemDirectory)",
    );
    let release = position(name, script, "$Stream.Dispose()");
    assert!(sums < open && open < hash && hash < compare, "{name}");
    assert!(
        compare < signature && signature < product && product < start && start < release,
        "{name}"
    );
    assert!(script.contains("[0-9A-Fa-f]{64}"), "{name}");
    assert!(
        script.contains("if ($Expected.Count -ne 1) { throw"),
        "{name}"
    );
    assert!(script.contains("$ErrorActionPreference = 'Stop'"), "{name}");
}

fn signature_switch(name: &str, script: &str, _: &Command) {
    let switch = script
        .lines()
        .find_map(|line| line.trim().strip_prefix("$RequireSignature = "))
        .unwrap_or_else(|| panic!("{name} has no $RequireSignature switch"));
    assert!(matches!(switch, "$false" | "$true"), "{name}: {switch}");
    assert!(
        script.contains("$Signature.Status -eq 'NotSigned' -and -not $RequireSignature"),
        "{name}"
    );
    assert!(
            script.contains("$Signature.Status -ne 'Valid' -or $Signature.SignerCertificate.Subject -notlike $Signer"),
            "{name}"
        );
    assert!(
        script.contains("$Signer = 'CN=SignPath Foundation,*'"),
        "{name}"
    );
}

#[test]
#[ignore = "release gate: cargo test -p winosrust-core --test bootstrap -- --ignored"]
fn release_requires_signature() {
    for (name, script, _) in scripts() {
        assert!(
            script
                .lines()
                .any(|line| line.trim() == "$RequireSignature = $true"),
            "{name} must require a signature before it is published"
        );
        assert!(!script.contains("$RequireSignature = $false"), "{name}");
    }
}

fn nothing_is_evaluated(name: &str, script: &str, _: &Command) {
    let lower = script.to_ascii_lowercase();
    for banned in [
        "invoke-expression",
        "invoke-command",
        "scriptblock]::create",
        "add-type",
        "-encodedcommand",
        "downloadstring",
        "invoke-restmethod",
    ] {
        assert!(!lower.contains(banned), "{name} uses {banned}");
    }
    for word in words(script) {
        assert!(!matches!(word.as_str(), "iex" | "irm" | "icm"), "{name}");
    }
    for line in script.lines() {
        let line = line.trim_start();
        assert!(
            !line.starts_with(". ") && !line.starts_with("& $"),
            "{name}: {line}"
        );
    }
}

fn guarded_folder(name: &str, script: &str, _: &Command) {
    let base = position(
        name,
        script,
        "$Base = [Environment]::GetFolderPath('LocalApplicationData')",
    );
    let empty = position(name, script, "if (-not $Base) { throw");
    let dir = position(
        name,
        script,
        "$Dir = Join-Path (Join-Path $Base 'Temp') ('WinOSRust-' + [Guid]::NewGuid().ToString('N'))",
    );
    let create = position(
        name,
        script,
        "$null = New-Item -ItemType Directory -Path $Dir",
    );
    let guard = position(
        name,
        script,
        "$Guard = [IO.File]::Open($Lock, 'CreateNew', 'ReadWrite', 'None')",
    );
    let reparse = position(
        name,
        script,
        "if ((Get-Item -LiteralPath $Dir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw",
    );
    let checked = position(name, script, "$Checked = $true");
    let download = position(name, script, "Invoke-WebRequest");
    let finally = position(name, script, "} finally {");
    let stream = position(name, script, "if ($Stream) { $Stream.Dispose() }");
    let files = position(
        name,
        script,
        "if ($Checked) { foreach ($File in $Exe, $Sums) { Remove-Item -LiteralPath $File -Force -ErrorAction SilentlyContinue } }",
    );
    let dispose = position(name, script, "if ($Guard) { $Guard.Dispose() }");
    let lock = position(
        name,
        script,
        "Remove-Item -LiteralPath $Lock -Force -ErrorAction SilentlyContinue",
    );
    let delete = position(name, script, "[IO.Directory]::Delete($Dir)");
    assert!(base < empty && empty < dir && dir < create, "{name}");
    assert!(
        create < guard && guard < reparse && reparse < checked,
        "{name}"
    );
    assert!(checked < download && download < finally, "{name}");
    assert!(
        finally < stream && stream < files && files < dispose && dispose < lock && lock < delete,
        "{name} must delete the exe and SHA256SUMS before it lets go of the folder"
    );
    assert!(script[dispose..lock].contains("if ($Checked) {"), "{name}");
    assert!(!script.contains("-Recurse"), "{name}");
    assert!(!script.contains("GetTempPath"), "{name}");
    assert!(
        !script.contains("[IO.Directory]::Delete($Dir, $true)"),
        "{name}"
    );
    assert!(!script.contains("-RunAsAdministrator"), "{name}");
    assert!(!script.contains("-Verb RunAs"), "{name}");
}

fn local_source(name: &str, script: &str, _: &Command) {
    assert_eq!(
        script.lines().next(),
        Some("& {"),
        "{name} must not leak into the caller"
    );
    assert!(!script.contains("param([string]$From"), "{name}");
    assert!(!script.contains("$args"), "{name}");
    assert!(!script.contains("$MyInvocation"), "{name}");
    let argv = position(name, script, "$Argv = [Environment]::GetCommandLineArgs()");
    let index = position(
        name,
        script,
        "$At = @(0..($Argv.Count - 1) | Where-Object { $Argv[$_] -eq '-From' -or $Argv[$_] -like '-From:*' })",
    );
    let twice = position(name, script, "if ($At.Count -gt 1) { throw");
    let once = position(name, script, "if ($At.Count -eq 1) {");
    let from = position(
        name,
        script,
        "$From = if ($Argv[$At[0]] -eq '-From') { $Argv[$At[0] + 1] } else { $Argv[$At[0]].Substring(6) }",
    );
    let check = position(
        name,
        script,
        "if ($From -notmatch '^[A-Za-z]:\\\\' -or [IO.DriveInfo]::new($From.Substring(0, 1)).DriveType -ne 'Fixed' -or -not (Test-Path -LiteralPath $From -PathType Container)) {",
    );
    let copy = position(name, script, "Copy-Item -LiteralPath");
    assert!(
        argv < index
            && index < twice
            && twice < once
            && once < from
            && from < check
            && check < copy,
        "{name}"
    );
    for case_sensitive in ["[Array]::IndexOf", "-ceq", "-clike", "-cmatch"] {
        assert!(!script.contains(case_sensitive), "{name}: {case_sensitive}");
    }
}

fn ascii_without_personal_paths(name: &str, script: &str, _: &Command) {
    assert!(script.is_ascii(), "{name} is not ASCII");
    assert!(!script.contains('\t'), "{name}");
    let lower = script.to_ascii_lowercase();
    for personal in [
        "\\users\\",
        "/home/",
        "documentos",
        "appdata",
        "c:\\",
        "$env:username",
    ] {
        assert!(!lower.contains(personal), "{name} has {personal}");
    }
    assert_eq!(
        lower.matches("andresdvst").count(),
        script.matches(RELEASE).count(),
        "{name} names the owner outside the release URL"
    );
    assert!(!lower.contains("#requires -runasadministrator"), "{name}");
}

#[test]
fn both_scripts_share_one_body_and_differ_only_in_the_flag() {
    each(shares_the_body);
}

#[test]
fn the_flag_each_script_passes_is_the_one_cli_parses_for_its_mode() {
    each(flag_matches_cli);
}

#[test]
fn downloads_come_only_from_the_latest_release_over_tls_1_2() {
    each(downloads_only_from_the_release);
}

#[test]
fn the_exe_runs_only_after_its_hash_and_signature_are_checked() {
    each(runs_only_after_the_checks);
}

#[test]
fn an_unsigned_exe_passes_only_while_the_signature_switch_is_off() {
    each(signature_switch);
}

#[test]
fn nothing_downloaded_is_evaluated_as_code() {
    each(nothing_is_evaluated);
}

#[test]
fn the_exe_lives_in_a_guarded_folder_of_local_app_data_and_only_our_files_are_removed() {
    each(guarded_folder);
}

#[test]
fn a_local_source_comes_only_from_the_process_command_line_and_a_fixed_drive() {
    each(local_source);
}

#[test]
fn scripts_are_ascii_without_personal_paths_so_any_powershell_reads_them_alike() {
    each(ascii_without_personal_paths);
}

#[test]
fn a_crlf_checkout_passes_every_check() {
    for (name, script, command) in scripts() {
        let converted = crlf(script);
        assert!(converted.contains("\r\n"), "{name}");
        assert!(!converted.replace("\r\n", "").contains('\n'), "{name}");
        for check in CHECKS {
            check(&format!("{name} (CRLF)"), &converted, &command);
        }
    }
}

#[test]
fn the_readme_commands_point_at_the_release_scripts() {
    for name in ["run.ps1", "revert.ps1"] {
        let command = format!("irm {RELEASE}/{name} | iex");
        assert!(
            USAGE.matches(&command).count() >= 2,
            "docs/usage.md needs {command} in Spanish and English"
        );
    }
}

#[test]
fn the_readme_promises_only_what_is_built_and_names_the_release_gate() {
    let docs = [README, README_EN, USAGE, RELEASING];
    assert!(!USAGE.contains("SmartScreen") && !RELEASING.contains("SmartScreen"));
    for page in [README, README_EN] {
        for line in page.lines().filter(|l| l.contains("SmartScreen")) {
            assert!(line.contains("avis") || line.contains("warn"), "{line}");
        }
    }
    assert!(
        RELEASING
            .matches("cargo test -p winosrust-core --test bootstrap -- --ignored")
            .count()
            >= 2
    );
    assert!(RELEASING.matches("powershell -File run.ps1 -From").count() >= 2);
    for gone in [
        "solo con `-File`",
        "only with `-File`",
        "llega en M8",
        "coming in M8",
        "código 2",
        "code 2",
        "las apps y el punto de restauración se quedan",
        "apps and the restore point stay",
    ] {
        for doc in docs {
            assert!(!doc.contains(gone), "the docs still say {gone:?}");
        }
    }
    for promise in [
        "seguir después de los reinicios y borrarse al terminar",
        "carrying on after reboots and deleting itself when done",
        "todavía no está hecho",
        "is not done yet",
        "no toca nada hasta que confirmas",
        "changes nothing until you confirm",
        "nunca se ejecuta como administrador",
        "never runs as administrator",
        "otra cuenta de Windows",
        "another Windows account",
    ] {
        assert!(
            USAGE.contains(promise),
            "docs/usage.md must say {promise:?}"
        );
    }
    for promise in ["versiones inmutables", "immutable releases"] {
        assert!(
            RELEASING.contains(promise),
            "docs/releasing.md must say {promise:?}"
        );
    }
}
