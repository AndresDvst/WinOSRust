const RELEASE: &str = include_str!("../../../.github/workflows/release.yml");
const CI: &str = include_str!("../../../.github/workflows/ci.yml");
const RUN: &str = include_str!("../../../scripts/run.ps1");
const CHECK: &str = include_str!("../../../scripts/check-signature.ps1");
const README: &str = include_str!("../../../README.md");
const SUMS: &str = include_str!("fixtures/SHA256SUMS");

const SIGNPATH: &str = "uses: signpath/github-action-submit-signing-request@";
const CHECK_STEP: &str =
    "run: ./scripts/check-signature.ps1 -Path dist/winosrust.exe -Subject $env:SIGNER";
const GATE: &str = "cargo test -p winosrust-core --test bootstrap --locked -- --ignored";

fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn jobs(workflow: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut inside = false;
    for line in workflow.lines() {
        if !inside {
            inside = line == "jobs:";
            continue;
        }
        let header = line
            .strip_prefix("  ")
            .and_then(|l| l.strip_suffix(':'))
            .filter(|n| {
                !n.is_empty()
                    && n.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            });
        match (header, out.last_mut()) {
            (Some(name), _) => out.push((name.to_owned(), String::new())),
            (None, Some((_, body))) => {
                body.push_str(line);
                body.push('\n');
            }
            (None, None) => {}
        }
    }
    out
}

fn job(jobs: &[(String, String)], name: &str) -> String {
    jobs.iter()
        .find(|(n, _)| n == name)
        .map(|(_, body)| body.clone())
        .unwrap_or_else(|| panic!("release.yml has no {name} job"))
}

fn needs(body: &str) -> Vec<String> {
    let line = body
        .lines()
        .find_map(|l| l.strip_prefix("    needs: "))
        .unwrap_or_default();
    line.trim_matches(|c| c == '[' || c == ']')
        .split(',')
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .collect()
}

fn position(name: &str, body: &str, needle: &str) -> usize {
    body.find(needle)
        .unwrap_or_else(|| panic!("{name} is missing {needle:?}"))
}

fn run_ps1_hashes(sums: &str) -> Vec<&str> {
    sums.lines()
        .filter_map(|line| {
            let (hash, rest) = line.split_at_checked(64)?;
            (hash.bytes().all(|b| b.is_ascii_hexdigit())
                && matches!(rest, "  winosrust.exe" | " *winosrust.exe"))
            .then_some(hash)
        })
        .collect()
}

#[test]
fn every_action_is_pinned_to_a_full_commit_and_checkout_keeps_no_token() {
    for (name, workflow) in [("release.yml", lf(RELEASE)), ("ci.yml", lf(CI))] {
        let uses: Vec<&str> = workflow
            .lines()
            .filter_map(|l| {
                l.trim_start()
                    .trim_start_matches("- ")
                    .strip_prefix("uses: ")
            })
            .collect();
        assert!(!uses.is_empty(), "{name}");
        for action in uses {
            let (path, sha) = action
                .split_once('@')
                .unwrap_or_else(|| panic!("{name}: {action} has no ref"));
            assert!(
                !path.starts_with('.') && path.split('/').count() >= 2,
                "{name}: {action}"
            );
            assert!(
                sha.len() == 40 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "{name}: {action} is not pinned to a full commit"
            );
        }
        let checkouts = workflow.matches("uses: actions/checkout@").count();
        assert!(checkouts > 0, "{name}");
        assert_eq!(
            workflow.matches("persist-credentials: false").count(),
            checkouts,
            "{name}"
        );
    }
}

#[test]
fn only_a_v_tag_push_publishes_and_a_manual_run_is_a_dry_run() {
    let release = lf(RELEASE);
    assert!(
        release.contains("\non:\n  push:\n    tags:\n      - 'v*'\n  workflow_dispatch:\n\n"),
        "release.yml must run on v* tags and on a manual dry run only"
    );
    for trigger in [
        "branches",
        "pull_request",
        "workflow_call",
        "schedule",
        "workflow_run",
    ] {
        assert!(!release.contains(trigger), "{trigger}");
    }
    let jobs = jobs(&release);
    let publish = job(&jobs, "publish");
    assert!(publish.contains("    if: github.event_name == 'push'\n"));
    assert!(publish.contains("--verify-tag"));
}

