use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use winosrust_core::rules::TweakLevel;
use winosrust_core::tweaks::{
    Definitions, TweakError, TweakLevels, Undo, WINUTIL_FUNCTIONS, WINUTIL_TWEAKS, definitions,
};

const LEVELS: &str = r#"
winutil = "26.12.13"

[[tweak]]
id = "WPFTweaksA"
name = "A"
desc = "A"
level = "basico"
undo = "yes"
skip_services = ["SharedAccess"]

[[tweak]]
id = "WPFTweaksB"
name = "B"
desc = "B"
level = "medio"
undo = "no"

[[tweak]]
id = "WPFTweaksC"
name = "C"
desc = "C"
level = "extremo"
undo = "partial"
warning = "C"
"#;

const TWEAKS: &str = "{
  \"WPFTweaksA\": {
    \"category\": \"Essential Tweaks\",
    \"service\": [
      { \"Name\": \"DiagTrack\", \"StartupType\": \"Disabled\", \"OriginalType\": \"Automatic\" },
      { \"Name\": \"SharedAccess\", \"StartupType\": \"Disabled\", \"OriginalType\": \"Automatic\" }
    ]
  },
  \"WPFTweaksB\": {
    \"category\": \"Essential Tweaks\",
    \"InvokeScript\": [\"
      Write-Host \\\"hi\\\"
      Invoke-WinUtilExplorerUpdate -action \\\"restart\\\"
      \"]
  },
  \"WPFTweaksC\": {
    \"category\": \"z__Advanced Tweaks - CAUTION\",
    \"registry\": [
      { \"Path\": \"HKLM:\\\\SOFTWARE\\\\X\", \"Name\": \"Y\", \"Value\": \"1\", \"Type\": \"DWord\", \"OriginalValue\": \"<RemoveEntry>\" }
    ]
  },
  \"WPFTweaksRemoveEdge\": { \"category\": \"z__Advanced Tweaks - CAUTION\" }
}";

const FUNCTIONS: &[(&str, &str)] = &[(
    "Invoke-WinUtilExplorerUpdate.ps1",
    "function Invoke-WinUtilExplorerUpdate {\n}\n",
)];

fn fixture() -> (TweakLevels, Definitions) {
    (
        TweakLevels::parse(LEVELS).expect("levels"),
        definitions(TWEAKS).expect("tweaks"),
    )
}

fn real() -> (TweakLevels, Definitions) {
    (
        TweakLevels::embedded(),
        definitions(WINUTIL_TWEAKS).expect("tweaks.json"),
    )
}

fn ids(levels: &TweakLevels, level: TweakLevel) -> Vec<&str> {
    levels.level(level).iter().map(|t| t.id.as_str()).collect()
}

fn edit(defs: &mut Definitions, id: &str, key: &str, value: Value) {
    defs[id]
        .as_object_mut()
        .expect("object")
        .insert(key.into(), value);
}

#[test]
fn the_test_files_check_clean() {
    let (levels, defs) = fixture();
    assert_eq!(levels.check(&defs, FUNCTIONS), vec![]);
    assert!(
        defs["WPFTweaksB"]["InvokeScript"][0]
            .as_str()
            .is_some_and(|s| s.contains("\n      Write-Host"))
    );
}

#[test]
fn the_shipped_levels_check_clean_against_the_pinned_winutil() {
    let (levels, defs) = real();
    assert_eq!(defs.len(), 69);
    assert_eq!(levels.winutil, "26.12.13");
    assert_eq!(levels.check(&defs, WINUTIL_FUNCTIONS), vec![]);
}

#[test]
fn every_level_id_exists_in_tweaks_json() {
    let (levels, mut defs) = fixture();
    defs.remove("WPFTweaksB");
    assert_eq!(
        levels.check(&defs, FUNCTIONS),
        vec![TweakError::Unknown("WPFTweaksB".into())]
    );
}

#[test]
fn the_levels_are_nested_with_four_ten_and_fourteen_tweaks() {
    let levels = TweakLevels::embedded();
    let basico = ids(&levels, TweakLevel::Basico);
    let medio = ids(&levels, TweakLevel::Medio);
    let extremo = ids(&levels, TweakLevel::Extremo);
    assert_eq!((basico.len(), medio.len(), extremo.len()), (4, 10, 14));
    assert!(basico.iter().all(|id| medio.contains(id)));
    assert!(medio.iter().all(|id| extremo.contains(id)));
    let (fixture, _) = fixture();
    assert_eq!(ids(&fixture, TweakLevel::Basico), ["WPFTweaksA"]);
    assert_eq!(
        ids(&fixture, TweakLevel::Extremo),
        ["WPFTweaksA", "WPFTweaksB", "WPFTweaksC"]
    );
}

#[test]
fn deleting_temp_files_runs_last() {
    let levels = TweakLevels::embedded();
    for level in [TweakLevel::Medio, TweakLevel::Extremo] {
        assert_eq!(
            ids(&levels, level).last(),
            Some(&"WPFTweaksDeleteTempFiles"),
            "{level:?}"
        );
    }
}

