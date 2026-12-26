use std::ffi::OsString;

use winosrust_core::cli::{Command, parse};

const BUILD: &str = include_str!("../../../scripts/build-iso.ps1");
const ANSWER: &str = include_str!("../../../iso/autounattend.xml");
const USAGE: &str = include_str!("../../../docs/usage.md");

const STARTUP: &str = "$Startup = '\"%ProgramFiles%\\WinOSRust\\winosrust.exe\" --startup'";
const ADK: &str = "winget install --id Microsoft.WindowsADK -e --override \"/quiet /features OptionId.DeploymentTools\"";

fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn position(body: &str, needle: &str) -> usize {
    body.find(needle)
        .unwrap_or_else(|| panic!("build-iso.ps1 is missing {needle:?}"))
}

fn well_formed(xml: &str) -> Result<usize, String> {
    let mut rest = xml
        .strip_prefix("<?xml version=\"1.0\" encoding=\"utf-8\"?>")
        .ok_or("no XML declaration")?;
    let mut stack: Vec<&str> = Vec::new();
    let mut elements = 0;
    let mut roots = 0;
    while let Some(open) = rest.find('<') {
        let text = &rest[..open];
        if text.contains('>') || text.contains('&') {
            return Err(format!("stray markup in {text:?}"));
        }
        if stack.is_empty() && !text.trim().is_empty() {
            return Err(format!("text outside the root: {text:?}"));
        }
        let close = rest[open..].find('>').ok_or("unclosed tag")? + open;
        let tag = &rest[open + 1..close];
        rest = &rest[close + 1..];
        if tag.contains('<') {
            return Err(format!("unclosed tag {tag:?}"));
        }
        if let Some(name) = tag.strip_prefix('/') {
            match stack.pop() {
                Some(top) if top == name.trim() => continue,
                top => return Err(format!("</{name}> closes {top:?}")),
            }
        }
        if tag.starts_with('!') || tag.starts_with('?') {
            return Err(format!("unexpected <{tag}>"));
        }
        let closed = tag.ends_with('/');
        let inner = tag.trim_end_matches('/');
        let name = inner.split_whitespace().next().ok_or("empty tag")?;
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_' | '.'))
        {
            return Err(format!("bad name {name:?}"));
        }
        if inner.matches('"').count() % 2 != 0 {
            return Err(format!("unbalanced quotes in <{tag}>"));
        }
        if stack.is_empty() {
            roots += 1;
        }
        elements += 1;
        if !closed {
            stack.push(name);
        }
    }
    if !stack.is_empty() {
        return Err(format!("unclosed {stack:?}"));
    }
    if !rest.trim().is_empty() {
        return Err("text after the root".into());
    }
    if roots != 1 {
        return Err(format!("{roots} roots"));
    }
    Ok(elements)
}

fn values<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    xml.match_indices(&open)
        .map(|(i, _)| {
            let start = i + open.len();
            let end = xml[start..].find(&close).expect("closed") + start;
            xml[start..end].trim()
        })
        .collect()
}

#[test]
fn the_well_formed_check_catches_broken_xml() {
    let head = "<?xml version=\"1.0\" encoding=\"utf-8\"?>";
    assert_eq!(well_formed(&format!("{head}<a><b/><c>x</c></a>")), Ok(3));
    for broken in [
        "<a><b></a></b>",
        "<a><b></a>",
        "<a></a><a></a>",
        "<a x=\"1></a>",
        "<a>1 & 2</a>",
        "<a><!-- x --></a>",
        "<a></a>tail",
        "<a><b</a>",
    ] {
        assert!(well_formed(&format!("{head}{broken}")).is_err(), "{broken}");
    }
    assert!(well_formed("<a></a>").is_err());
}

#[test]
fn autounattend_is_well_formed() {
    let xml = lf(ANSWER);
    assert!(xml.is_ascii() && !xml.contains('\t'));
    let elements = well_formed(&xml).unwrap_or_else(|e| panic!("autounattend.xml: {e}"));
    assert!(elements > 5);
    assert!(xml.contains("<unattend xmlns=\"urn:schemas-microsoft-com:unattend\">"));
}