#[test]
fn contents_write_is_granted_only_to_the_publish_job() {
    let release = lf(RELEASE);
    assert!(release.contains("\npermissions:\n  contents: read\n\n"));
    assert_eq!(release.matches(": write").count(), 1);
    assert!(!release.contains("write-all") && !release.contains("read-all"));
    let jobs = jobs(&release);
    assert_eq!(
        jobs.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["build", "sign", "source", "publish"]
    );
    for (name, body) in &jobs {
        assert_eq!(
            body.contains("      contents: write\n"),
            name == "publish",
            "{name}"
        );
    }
    let publish = job(&jobs, "publish");
    assert!(publish.contains("    permissions:\n      contents: write\n    steps:\n"));
    assert!(!publish.contains("actions/checkout@"));
}

#[test]
fn publishing_waits_for_the_signature_check() {
    let release = lf(RELEASE);
    let jobs = jobs(&release);
    let sign = job(&jobs, "sign");
    let publish = job(&jobs, "publish");
    assert!(needs(&publish).contains(&"sign".to_owned()), "{publish}");
    assert!(sign.contains("    runs-on: windows-latest\n"));

    let require = position("sign", &sign, "throw 'SignPath is not configured");
    let signpath = position("sign", &sign, SIGNPATH);
    let check = position("sign", &sign, CHECK_STEP);
    let upload = position("sign", &sign, "name: winosrust-exe\n");
    assert!(require < signpath && signpath < check && check < upload);

    let before = &sign[..require];
    let step = before.rfind("      - ").expect("require step");
    assert!(before[step..].contains("if: github.event_name == 'push'\n"));
    for name in [
        "vars.SIGNPATH_ORGANIZATION_ID",
        "secrets.SIGNPATH_API_TOKEN != ''",
    ] {
        assert!(before[step..].contains(name), "{name}");
    }
    let step = sign[..signpath].rfind("      - ").expect("signpath step");
    assert!(
        sign[step..signpath]
            .contains("if: github.event_name == 'push' && vars.SIGNPATH_ORGANIZATION_ID != ''\n")
    );
    let step = sign[..check].rfind("      - ").expect("check step");
    assert!(sign[step..check].contains("if: github.event_name == 'push'\n"));
    assert!(sign[step..check].contains("SIGNER: ${{ vars.WINOSRUST_SIGNER }}"));

    let unsigned = position("sign", &sign, "name: unsigned\n");
    let step = sign[..unsigned].rfind("      - ").expect("dry run step");
    assert!(sign[step..unsigned].contains("if: github.event_name != 'push'\n"));

    assert!(publish.contains("name: winosrust-exe\n"));
    assert!(!publish.contains("name: unsigned"));
}

#[test]
fn the_build_runs_the_ci_checks_and_the_release_gate_first() {
    let release = lf(RELEASE);
    let ci = lf(CI);
    let jobs = jobs(&release);
    let build = job(&jobs, "build");
    assert!(build.contains("    runs-on: windows-latest\n"));
    let mut last = position("build", &build, "run: rustup toolchain install");
    for command in [
        "cargo fmt --all --check",
        "cargo clippy --workspace --all-targets --locked -- -D warnings",
        "cargo test --workspace --locked",
    ] {
        assert!(ci.contains(&format!("run: {command}\n")), "{command}");
        let at = position("build", &build, &format!("run: {command}\n"));
        assert!(last < at, "{command}");
        last = at;
    }
    let gate = position("build", &build, GATE);
    let compile = position(
        "build",
        &build,
        "run: cargo build --release --locked -p winosrust-app\n",
    );
    assert!(last < gate && gate < compile);
    assert!(build[..gate].contains("if: github.event_name == 'push'\n"));
    assert!(README.contains("cargo test -p winosrust-core --test bootstrap -- --ignored"));
    let tag = position("build", &build, "\"v$Version\"");
    assert!(tag < position("build", &build, "run: cargo fmt --all --check"));
    assert!(!release.contains("rust-cache"));
}

