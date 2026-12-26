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
    assert_eq!(run_call.trim(), "} $From '--once'");
    assert_eq!(revert_call.trim(), "} $From '--undo'");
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
        let tls = position(name, script, "[Net.SecurityProtocolType]::Tls12");
        let download = position(name, script, "Invoke-WebRequest");
        assert!(tls < download, "{name} sets TLS 1.2 after downloading");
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
        let start = position(name, script, "Start-Process -FilePath $Exe");
        let release = position(name, script, "$Stream.Dispose()");
        assert!(sums < open && open < hash && hash < compare, "{name}");
        assert!(
            compare < signature && signature < start && start < release,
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
fn the_exe_lives_in_a_fresh_folder_of_the_users_temp_and_is_removed() {
    for (name, script, _) in scripts() {
        assert!(
            script.contains(
                "$Dir = Join-Path ([IO.Path]::GetTempPath()) ('WinOSRust-' + [Guid]::NewGuid().ToString('N'))"
            ),
            "{name}"
        );
        let create = position(name, script, "New-Item -ItemType Directory -Path $Dir");
        let finally = position(name, script, "} finally {");
        let remove = position(
            name,
            script,
            "Remove-Item -LiteralPath $Dir -Recurse -Force",
        );
        assert!(create < finally && finally < remove, "{name}");
        assert!(!script.contains("-RunAsAdministrator"), "{name}");
        assert!(!script.contains("-Verb RunAs"), "{name}");
    }
}

#[test]
fn a_local_source_must_be_a_drive_folder() {
    for (name, script, _) in scripts() {
        assert!(script.starts_with("param([string]$From)"), "{name}");
        assert!(
            script.contains(
                "if ($From -notmatch '^[A-Za-z]:\\\\' -or -not (Test-Path -LiteralPath $From -PathType Container))"
            ),
            "{name}"
        );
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
