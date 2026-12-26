use winosrust_core::args::{SystemRoot, WinPath};
use winosrust_core::task::{
    RESUME_TASK, SELF_INSTALL_SCRIPT, UNINSTALL_KEY, resume_task_xml, run_value, schtasks_create,
    schtasks_delete, schtasks_query, schtasks_run, utf16,
};

fn root() -> SystemRoot {
    SystemRoot::new(r"C:\Windows\").expect("root")
}

#[test]
fn the_resume_task_runs_the_installed_copy_elevated_only_on_demand() {
    let exe = WinPath::new(r"C:\Program Files\WinOSRust\winosrust.exe").expect("exe");
    let selection =
        WinPath::new(r"C:\Users\Ana & Luis\AppData\Local\WinOSRust\runs\r1\selection.json")
            .expect("selection");
    let xml = resume_task_xml("S-1-5-21-1-2-3-1001", &exe, &selection);
    assert!(
        xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-16\"?>"),
        "{xml}"
    );
    for part in [
        "<UserId>S-1-5-21-1-2-3-1001</UserId>",
        "<LogonType>InteractiveToken</LogonType>",
        "<RunLevel>HighestAvailable</RunLevel>",
        "<SecurityDescriptor>D:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;S-1-5-21-1-2-3-1001)</SecurityDescriptor>",
        "<AllowStartOnDemand>true</AllowStartOnDemand>",
        "<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
        r"<Command>C:\Program Files\WinOSRust\winosrust.exe</Command>",
        r#"<Arguments>--worker "C:\Users\Ana &amp; Luis\AppData\Local\WinOSRust\runs\r1\selection.json" --resume</Arguments>"#,
        "<Priority>4</Priority>",
        r"<WorkingDirectory>C:\Program Files\WinOSRust</WorkingDirectory>",
    ] {
        assert!(xml.contains(part), "{part} not in {xml}");
    }
    assert!(!xml.contains("<Triggers>"), "{xml}");
    assert!(!xml.contains("Temp"), "{xml}");
}

#[test]
fn schtasks_is_called_by_its_full_path_with_the_fixed_task_name() {
    let xml = WinPath::new(r"C:\ProgramData\WinOSRust\runs\r1\resume-task.xml").expect("xml");
    let create = schtasks_create(&root(), xml.as_str());
    assert_eq!(create.program, r"C:\Windows\System32\schtasks.exe");
    assert_eq!(
        create.args,
        ["/Create", "/TN", RESUME_TASK, "/XML", xml.as_str(), "/F"]
    );
    assert_eq!(schtasks_run(&root()).args, ["/Run", "/TN", RESUME_TASK]);
    assert_eq!(schtasks_query(&root()).args, ["/Query", "/TN", RESUME_TASK]);
    assert_eq!(
        schtasks_delete(&root()).args,
        ["/Delete", "/TN", RESUME_TASK, "/F"]
    );
    assert_eq!(RESUME_TASK, "WinOSRust-Resume");
}

#[test]
fn the_logon_entry_resumes_the_installed_copy() {
    let exe = WinPath::new(r"C:\Program Files\WinOSRust\winosrust.exe").expect("exe");
    assert_eq!(
        run_value(&exe),
        r#""C:\Program Files\WinOSRust\winosrust.exe" --resume"#
    );
}

#[test]
fn task_files_are_utf16_with_a_byte_order_mark() {
    assert_eq!(utf16("añ"), [0xFF, 0xFE, b'a', 0, 0xF1, 0]);
}

#[test]
fn the_registration_script_adds_and_removes_the_start_menu_entry_and_the_uninstall_key() {
    let first = SELF_INSTALL_SCRIPT
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .find(|l| {
            !(l.starts_with("param(")
                || l.starts_with("[Parameter")
                || l.starts_with("[switch]")
                || *l == ")")
        });
    assert_eq!(first, Some("$env:PSModulePath = \"$PSHOME\\Modules\""));
    assert!(SELF_INSTALL_SCRIPT.is_ascii());
    for part in [
        "$ErrorActionPreference = 'Stop'",
        "WScript.Shell",
        "--uninstall-self",
        "UninstallString",
        "DisplayName",
        "NoModify",
        "NoRepair",
        "[switch]$Remove",
    ] {
        assert!(SELF_INSTALL_SCRIPT.contains(part), "{part}");
    }
    assert!(SELF_INSTALL_SCRIPT.contains(&format!("HKLM:\\{UNINSTALL_KEY}")));
    for banned in ["HKCU", "AppData", "USERPROFILE", "$HOME", "Temp"] {
        assert!(!SELF_INSTALL_SCRIPT.contains(banned), "{banned}");
    }
}
