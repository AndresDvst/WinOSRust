const RELEASE: &str = include_str!("../../../.github/workflows/release.yml");
const CI: &str = include_str!("../../../.github/workflows/ci.yml");
const RUN: &str = include_str!("../../../scripts/run.ps1");
const CHECK: &str = include_str!("../../../scripts/check-signature.ps1");
const README: &str = include_str!("../../../README.md");
const README_EN: &str = include_str!("../../../docs/README.en.md");
const RELEASING: &str = include_str!("../../../docs/releasing.md");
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
    assert!(sign.starts_with(
        "    needs: build\n    if: github.event_name == 'push'\n    environment: release\n    runs-on: windows-latest\n"
    ));
    assert!(sign.contains("      sha256: ${{ steps.hash.outputs.sha256 }}\n"));

    let require = position("sign", &sign, "throw 'SignPath is not configured");
    let signpath = position("sign", &sign, SIGNPATH);
    let check = position("sign", &sign, CHECK_STEP);
    let hash = position("sign", &sign, "      - id: hash\n");
    let upload = position("sign", &sign, "name: winosrust-exe\n");
    assert!(require < signpath && signpath < check && check < hash && hash < upload);

    let step = sign[..require].rfind("      - ").expect("require step");
    for name in [
        "vars.SIGNPATH_ORGANIZATION_ID",
        "secrets.SIGNPATH_API_TOKEN != ''",
    ] {
        assert!(sign[step..require].contains(name), "{name}");
    }
    let step = sign[..signpath].rfind("      - ").expect("signpath step");
    assert!(sign[step..signpath].contains("if: vars.SIGNPATH_ORGANIZATION_ID != ''\n"));
    let step = sign[..check].rfind("      - ").expect("check step");
    assert!(sign[step..check].contains("SIGNER: ${{ vars.WINOSRUST_SIGNER }}"));
    assert!(sign[hash..upload].contains(
        "(Get-FileHash -Algorithm SHA256 -LiteralPath dist/winosrust.exe).Hash.ToLowerInvariant()"
    ));
    assert!(!sign.contains("name: unsigned"));
    assert_eq!(release.matches("environment:").count(), 1);

    assert!(publish.contains("name: winosrust-exe\n          path: exe\n"));
    assert!(publish.contains("name: source\n          path: src\n"));
    assert!(!publish.contains("name: unsigned"));
    assert!(publish.contains("EXE_SHA256: ${{ needs.sign.outputs.sha256 }}\n"));
    let verify = position(
        "publish",
        &publish,
        "if [ \"$actual\" != \"$EXE_SHA256\" ]; then",
    );
    let sums = position("publish", &publish, "> SHA256SUMS\n");
    assert!(verify < sums);
    assert!(
        publish[..verify].contains("actual=\"$(sha256sum exe/winosrust.exe | cut -d ' ' -f 1)\"")
    );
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
    assert!(RELEASING.contains("cargo test -p winosrust-core --test bootstrap -- --ignored"));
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
    let upload = position(
        "source",
        &source,
        "name: source\n          path: dist/winosrust-*-src.tar.gz\n",
    );
    assert!(archive < vendor && vendor < tar && tar < upload);
    assert!(source.contains("name=\"winosrust-$VERSION-src\""));
    assert!(needs(&publish).contains(&"source".to_owned()));
    assert!(publish.contains("src=\"winosrust-$VERSION-src.tar.gz\""));
    assert!(publish.contains("$SERVER/$REPO/tree/$TAG"));
    assert!(publish.contains("GPL-3.0"));
}

fn subject_is_exact(subject: &str) -> bool {
    subject.strip_prefix("CN=").is_some_and(|rest| {
        let cn = rest.split(',').next().unwrap_or_default();
        !cn.is_empty() && !cn.contains(['*', '?', '['])
    })
}

fn readme_signer_examples() -> Vec<&'static str> {
    [
        ("`WINOSRUST_SIGNER` es el sujeto exacto", "por ejemplo `"),
        ("`WINOSRUST_SIGNER` is the exact", "for example `"),
    ]
    .into_iter()
    .map(|(step, lead)| {
        let at = RELEASING.find(step).expect(step);
        let start = RELEASING[at..].find(lead).expect(lead) + at + lead.len();
        &RELEASING[start..start + RELEASING[start..].find('`').expect("closing tick")]
    })
    .collect()
}

#[test]
fn check_signature_wants_a_valid_timestamped_signature_from_exactly_the_expected_signer() {
    assert!(CHECK.is_ascii() && !CHECK.contains('\t'));
    let order = [
        "$ErrorActionPreference = 'Stop'",
        "Set-StrictMode -Version Latest",
        "if ($Subject -notmatch '^CN=[^*?\\[]+(,|$)') { throw",
        "$Signature = Get-AuthenticodeSignature -LiteralPath $Path",
        "if ($Signature.Status -ne 'Valid') { throw",
        "if ($Signature.SignerCertificate.Subject -cne $Subject) { throw",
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
    for banned in [
        "invoke-expression",
        "iex ",
        "http",
        "add-type",
        "-like",
        "-notlike",
    ] {
        assert!(!lower.contains(banned), "{banned}");
    }
}

#[test]
fn the_documented_signer_is_exact_and_matches_the_signer_run_ps1_accepts() {
    assert!(subject_is_exact(
        "CN=SignPath Foundation, O=SignPath Foundation"
    ));
    assert!(subject_is_exact("CN=SignPath Foundation"));
    for loose in [
        "CN=SignPath*",
        "CN=",
        "O=SignPath Foundation",
        "CN=Sign?ath, O=x",
        "CN=[a], O=x",
    ] {
        assert!(!subject_is_exact(loose), "{loose}");
    }
    let signer = RUN
        .lines()
        .find_map(|l| l.trim().strip_prefix("$Signer = '"))
        .and_then(|l| l.strip_suffix('\''))
        .expect("run.ps1 $Signer");
    let prefix = signer
        .strip_suffix('*')
        .expect("run.ps1 $Signer ends with *");
    assert!(!prefix.contains(['*', '?', '[']));
    let examples = readme_signer_examples();
    assert_eq!(examples[0], examples[1]);
    for example in examples {
        assert!(subject_is_exact(example), "{example}");
        assert!(
            example.starts_with(prefix),
            "{example} does not match {signer}"
        );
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
            RELEASING.matches(needle).count() >= 2,
            "docs/releasing.md needs {needle} in Spanish and English"
        );
    }
    for needle in [
        "el entorno `release`",
        "the `release` environment",
        "revisor obligatorio",
        "required reviewer",
        "aparece en el error de `check-signature.ps1` y en SignPath",
        "shows in the `check-signature.ps1` error and in SignPath",
    ] {
        assert!(
            RELEASING.contains(needle),
            "docs/releasing.md must say {needle:?}"
        );
    }
    for doc in [README, README_EN, RELEASING] {
        assert!(!doc.contains("release.yml` (M11) lo ejecutará"));
        assert!(!doc.contains("release.yml` (M11) will run it"));
        assert!(!doc.contains("se compara con `-like`") && !doc.contains("matched with `-like`"));
    }
    for page in [README, README_EN] {
        assert!(page.contains("\n## Code signing policy\n"));
        assert!(page.contains(
            "Free code signing provided by SignPath.io, certificate by SignPath Foundation"
        ));
    }
}
