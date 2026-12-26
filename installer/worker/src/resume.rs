use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use winosrust_core::args::{Cmd, SystemRoot, WinPath};
use winosrust_core::atomic::write_atomic;
use winosrust_core::task::{
    resume_task_xml, schtasks_create, schtasks_delete, schtasks_query, utf16,
};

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

const NO_TASK: i32 = 1;

fn drop_task(runner: &mut dyn Runner, root: &SystemRoot) -> Result<(), String> {
    let query = schtasks_query(root);
    let found = runner
        .run(&query, TIMEOUT)
        .map_err(|err| format!("No se pudo ejecutar {}: {err}", query.program))?;
    match (found.code, found.timed_out) {
        (Some(0), false) => schtasks(runner, &schtasks_delete(root)),
        (Some(NO_TASK), false) => Ok(()),
        (code, _) => Err(format!(
            "schtasks /Query devolvió {}: {}",
            code.map_or("nada".to_owned(), |c| c.to_string()),
            found.tail.join(" ")
        )),
    }
}

pub fn remove_task(
    runner: &mut dyn Runner,
    root: &SystemRoot,
    machine: &Path,
    force: bool,
) -> Result<(), String> {
    let mark = machine.join(TASK_MARK);
    if !force && !mark.exists() {
        return Ok(());
    }
    drop_task(runner, root)?;
    match fs::remove_file(&mark) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => {
            Err(format!("No se pudo borrar {}: {err}", mark.display()))
        }
        _ => Ok(()),
    }
}

pub fn after_run(
    runner: &mut dyn Runner,
    root: &SystemRoot,
    machine: &Path,
    run: &str,
    target: Option<&Target>,
) -> Result<(), String> {
    let Some(target) = target else {
        return remove_task(runner, root, machine, false);
    };
    let xml = machine_run(machine, run).join(TASK_XML);
    let text = resume_task_xml(&target.user, &target.exe, &target.selection);
    write_atomic(&xml, &utf16(&text))
        .map_err(|err| format!("No se pudo escribir {}: {err}", xml.display()))?;
    let path = xml
        .to_str()
        .ok_or_else(|| format!("{} is not valid Unicode", xml.display()))?;
    write_atomic(&machine.join(TASK_MARK), b"")
        .map_err(|err| format!("No se pudo apuntar la tarea: {err}"))?;
    drop_task(runner, root)?;
    schtasks(runner, &schtasks_create(root, path))
}
