use crate::args::{Cmd, SystemRoot, WinPath};

pub const RESUME_TASK: &str = "WinOSRust-Resume";
pub const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WinOSRust";
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const RUN_VALUE: &str = "WinOSRust";
pub const SELF_INSTALL_SCRIPT: &str = include_str!("../../../scripts/selfinstall.ps1");

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn resume_task_xml(user_sid: &str, exe: &WinPath, selection: &WinPath) -> String {
    let dir = exe
        .as_str()
        .rsplit_once('\\')
        .map_or(exe.as_str(), |(dir, _)| dir);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>WinOSRust: sigue la instalación después de reiniciar.</Description>
    <SecurityDescriptor>D:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;{user})</SecurityDescriptor>
  </RegistrationInfo>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT8H</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>--worker "{selection}" --resume</Arguments>
      <WorkingDirectory>{dir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#,
        user = escape(user_sid),
        exe = escape(exe.as_str()),
        selection = escape(selection.as_str()),
        dir = escape(dir),
    )
}

fn schtasks(root: &SystemRoot, args: &[&str]) -> Cmd {
    Cmd {
        program: format!(
            r"{}\System32\schtasks.exe",
            root.as_str().trim_end_matches('\\')
        ),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
    }
}

pub fn schtasks_create(root: &SystemRoot, xml: &str) -> Cmd {
    schtasks(root, &["/Create", "/TN", RESUME_TASK, "/XML", xml, "/F"])
}

pub fn schtasks_query(root: &SystemRoot) -> Cmd {
    schtasks(root, &["/Query", "/TN", RESUME_TASK])
}

pub fn schtasks_run(root: &SystemRoot) -> Cmd {
    schtasks(root, &["/Run", "/TN", RESUME_TASK])
}

pub fn schtasks_delete(root: &SystemRoot) -> Cmd {
    schtasks(root, &["/Delete", "/TN", RESUME_TASK, "/F"])
}

pub fn run_value(exe: &WinPath) -> String {
    format!("\"{}\" --resume", exe.as_str())
}

pub fn utf16(text: &str) -> Vec<u8> {
    [0xFEFF_u16]
        .into_iter()
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
}