#[test]
fn remove_edge_is_in_no_level() {
    let levels = TweakLevels::embedded();
    let extremo = ids(&levels, TweakLevel::Extremo);
    assert!(!extremo.iter().any(|id| id.contains("Edge")), "{extremo:?}");
    let with_edge = LEVELS.replace("WPFTweaksC", "WPFTweaksRemoveEdge");
    let levels = TweakLevels::parse(&with_edge).expect("levels");
    let (_, defs) = fixture();
    assert!(
        levels
            .check(&defs, FUNCTIONS)
            .contains(&TweakError::Forbidden {
                id: "WPFTweaksRemoveEdge".into(),
                what: "RemoveEdge".into()
            })
    );
}

#[test]
fn remove_onedrive_is_only_in_extremo_and_warns() {
    let levels = TweakLevels::embedded();
    let onedrive = levels
        .tweak
        .iter()
        .find(|t| t.id == "WPFTweaksRemoveOneDrive")
        .expect("onedrive");
    assert_eq!(onedrive.level, TweakLevel::Extremo);
    assert!(
        onedrive
            .warning
            .as_deref()
            .is_some_and(|w| w.contains("OneDrive"))
    );
    assert!(!ids(&levels, TweakLevel::Medio).contains(&"WPFTweaksRemoveOneDrive"));

    let (_, defs) = fixture();
    let medio = LEVELS.replace("level = \"extremo\"", "level = \"medio\"");
    assert_eq!(
        TweakLevels::parse(&medio)
            .expect("levels")
            .check(&defs, FUNCTIONS),
        vec![TweakError::Caution("WPFTweaksC".into())]
    );
    let silent = LEVELS.replace("warning = \"C\"\n", "");
    assert_eq!(
        TweakLevels::parse(&silent)
            .expect("levels")
            .check(&defs, FUNCTIONS),
        vec![TweakError::Caution("WPFTweaksC".into())]
    );
}

#[test]
fn used_entries_never_touch_driver_updates_hosts_or_edge() {
    for (text, what) in [
        ("DriverSearching", "DriverSearching"),
        (
            "ExcludeWUDriversInQualityUpdate",
            "ExcludeWUDriversInQualityUpdate",
        ),
        (r"C:\Windows\System32\drivers\etc\hosts", "hosts"),
        (
            r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate",
            "WindowsUpdate",
        ),
        (
            "Dism /Online /Cleanup-Image /StartComponentCleanup /ResetBase",
            "ResetBase",
        ),
        (
            "Get-AppxPackage Microsoft.MicrosoftEdge.Stable",
            "MicrosoftEdge",
        ),
        ("Get-AppxPackage *WebView2*", "WebView"),
    ] {
        let (levels, mut defs) = fixture();
        edit(
            &mut defs,
            "WPFTweaksC",
            "InvokeScript",
            Value::from(vec![text]),
        );
        assert_eq!(
            levels.check(&defs, FUNCTIONS),
            vec![TweakError::Forbidden {
                id: "WPFTweaksC".into(),
                what: what.into()
            }],
            "{text}"
        );
    }
}

#[test]
fn protected_services_are_never_disabled_but_manual_is_allowed() {
    for name in [
        "wuauserv",
        "WinDefend",
        "WdNisSvc",
        "SecurityHealthService",
        "edgeupdatem",
    ] {
        let (levels, mut defs) = fixture();
        let service = serde_json::json!([
            { "Name": name, "StartupType": "Disabled", "OriginalType": "Manual" }
        ]);
        edit(&mut defs, "WPFTweaksB", "service", service);
        assert_eq!(
            levels.check(&defs, FUNCTIONS),
            vec![TweakError::DisablesService {
                id: "WPFTweaksB".into(),
                service: name.into()
            }],
            "{name}"
        );
        let manual = serde_json::json!([
            { "Name": name, "StartupType": "Manual", "OriginalType": "Automatic" }
        ]);
        edit(&mut defs, "WPFTweaksB", "service", manual);
        assert_eq!(levels.check(&defs, FUNCTIONS), vec![], "{name}");
        let script = format!("Set-Service -Name {name} -StartupType Disabled");
        edit(
            &mut defs,
            "WPFTweaksB",
            "InvokeScript",
            Value::from(vec![script]),
        );
        assert_eq!(
            levels.check(&defs, FUNCTIONS),
            vec![TweakError::DisablesService {
                id: "WPFTweaksB".into(),
                service: name.into()
            }],
            "{name}"
        );
    }
}