#[test]
fn sha256sums_is_written_in_the_format_run_ps1_reads() {
    assert!(RUN.contains("$_ -match '^([0-9A-Fa-f]{64}) [ *]winosrust\\.exe$'"));
    assert!(RUN.contains("if ($Expected.Count -ne 1) { throw"));
    assert_eq!(
        run_ps1_hashes(SUMS),
        ["9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"]
    );
    assert!(run_ps1_hashes(&format!("{SUMS}{SUMS}")).len() == 2);
    assert!(run_ps1_hashes("9f86d081  winosrust.exe").is_empty());

    let release = lf(RELEASE);
    let jobs = jobs(&release);
    let publish = job(&jobs, "publish");
    let sums = position(
        "publish",
        &publish,
        "sha256sum winosrust.exe \"$src\" > SHA256SUMS\n",
    );
    let create = position("publish", &publish, "gh release create \"$TAG\"");
    assert!(sums < create);
    assert!(publish[create..].contains(" winosrust.exe SHA256SUMS \"$src\"\n"));
}

#[test]
fn the_release_carries_the_gpl_source_of_its_tag() {
    let release = lf(RELEASE);
    let jobs = jobs(&release);
    let source = job(&jobs, "source");
    let publish = job(&jobs, "publish");
    let archive = position("source", &source, "git archive --format=tar HEAD");
    let vendor = position(
        "source",
        &source,
        "cargo vendor --locked --versioned-dirs vendor",
    );
    let tar = position("source", &source, "-czf \"dist/$name.tar.gz\"");
    assert!(archive < vendor && vendor < tar);
    assert!(source.contains("name=\"winosrust-$VERSION-src\""));
    assert!(needs(&publish).contains(&"source".to_owned()));
    assert!(publish.contains("src=\"winosrust-$VERSION-src.tar.gz\""));
    assert!(publish.contains("$SERVER/$REPO/tree/$TAG"));
    assert!(publish.contains("GPL-3.0"));
}

#[test]
fn check_signature_wants_a_valid_timestamped_signature_from_the_expected_signer() {
    assert!(CHECK.is_ascii() && !CHECK.contains('\t'));
    let order = [
        "$ErrorActionPreference = 'Stop'",
        "Set-StrictMode -Version Latest",
        "$Signature = Get-AuthenticodeSignature -LiteralPath $Path",
        "if ($Signature.Status -ne 'Valid') { throw",
        "if ($Signature.SignerCertificate.Subject -notlike $Subject) { throw",
        "if (-not $Signature.TimeStamperCertificate) { throw",
        "if ((Get-Item -LiteralPath $Path).VersionInfo.ProductName -ne 'WinOSRust') { throw",
    ];
    let mut last = 0;
    for needle in order {
        let at = position("check-signature.ps1", CHECK, needle);
        assert!(last <= at, "{needle}");
        last = at;
    }
    assert!(CHECK.contains("[Parameter(Mandatory = $true)][string]$Subject"));
    let lower = CHECK.to_ascii_lowercase();
    for banned in ["invoke-expression", "iex ", "http", "add-type"] {
        assert!(!lower.contains(banned), "{banned}");
    }
}

#[test]
fn the_readme_explains_the_signpath_setup_in_both_languages() {
    for needle in [
        "SIGNPATH_ORGANIZATION_ID",
        "SIGNPATH_API_TOKEN",
        "WINOSRUST_SIGNER",
        "cargo vendor",
        "git tag v",
    ] {
        assert!(
            README.matches(needle).count() >= 2,
            "README needs {needle} in Spanish and English"
        );
    }
    assert!(!README.contains("release.yml` (M11) lo ejecutará"));
    assert!(!README.contains("release.yml` (M11) will run it"));
}
