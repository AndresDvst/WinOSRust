use std::io;
use std::path::Path;
use std::time::Duration;

use winosrust_core::args::{SystemRoot, powershell};
use winosrust_core::atomic::write_atomic;
use winosrust_core::drivers::{
    INSTALL_SCRIPT, SEARCH_SCRIPT, Search, parse_install, parse_search, update_id,
};
use winosrust_core::run::StepStatus;

use super::{
    RESULT_CAP, SCRIPTS, System, launch_failed, place, remove_stale, text_path, timed_out,
};
use crate::exec::Outcome;
use crate::files::{machine_run, read_optional};
use crate::process::Runner;

pub const DRIVERS_JOB: &str = "drivers-job.json";
pub const DRIVERS_RESULT: &str = "drivers-result.txt";
pub const SEARCH_RESULT: &str = "drivers-search.json";
pub const DRIVERS_TIMEOUT: Duration = Duration::from_secs(60 * 60);
pub const SEARCH_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const INSTALL: &str = "drivers-install.ps1";
const SEARCH: &str = "drivers-search.ps1";
const SEARCH_CAP: u64 = 256 << 10;

pub fn search_drivers<R: Runner>(runner: &mut R, root: &SystemRoot, dir: &Path) -> Search {
    let result = dir.join(SEARCH_RESULT);
    let prepared = place(dir, &[(SEARCH, SEARCH_SCRIPT)]).and_then(|()| {
        remove_stale(&result)?;
        Ok((text_path(&dir.join(SEARCH))?, text_path(&result)?))
    });
    let (script, out) = match prepared {
        Ok(prepared) => prepared,
        Err(err) => return Search::Failed(format!("No se pudo preparar la búsqueda: {err}")),
    };
    let cmd = powershell(root, &script, &["-Result".to_owned(), out]);
    match runner.run(&cmd, SEARCH_TIMEOUT) {
        Err(err) => Search::Failed(format!("No se pudo ejecutar {}: {err}", cmd.program)),
        Ok(r) if r.timed_out => Search::Failed(format!(
            "La búsqueda en Windows Update tardó más de {} min.",
            SEARCH_TIMEOUT.as_secs() / 60
        )),
        Ok(r) => match read_optional(&result, SEARCH_CAP) {
            Err(err) => Search::Failed(format!("No se pudo leer la búsqueda: {err}")),
            Ok(None) if r.code == Some(0) => {
                Search::Failed("La búsqueda en Windows Update no dejó resultado.".into())
            }
            Ok(bytes) => parse_search(r.code, &bytes.unwrap_or_default(), &r.tail),
        },
    }
}

impl<R: Runner> System<R> {
    pub fn drivers(&mut self, run: &str, ids: &[String]) -> Outcome {
        let mut valid: Vec<String> = Vec::new();
        for id in ids.iter().filter_map(|id| update_id(id)) {
            if !valid.contains(&id) {
                valid.push(id);
            }
        }
        if valid.is_empty() {
            return Outcome::failed(
                "Los drivers elegidos no son actualizaciones de Windows Update. Vuelve a buscarlos.",
            );
        }
        let dir = machine_run(&self.work, run).join(SCRIPTS);
        let result = dir.join(DRIVERS_RESULT);
        let prepared = place(&dir, &[(INSTALL, INSTALL_SCRIPT)]).and_then(|()| {
            let job = dir.join(DRIVERS_JOB);
            let bytes = serde_json::to_vec(&serde_json::json!({ "ids": valid }))
                .map_err(io::Error::other)?;
            write_atomic(&job, &bytes)?;
            remove_stale(&result)?;
            Ok((
                text_path(&dir.join(INSTALL))?,
                vec![
                    "-Job".to_owned(),
                    text_path(&job)?,
                    "-Result".to_owned(),
                    text_path(&result)?,
                ],
            ))
        });
        let (script, args) = match prepared {
            Ok(prepared) => prepared,
            Err(err) => {
                return Outcome::failed(&format!("No se pudo preparar los drivers: {err}"));
            }
        };
        let cmd = powershell(&self.root, &script, &args);
        let r = match self.runner.run(&cmd, DRIVERS_TIMEOUT) {
            Err(err) => return launch_failed(&cmd, &err),
            Ok(r) if r.timed_out => return timed_out(r, DRIVERS_TIMEOUT),
            Ok(r) => r,
        };
        let text = match read_optional(&result, RESULT_CAP) {
            Ok(bytes) => String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned(),
            Err(err) => {
                return Outcome::failed(&format!(
                    "No se pudo leer el resultado de los drivers: {err}"
                ));
            }
        };
        if r.code != Some(0) {
            let mut tail = r.tail;
            tail.push("No se pudieron instalar los drivers de Windows Update.".to_owned());
            return Outcome {
                code: r.code.map(i64::from),
                tail,
                ..Outcome::new(StepStatus::Failed)
            };
        }
        let done = parse_install(&text, ids);
        let status = match (done.failed.is_empty(), done.reboot) {
            (false, _) => StepStatus::Failed,
            (true, true) => StepStatus::RebootNeeded,
            (true, false) => StepStatus::Ok,
        };
        let mut outcome = Outcome {
            code: Some(0),
            ..Outcome::new(status)
        };
        if !done.failed.is_empty() {
            let list: Vec<String> = done
                .failed
                .iter()
                .map(|(id, why)| {
                    if why.is_empty() {
                        id.clone()
                    } else {
                        format!("{id} ({why})")
                    }
                })
                .collect();
            outcome.tail.push(format!(
                "No se instaló {} de {} drivers: {}.",
                done.failed.len(),
                ids.len(),
                list.join(", ")
            ));
        }
        if !done.missing.is_empty() {
            outcome.tail.push(format!(
                "Windows Update ya no ofrece {} de los drivers elegidos; puede que ya estén instalados.",
                done.missing.len()
            ));
        }
        outcome
    }
}