#[test]
fn autounattend_has_no_product_key_and_no_password() {
    let lower = lf(ANSWER).to_ascii_lowercase();
    for banned in [
        "productkey",
        "<key>",
        "<password",
        "plaintext",
        "autologon",
        "<localaccount",
        "administratorpassword",
    ] {
        assert!(!lower.contains(banned), "autounattend.xml has {banned}");
    }
}

#[test]
fn autounattend_only_sets_mexican_spanish_and_a_local_account_in_oobe() {
    let xml = lf(ANSWER);
    for tag in ["UILanguage", "SystemLocale", "UserLocale"] {
        let found = values(&xml, tag);
        assert!(!found.is_empty(), "{tag}");
        assert!(found.iter().all(|v| *v == "es-MX"), "{tag}: {found:?}");
    }
    let input = values(&xml, "InputLocale");
    assert!(!input.is_empty() && input.iter().all(|v| *v == "080a:0000080a"));
    assert_eq!(values(&xml, "HideOnlineAccountScreens"), ["true"]);
    for runs in [
        "FirstLogonCommands",
        "LogonCommands",
        "RunSynchronous",
        "RunAsynchronous",
        "CommandLine",
    ] {
        assert!(!xml.contains(runs), "{runs}");
    }
    let passes: Vec<&str> = xml
        .match_indices("<settings pass=\"")
        .map(|(i, m)| {
            let start = i + m.len();
            &xml[start..start + xml[start..].find('"').expect("pass")]
        })
        .collect();
    assert_eq!(passes, ["windowsPE", "oobeSystem"]);
}

#[test]
fn the_startup_entry_is_exactly_the_installed_exe_with_startup() {
    let build = lf(BUILD);
    assert_eq!(build.matches(STARTUP).count(), 1);
    let value = STARTUP
        .split_once('\'')
        .map(|(_, v)| v.trim_end_matches('\''))
        .expect("quoted");
    let (exe, flags) = value
        .strip_prefix('"')
        .and_then(|v| v.split_once("\" "))
        .expect("quoted exe");
    assert_eq!(exe, r"%ProgramFiles%\WinOSRust\winosrust.exe");
    let flags: Vec<OsString> = flags.split(' ').map(OsString::from).collect();
    assert_eq!(parse(flags), Ok(Command::Startup));
    let run = position(
        &build,
        "$Key = $Root.CreateSubKey('Microsoft\\Windows\\CurrentVersion\\Run')",
    );
    let set = position(
        &build,
        "$Key.SetValue('WinOSRustStartup', $Startup, [Microsoft.Win32.RegistryValueKind]::ExpandString)",
    );
    assert!(run < set);
    assert!(build.contains("$Key = $Root.CreateSubKey('WinOSRust')"));
    assert!(
        build.contains(
            "$Key.SetValue('Base', 'image', [Microsoft.Win32.RegistryValueKind]::String)"
        )
    );
    assert!(build.contains("$Program = Join-Path $Mount 'Program Files\\WinOSRust'"));
    assert!(
        build.contains("[IO.File]::WriteAllBytes((Join-Path $Program 'winosrust.exe'), $ExeBytes)")
    );
    assert!(!build.contains("Copy-Item -LiteralPath $ExeFull"));
}

#[test]
fn build_iso_is_ascii_and_evaluates_nothing() {
    let build = lf(BUILD);
    assert!(build.is_ascii() && !build.contains('\t'));
    let lower = build.to_ascii_lowercase();
    for banned in [
        "invoke-expression",
        "invoke-command",
        "scriptblock]::create",
        "add-type",
        "-encodedcommand",
        "downloadstring",
        "invoke-restmethod",
        "invoke-webrequest",
        "start-bitstransfer",
        "net.webclient",
        "http",
        "\\users\\",
        "/home/",
        "documentos",
        "andresdvst",
        "c:\\",
        "$env:username",
    ] {
        assert!(!lower.contains(banned), "build-iso.ps1 has {banned}");
    }
    for word in lower.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')) {
        assert!(!matches!(word, "iex" | "irm" | "icm"), "{word}");
    }
    for line in build.lines() {
        let line = line.trim_start();
        assert!(!line.starts_with(". ") && !line.starts_with('#'), "{line}");
    }
}

