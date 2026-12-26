use std::ffi::OsString;

use winosrust_core::cli::{Command, parse};

const RUN: &str = include_str!("../../../scripts/run.ps1");
const REVERT: &str = include_str!("../../../scripts/revert.ps1");
const README: &str = include_str!("../../../README.md");
const RELEASE: &str = "https://github.com/AndresDvst/WinOSRust/releases/latest/download";

fn scripts() -> [(&'static str, &'static str, Command); 2] {
    [
        ("run.ps1", RUN, Command::Once),
        ("revert.ps1", REVERT, Command::Undo),
    ]
}

fn split(script: &str) -> (&str, &str) {
    let script = script.trim_end();
    script.rsplit_once('\n').unwrap_or(("", script))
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

#[test]
fn both_scripts_share_one_body_and_differ_only_in_the_flag() {
    let (run_body, run_call) = split(RUN);
    let (revert_body, revert_call) = split(REVERT);
    assert!(!run_body.trim().is_empty(), "run.ps1 has no body");
    assert_eq!(run_body, revert_body);
    assert_eq!(run_call.trim(), "} '--once'");
    assert_eq!(revert_call.trim(), "} '--undo'");
}

#[test]
fn the_flag_each_script_passes_is_the_one_cli_parses_for_its_mode() {
    for (name, script, command) in scripts() {
        let (_, call) = split(script);
        let flags: Vec<&str> = call
            .split('\'')
            .filter(|part| part.starts_with("--"))
            .collect();
        assert_eq!(flags.len(), 1, "{name}: {call}");
        assert_eq!(
            parse([OsString::from(flags[0])]),
            Ok(command),
            "{name}: {}",
            flags[0]
        );
    }
}

#[test]
fn downloads_come_only_from_the_latest_release_over_tls_1_2() {
    for (name, script, _) in scripts() {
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
            script.contains("\"$Release/winosrust.exe\"")
                && script.contains("\"$Release/SHA256SUMS\""),
            "{name}"
        );
    }
}

#[test]
fn the_exe_runs_only_after_its_hash_and_signature_are_checked() {
    for (name, script, _) in scripts() {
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
}

#[test]
fn an_unsigned_exe_passes_only_while_the_signature_switch_is_off() {
    for (name, script, _) in scripts() {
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

#[test]
fn nothing_downloaded_is_evaluated_as_code() {
    for (name, script, _) in scripts() {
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
}

#[test]
fn the_exe_lives_in_a_guarded_folder_of_local_app_data_and_only_our_files_are_removed() {
    for (name, script, _) in scripts() {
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
        let dispose = position(name, script, "if ($Guard) { $Guard.Dispose() }");
        let gate = position(name, script, "if ($Checked) {");
        let files = position(
            name,
            script,
            "foreach ($File in $Exe, $Sums, $Lock) { Remove-Item -LiteralPath $File -Force",
        );
        let delete = position(name, script, "[IO.Directory]::Delete($Dir)");
        assert!(base < empty && empty < dir && dir < create, "{name}");
        assert!(
            create < guard && guard < reparse && reparse < checked,
            "{name}"
        );
        assert!(checked < download && download < finally, "{name}");
        assert!(
            finally < dispose && dispose < gate && gate < files && files < delete,
            "{name}"
        );
        assert!(!script.contains("-Recurse"), "{name}");
        assert!(!script.contains("GetTempPath"), "{name}");
        assert!(
            !script.contains("[IO.Directory]::Delete($Dir, $true)"),
            "{name}"
        );
        assert!(!script.contains("-RunAsAdministrator"), "{name}");
        assert!(!script.contains("-Verb RunAs"), "{name}");
    }
}

#[test]
fn a_local_source_comes_only_from_the_process_command_line_and_a_fixed_drive() {
    for (name, script, _) in scripts() {
        assert!(
            script.starts_with("& {\n"),
            "{name} must not leak into the caller"
        );
        assert!(!script.contains("param([string]$From"), "{name}");
        assert!(!script.contains("$args"), "{name}");
        assert!(!script.contains("$MyInvocation"), "{name}");
        let argv = position(name, script, "$Argv = [Environment]::GetCommandLineArgs()");
        let index = position(name, script, "$At = [Array]::IndexOf($Argv, '-From')");
        let from = position(name, script, "$From = $Argv[$At + 1]");
        let check = position(
            name,
            script,
            "if ($From -notmatch '^[A-Za-z]:\\\\' -or [IO.DriveInfo]::new($From.Substring(0, 1)).DriveType -ne 'Fixed' -or -not (Test-Path -LiteralPath $From -PathType Container)) {",
        );
        let copy = position(name, script, "Copy-Item -LiteralPath");
        assert!(
            argv < index && index < from && from < check && check < copy,
            "{name}"
        );
        assert!(script.contains("if ($At -ge 0) {"), "{name}");
    }
}

#[test]
fn scripts_are_ascii_without_personal_paths_so_any_powershell_reads_them_alike() {
    for (name, script, _) in scripts() {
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
}

#[test]
fn the_readme_commands_point_at_the_release_scripts() {
    for name in ["run.ps1", "revert.ps1"] {
        let command = format!("irm {RELEASE}/{name} | iex");
        assert!(
            README.matches(&command).count() >= 2,
            "README needs {command} in Spanish and English"
        );
    }
}

#[test]
fn the_readme_promises_only_what_is_built_and_names_the_release_gate() {
    assert!(!README.contains("SmartScreen"));
    assert!(
        README
            .matches("cargo test -p winosrust-core --test bootstrap -- --ignored")
            .count()
            >= 2
    );
    for promise in ["llega en M5", "llega en M8", "coming in M5", "coming in M8"] {
        assert!(README.contains(promise), "README must say {promise:?}");
    }
}
