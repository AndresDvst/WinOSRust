use std::fs;

use winosrust_core::args::plugin_launcher;
use winosrust_core::catalog::{Format, Scope, Source, WinrustComponent};
use winosrust_core::plan::Step;
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;

use crate::download::{fetch_pinned, sha256_file, text};
use crate::exec::{Attempt, Outcome};
use crate::files::machine_run;
use crate::installers::{NO_DIRS, folder, io_failed};
use crate::process::Runner;
use crate::system::{LIST_TIMEOUT, System, launch_failed};

const LAUNCHER: &str = "plugin-launcher.exe";

impl<R: Runner> System<R> {
    pub(crate) fn winrust(
        &mut self,
        run: &str,
        step: &Step,
        component: WinrustComponent,
        attempt: &Attempt,
    ) -> Outcome {
        if self.dirs.is_none() {
            return Outcome::failed(NO_DIRS);
        }
        let pin = self.catalog.winrust.launcher.clone();
        let downloads = match folder(&machine_run(&self.work, run).join("downloads")) {
            Ok(dir) => dir,
            Err(err) => return io_failed("No se pudo preparar la carpeta de descargas", &err),
        };
        let launcher = downloads.join(LAUNCHER);
        let pinned = |path: &std::path::Path| sha256_file(path).is_ok_and(|h| h == pin.sha256);
        if !pinned(&launcher) {
            let source = Source::Github {
                url: pin.url.clone(),
                sha256: pin.sha256.clone(),
                format: Format::Bin,
                exe: None,
                args: vec![],
                scope: Scope::Machine,
            };
            if let Err(out) = fetch_pinned(
                &mut self.runner,
                &self.root,
                &source,
                &pin.url,
                &pin.sha256,
                &launcher,
            ) {
                return out;
            }
        }
        let kept = folder(&self.work.join("undo")).map(|dir| dir.join(LAUNCHER));
        let kept = kept.and_then(|copy| {
            if !pinned(&copy) {
                fs::copy(&launcher, &copy)?;
            }
            Ok(())
        });
        if let Err(err) = kept {
            return io_failed(
                "No se pudo guardar el lanzador de WinRust para poder deshacer",
                &err,
            );
        }
        let program = text(&launcher);
        let (Some(dry), Some(install)) = (
            plugin_launcher(&program, &[component], true),
            plugin_launcher(&program, &[component], false),
        ) else {
            return Outcome::failed("No hay ninguna pieza de WinRust que instalar.");
        };
        let checked = match self.runner.run(&dry, LIST_TIMEOUT) {
            Err(err) => return launch_failed(&dry, &err),
            Ok(result) => result,
        };
        if checked.timed_out || checked.code != Some(0) {
            let mut tail = checked.tail;
            tail.push(
                "La prueba de WinRust (--dry-run) falló: esta pieza no se instala.".to_owned(),
            );
            return Outcome {
                code: checked.code.map(i64::from),
                tail,
                ..Outcome::new(StepStatus::Skipped)
            };
        }
        if let Err(err) = attempt.mark() {
            return io_failed("No se pudo apuntar el intento de instalación", &err);
        }
        let mut out = self.command(&install);
        out.tail.splice(0..0, checked.tail);
        if matches!(out.status, StepStatus::Ok | StepStatus::RebootNeeded) {
            out.undo.push(UndoEntry::Winrust {
                run: run.to_owned(),
                step: step.id.clone(),
                component,
            });
        }
        out
    }
}