#[test]
fn build_iso_calls_every_tool_by_its_full_path() {
    let build = lf(BUILD);
    let strict = position(&build, "$ErrorActionPreference = 'Stop'");
    let mode = position(&build, "Set-StrictMode -Version Latest");
    let modules = position(
        &build,
        "$env:PSModulePath = Join-Path ([Environment]::SystemDirectory) 'WindowsPowerShell\\v1.0\\Modules'",
    );
    let import = position(&build, "Import-Module -Name Storage, Dism");
    assert!(strict < mode && mode < modules && modules < import);
    assert!(build.contains("$Reg = Join-Path ([Environment]::SystemDirectory) 'reg.exe'"));
    assert!(build.contains(
        "$Oscdimg = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\\10\\Assessment and Deployment Kit\\Deployment Tools\\amd64\\Oscdimg\\oscdimg.exe'"
    ));
    let calls: Vec<&str> = build
        .match_indices("& ")
        .map(|(i, _)| {
            let call = &build[i + 2..];
            &call[..call.find(' ').unwrap_or(call.len())]
        })
        .collect();
    assert!(!calls.is_empty());
    for call in calls {
        assert!(
            matches!(call, "$Reg" | "$Oscdimg"),
            "build-iso.ps1 calls {call}"
        );
    }
    for bare in [
        "reg ",
        "reg.exe ",
        "dism ",
        "dism.exe ",
        "oscdimg ",
        "oscdimg.exe ",
    ] {
        assert!(
            !build
                .lines()
                .any(|l| l.trim_start().to_ascii_lowercase().starts_with(bare)),
            "{bare}"
        );
    }
    let missing = position(
        &build,
        "if (-not (Test-Path -LiteralPath $Oscdimg -PathType Leaf)) { throw",
    );
    assert!(
        build[missing..]
            .lines()
            .next()
            .is_some_and(|l| l.contains(ADK))
    );
    assert!(missing < position(&build, "Mount-DiskImage"));
}

fn in_order(name: &str, body: &str, needles: &[&str]) {
    let mut last = 0;
    for needle in needles {
        let at = body[last..]
            .find(needle)
            .unwrap_or_else(|| panic!("{name}: {needle:?} missing or out of order"))
            + last;
        last = at + needle.len();
    }
}

#[test]
fn build_iso_pins_the_iso_and_the_exe_before_mounting_anything() {
    let build = lf(BUILD);
    in_order(
        "pins",
        &build,
        &[
            "[Parameter(Mandatory = $true)][string]$ExeSha256",
            "if ($IsoSha256 -notmatch '^[0-9A-Fa-f]{64}$') { throw",
            "if ($ExeSha256 -notmatch '^[0-9A-Fa-f]{64}$') { throw",
            "[Security.Principal.WindowsBuiltInRole]::Administrator",
            "try {",
            "$ExeStream = [IO.File]::Open($ExeFull, 'Open', 'Read', 'Read')",
            "(Get-Item -LiteralPath $ExeFull).VersionInfo.ProductName -ne 'WinOSRust'",
            "$ExeStream.CopyTo($Buffer)",
            "$ExeBytes = $Buffer.ToArray()",
            "$ExeActual = [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($ExeBytes)) -replace '-'",
            "if ($ExeActual -ne $ExeSha256) { throw",
            "$Stream = [IO.File]::Open($IsoFull, 'Open', 'Read', 'Read')",
            "if ($Actual -ne $IsoSha256) { throw",
            "$Disk = Mount-DiskImage -ImagePath $IsoFull -Access ReadOnly",
            "} finally {",
            "if ($ExeStream) { $ExeStream.Dispose() }",
        ],
    );
    assert!(build.contains("if (Test-Path -LiteralPath $OutputFull) { throw"));
    assert!(build.contains(
        "Copy-Item -LiteralPath $Answer -Destination (Join-Path $Media 'autounattend.xml')"
    ));
}