#[test]
fn only_a_tweak_marked_for_defender_may_touch_it() {
    let (levels, mut defs) = fixture();
    edit(
        &mut defs,
        "WPFTweaksA",
        "InvokeScript",
        Value::from(vec!["Set-MpPreference -SubmitSamplesConsent 2"]),
    );
    assert_eq!(
        levels.check(&defs, FUNCTIONS),
        vec![TweakError::Defender("WPFTweaksA".into())]
    );
    let marked = LEVELS.replace("undo = \"yes\"\n", "undo = \"yes\"\ndefender = true\n");
    let levels = TweakLevels::parse(&marked).expect("levels");
    assert_eq!(levels.check(&defs, FUNCTIONS), vec![]);
    let (real, _) = real();
    let marked: Vec<&str> = real
        .tweak
        .iter()
        .filter(|t| t.defender)
        .map(|t| t.id.as_str())
        .collect();
    assert_eq!(marked, ["WPFTweaksTelemetry"]);
}

#[test]
fn entries_that_need_functions_we_did_not_copy_are_refused() {
    let (levels, defs) = fixture();
    assert_eq!(
        levels.check(&defs, &[]),
        vec![TweakError::MissingFunction {
            id: "WPFTweaksB".into(),
            function: "Invoke-WinUtilExplorerUpdate".into()
        }]
    );
    let (levels, mut defs) = fixture();
    edit(
        &mut defs,
        "WPFTweaksC",
        "appx",
        Value::from(vec!["Microsoft.BingNews"]),
    );
    assert_eq!(
        levels.check(&defs, FUNCTIONS),
        vec![TweakError::Unsupported {
            id: "WPFTweaksC".into(),
            key: "appx".into()
        }]
    );
}

#[test]
fn a_skipped_service_must_exist_in_the_tweak() {
    let (_, defs) = fixture();
    let levels = TweakLevels::parse(&LEVELS.replace("SharedAccess", "Nope")).expect("levels");
    assert_eq!(
        levels.check(&defs, FUNCTIONS),
        vec![TweakError::SkipUnknown {
            id: "WPFTweaksA".into(),
            service: "Nope".into()
        }]
    );
}

#[test]
fn the_job_lists_the_level_in_order_and_drops_skipped_services() {
    let (levels, defs) = fixture();
    let job = levels.job(&defs, TweakLevel::Medio).expect("job");
    assert_eq!(job["winutil"], "26.12.13");
    assert_eq!(job["ids"], serde_json::json!(["WPFTweaksA", "WPFTweaksB"]));
    let services: Vec<&str> = job["tweaks"]["WPFTweaksA"]["service"]
        .as_array()
        .expect("services")
        .iter()
        .filter_map(|s| s["Name"].as_str())
        .collect();
    assert_eq!(services, ["DiagTrack"]);
    assert_eq!(job["tweaks"]["WPFTweaksB"], defs["WPFTweaksB"]);
    assert!(job["tweaks"].get("WPFTweaksC").is_none());
}

#[test]
fn telemetry_is_applied_whole_and_shared_access_stays_out() {
    let (levels, defs) = real();
    let job = levels.job(&defs, TweakLevel::Basico).expect("job");
    assert_eq!(
        job["tweaks"]["WPFTweaksTelemetry"],
        defs["WPFTweaksTelemetry"]
    );
    let services = job["tweaks"]["WPFTweaksServices"]["service"]
        .as_array()
        .expect("services");
    assert_eq!(services.len(), 4);
    assert!(
        services
            .iter()
            .all(|s| s["Name"].as_str() != Some("SharedAccess"))
    );
    assert_eq!(
        levels
            .level(TweakLevel::Extremo)
            .iter()
            .filter(|t| t.undo == Undo::No)
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        ["WPFTweaksWidget", "WPFTweaksDeleteTempFiles"]
    );
}

fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [
                t1.wrapping_add(t2),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for (a, b) in h.iter_mut().zip(v) {
            *a = a.wrapping_add(b);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

fn files(dir: &Path, base: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).expect("dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            files(&path, base, out);
        } else {
            let rel = path.strip_prefix(base).expect("relative");
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

#[test]
fn version_matches_the_hash_of_the_vendored_files() {
    assert_eq!(
        sha256(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/winutil");
    let version = fs::read_to_string(dir.join("VERSION")).expect("VERSION");
    let mut lines = version.lines();
    assert_eq!(lines.next(), Some(TweakLevels::embedded().winutil.as_str()));
    let commit = lines.next().expect("commit");
    assert!(commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()));
    let mut listed = Vec::new();
    for line in lines {
        let (hash, name) = line.split_once("  ").expect("sha256sum line");
        let bytes = fs::read(dir.join(name)).expect(name);
        assert_eq!(sha256(&bytes), hash, "{name}");
        listed.push(name.to_owned());
    }
    let mut found = Vec::new();
    files(&dir, &dir, &mut found);
    found.retain(|f| f != "VERSION");
    found.sort();
    listed.sort();
    assert_eq!(found, listed);
    assert_eq!(
        sha256(WINUTIL_TWEAKS.as_bytes()),
        "38d40532c2b8cc3c820a94bb9e02a8f503da84086523ed1a232a25b7d1b3eaf8"
    );
    for (name, text) in WINUTIL_FUNCTIONS {
        let on_disk = fs::read(dir.join("functions/private").join(name)).expect(name);
        assert_eq!(text.as_bytes(), on_disk.as_slice(), "{name}");
    }
}
