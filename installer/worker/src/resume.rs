use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot, WinPath};
use winosrust_core::atomic::write_atomic;
use winosrust_core::task::{resume_task_xml, schtasks_create, schtasks_delete, utf16};

use crate::files::machine_run;
use crate::process::Runner;

pub const TASK_XML: &str = "resume-task.xml";
pub const TASK_MARK: &str = "resume-task";
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct Target {
    pub exe: WinPath,
    pub selection: WinPath,
    pub user: String,
}

fn schtasks(runner: &mut dyn Runner, cmd: &Cmd) -> Result<(), String> {
    let result = runner
        .run(cmd, TIMEOUT)
        .map_err(|err| format!("No se pudo ejecutar {}: {err}", cmd.program))?;
    if result.code == Some(0) && !result.timed_out {
        Ok(())
    } else {
        Err(format!(
            "schtasks devolvió {}: {}",
            result.code.map_or("nada".to_owned(), |c| c.to_string()),
            result.tail.join(" ")
        ))
    }
}

pub fn remove_task(
    runner: &mut dyn Runner,
    root: &SystemRoot,
    machine: &Path,
) -> Result<(), String> {
    let mark = machine.join(TASK_MARK);
    if !mark.exists() {
        return Ok(());
    }
    let deleted = schtasks(runner, &schtasks_delete(root));
    match fs::remove_file(&mark) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => {
            return Err(format!("No se pudo borrar {}: {err}", mark.display()));
        }
        _ => {}
    }
    deleted
}

pub fn after_run(
    runner: &mut dyn Runner,
    root: &SystemRoot,
    machine: &Path,
    run: &str,
    reboot: bool,
    target: Option<&Target>,
) -> Result<(), String> {
    let Some(target) = target.filter(|_| reboot) else {
        return remove_task(runner, root, machine);
    };
    let xml = machine_run(machine, run).join(TASK_XML);
    let text = resume_task_xml(&target.user, &target.exe, &target.selection);
    write_atomic(&xml, &utf16(&text))
        .map_err(|err| format!("No se pudo escribir {}: {err}", xml.display()))?;
    let path = xml
        .to_str()
        .ok_or_else(|| format!("{} is not valid Unicode", xml.display()))?;
    schtasks(runner, &schtasks_create(root, path))?;
    write_atomic(&machine.join(TASK_MARK), b"")
        .map_err(|err| format!("No se pudo apuntar la tarea: {err}"))
}