#[test]
fn the_work_folder_is_protected_guarded_and_on_a_fixed_ntfs_drive() {
    let build = lf(BUILD);
    in_order(
        "work folder",
        &build,
        &[
            "if ($Parent -notmatch '^[A-Za-z]:\\\\') { throw",
            "$Drive = [IO.DriveInfo]::new($Parent.Substring(0, 1))",
            "if ($Drive.DriveType -ne 'Fixed' -or $Drive.DriveFormat -ne 'NTFS') { throw",
            "$Acl = New-Object System.Security.AccessControl.DirectorySecurity",
            "$Acl.SetSecurityDescriptorSddlForm('O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)')",
            "try {",
            "if (Test-Path -LiteralPath $Work) { throw",
            "$null = [IO.Directory]::CreateDirectory($Work, $Acl)",
            "$Guard = [IO.File]::Open((Join-Path $Work '.lock'), 'CreateNew', 'ReadWrite', 'None')",
            "if ((Get-Item -LiteralPath $Work -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw",
            "$Created = $true",
            "foreach ($Folder in $Media, $Mount, $Scratch) {",
            "$null = [IO.Directory]::CreateDirectory($Folder)",
            "if ((Get-Item -LiteralPath $Folder -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw",
            "$Stream = [IO.File]::Open($IsoFull, 'Open', 'Read', 'Read')",
        ],
    );
    assert!(!build.contains("New-Item -ItemType Directory -Path $Work"));
    assert!(!build.contains("New-Item -ItemType Directory -Path $Media"));
    assert!(!build.contains("Remove-Item -LiteralPath $Work"));
    assert!(build.contains("$Scratch = Join-Path $Work 'scratch'"));
    assert!(build.contains("\"-bootdata:2#p0,e,b$Bios#pEF,e,b$Uefi\" $Media $OutputFull\n"));
}

#[test]
fn every_dism_cmdlet_uses_the_protected_scratch_folder() {
    let build = lf(BUILD);
    let lines: Vec<&str> = build
        .lines()
        .filter(|l| {
            [
                "Get-WindowsImage",
                "Mount-WindowsImage",
                "Dismount-WindowsImage",
            ]
            .iter()
            .any(|c| l.contains(c))
        })
        .collect();
    assert!(lines.len() >= 5, "{lines:?}");
    for line in lines {
        assert!(line.contains("-ScratchDirectory $Scratch"), "{line}");
    }
}

#[test]
fn build_iso_marks_the_image_mounted_only_after_it_mounts_and_cleans_up_in_finally() {
    let build = lf(BUILD);
    let mount = position(
        &build,
        "Mount-WindowsImage -ImagePath $Wim -Index $Number -Path $Mount -ScratchDirectory $Scratch | Out-Null\n        $Mounted = $true\n",
    );
    assert_eq!(build[..mount].matches("$Mounted = $true").count(), 0);
    in_order(
        "build",
        &build,
        &[
            "Mount-DiskImage",
            "Mount-WindowsImage",
            "Dismount-WindowsImage -Path $Mount -Save",
            "} finally {",
        ],
    );
    let finally = position(&build, "} finally {");
    in_order(
        "cleanup",
        &build[finally..],
        &[
            "if ($Loaded) {",
            "& $Reg unload \"HKLM\\$Hive\"",
            "if (-not $Mounted -and $Created -and (Test-Path -LiteralPath $Scratch -PathType Container)) {",
            "Get-WindowsImage -Mounted -ScratchDirectory $Scratch",
            "$_.Path.TrimEnd('\\') -eq $Mount",
            "catch { $Mounted = $true }",
            "if ($Mounted) {",
            "Dismount-WindowsImage -Path $Mount -Discard",
            "$Mounted = $false",
            "if ($Disk) {",
            "Dismount-DiskImage -ImagePath $IsoFull",
            "if ($Stream) { $Stream.Dispose() }",
            "if ($ExeStream) { $ExeStream.Dispose() }",
            "if ($Guard) { $Guard.Dispose() }",
            "if ($Created -and -not $Mounted) {",
            "[IO.Directory]::Delete($Work, $true)",
        ],
    );
    assert_eq!(build.matches("} finally {").count(), 1);
}

#[test]
fn the_readme_has_the_personal_iso_section_and_says_it_is_untested() {
    for needle in [
        "### ISO personal (avanzado)",
        "### Personal ISO (advanced)",
        "todavía no se ha probado en hardware real",
        "has not been tested on real hardware yet",
    ] {
        assert!(USAGE.contains(needle), "docs/usage.md must say {needle:?}");
    }
    assert!(USAGE.matches("scripts/build-iso.ps1").count() >= 2);
    assert!(
        USAGE
            .matches("powershell -NoProfile -ExecutionPolicy Bypass -File scripts\\build-iso.ps1")
            .count()
            >= 2
    );
    assert!(USAGE.matches("-ExeSha256 <SHA-256").count() >= 2);
    assert!(USAGE.matches("WinOSRustStartup").count() >= 2);
}
