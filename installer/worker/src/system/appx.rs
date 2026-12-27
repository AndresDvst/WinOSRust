use std::io;
use std::time::Duration;

use winosrust_core::appx::{APPX_SCRIPT, Removed, display, parse_removed, removable};
use winosrust_core::args::powershell;
use winosrust_core::atomic::write_atomic;
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;

use super::{
    RESULT_CAP, SCRIPTS, System, launch_failed, place, remove_stale, text_path, timed_out,
};
use crate::exec::Outcome;
use crate::files::{machine_run, read_optional};
use crate::process::Runner;

pub const APPX_JOB: &str = "appx-job.json";
pub const APPX_RESULT: &str = "appx-result.txt";
pub const APPX_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const SCRIPT: &str = "appx-remove.ps1";

fn shown(names: &[String]) -> String {
    let names: Vec<&str> = names.iter().map(|n| display(n)).collect();
    names.join(", ")
}

fn line(done: &Removed) -> Option<String> {
    let mut tail = Vec::new();
    if !done.removed.is_empty() {
        tail.push(format!("Quitadas: {}.", shown(&done.removed)));
    }
    if !done.missing.is_empty() {
        tail.push(format!("No estaban: {}.", shown(&done.missing)));
    }
    if !done.failed.is_empty() {
        let list: Vec<String> = done
            .failed
            .iter()
            .map(|(name, why)| match why.as_str() {
                "" => display(name).to_owned(),
                why => format!("{} ({why})", display(name)),
            })
            .collect();
        tail.push(format!("No se pudo quitar {}.", list.join(", ")));
    }
    (!tail.is_empty()).then(|| tail.join(" "))
}

impl<R: Runner> System<R> {
    pub fn appx(&mut self, run: &str, step: &str, names: &[String]) -> Outcome {
        let mut valid: Vec<String> = Vec::new();
        for name in names.iter().filter(|n| removable(n)) {
            if !valid.contains(name) {
                valid.push(name.clone());
            }
        }
        if valid.is_empty() {
            return Outcome::failed(
                "Las apps elegidas no están en la lista de apps de Windows que se pueden quitar.",
            );
        }
        let dir = machine_run(&self.work, run).join(SCRIPTS);
        let result = dir.join(APPX_RESULT);
        let job = serde_json::json!({ "names": valid });
        let prepared = place(&dir, &[(SCRIPT, APPX_SCRIPT)]).and_then(|()| {
            let file = dir.join(APPX_JOB);
            write_atomic(&file, &serde_json::to_vec(&job).map_err(io::Error::other)?)?;
            remove_stale(&result)?;
            Ok((
                text_path(&dir.join(SCRIPT))?,
                vec![
                    "-Job".to_owned(),
                    text_path(&file)?,
                    "-Result".to_owned(),
                    text_path(&result)?,
                ],
            ))
        });
        let (script, args) = match prepared {
            Ok(prepared) => prepared,
            Err(err) => {
                return Outcome::failed(&format!(
                    "No se pudo preparar la retirada de las apps de Windows: {err}"
                ));
            }
        };
        let cmd = powershell(&self.root, &script, &args);
        let r = match self.runner.run(&cmd, APPX_TIMEOUT) {
            Err(err) => return launch_failed(&cmd, &err),
            Ok(r) => r,
        };
        let bytes = match read_optional(&result, RESULT_CAP) {
            Ok(bytes) => bytes,
            Err(err) => {
                return Outcome::failed(&format!(
                    "No se pudo leer qué apps de Windows se quitaron: {err}"
                ));
            }
        };
        let text = String::from_utf8_lossy(bytes.as_deref().unwrap_or_default());
        let done = parse_removed(&text, &valid);
        let mut outcome = if r.timed_out {
            timed_out(r, APPX_TIMEOUT)
        } else if r.code != Some(0) {
            let mut tail = r.tail;
            tail.push("No se pudieron quitar las apps de Windows.".to_owned());
            Outcome {
                code: r.code.map(i64::from),
                tail,
                ..Outcome::new(StepStatus::Failed)
            }
        } else {
            let status = if !done.failed.is_empty() {
                StepStatus::Failed
            } else if done.removed.is_empty() {
                StepStatus::AlreadyDone
            } else {
                StepStatus::Ok
            };
            Outcome {
                code: Some(0),
                ..Outcome::new(status)
            }
        };
        if bytes.is_none() {
            outcome
                .tail
                .push("El script no dejó resultado de las apps de Windows.".to_owned());
        }
        outcome.tail.extend(line(&done));
        if !done.removed.is_empty() {
            outcome.undo.push(UndoEntry::Appx {
                run: run.to_owned(),
                step: step.to_owned(),
                names: done.removed,
                undoable: false,
            });
        }
        outcome
    }
}
