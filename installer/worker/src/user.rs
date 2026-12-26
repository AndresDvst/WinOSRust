use std::path::{Path, PathBuf};

use winosrust_core::args::powershell;
use winosrust_core::catalog::{App, Hive, ScoopBucket, Source};
use winosrust_core::plan::Step;
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;

use crate::config::{NO_SETTINGS, NO_USER, UserDirs};
use crate::download::{fetch_pinned, text};
use crate::exec::{Attempt, Outcome};
use crate::files::user_run;
use crate::installers::{folder, io_failed};
use crate::process::Runner;
use crate::system::{INSTALL_TIMEOUT, System};

pub(crate) const SCOOP_RUN: &str = include_str!("../scripts/scoop.ps1");
const ELEVATED: &str = "Omitido: scoop no se instala desde una ventana de administrador. Abre WinOSRust sin «Ejecutar como administrador» y usa «Reintentar».";
const NO_SCOOP: &str = "scoop no está instalado: su paso falló o se omitió.";
const ELEVATED_USER: &str = "Omitido: este instalador es solo para tu usuario y no se ejecuta como administrador. Abre WinOSRust sin «Ejecutar como administrador» y usa «Reintentar».";
pub(crate) const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const NO_ENTRY: &str = "No se encontró su entrada de desinstalación en tu usuario: si quieres quitarla, hazlo desde Configuración › Aplicaciones.";

fn skipped(text: &str) -> Outcome {
    Outcome {
        tail: vec![text.to_owned()],
        ..Outcome::new(StepStatus::Skipped)
    }
}

pub(crate) fn scoop_root(user: &UserDirs) -> PathBuf {
    user.roots.profile.join("scoop")
}

pub(crate) fn shim(root: &Path) -> PathBuf {
    root.join("shims").join("scoop.ps1")
}

impl<R: Runner> System<R> {
    fn user_dirs(&self) -> Result<UserDirs, Outcome> {
        self.user.clone().ok_or_else(|| Outcome::failed(NO_USER))
    }

    fn user_download(&self, run: &str, name: &str) -> Result<PathBuf, Outcome> {
        folder(&user_run(&self.work, run).join("downloads"))
            .map(|dir| dir.join(name))
            .map_err(|err| io_failed("No se pudo preparar la carpeta de descargas", &err))
    }

    pub(crate) fn scoop_setup(&mut self, run: &str) -> Outcome {
        let user = match self.user_dirs() {
            Ok(user) => user,
            Err(out) => return out,
        };
        if user.elevated {
            return skipped(ELEVATED);
        }
        let root = scoop_root(&user);
        if shim(&root).is_file() {
            return Outcome::new(StepStatus::AlreadyDone);
        }
        let file = match self.user_download(run, "scoop-install.ps1") {
            Ok(file) => file,
            Err(out) => return out,
        };
        let pin = self.catalog.bootstrap.scoop.clone();
        let source = Source::Script {
            url: pin.url.clone(),
            sha256: pin.sha256.clone(),
            args: vec![],
        };
        if let Err(out) = fetch_pinned(
            &mut self.runner,
            &self.root,
            &source,
            &pin.url,
            &pin.sha256,
            &file,
        ) {
            return out;
        }
        let cmd = powershell(
            &self.root,
            &text(&file),
            &["-ScoopDir".to_owned(), text(&root)],
        );
        let mut out = self.command(&cmd);
        if out.status == StepStatus::Ok && !shim(&root).is_file() {
            out.status = StepStatus::Failed;
            out.tail.push(format!(
                "El instalador de scoop terminó, pero no dejó scoop en {}.",
                text(&root)
            ));
        }
        out
    }

    fn scoop(&mut self, user: &UserDirs, run: &str, args: &[&str]) -> Result<(), Outcome> {
        let work = user_run(&self.work, run);
        let mut all = vec!["-Scoop".to_owned(), text(&shim(&scoop_root(user)))];
        all.extend(args.iter().map(|a| (*a).to_owned()));
        self.script(&work, "scoop.ps1", SCOOP_RUN, &all, INSTALL_TIMEOUT)
            .map(drop)
    }

    pub(crate) fn scoop_app(
        &mut self,
        run: &str,
        step: &Step,
        bucket: ScoopBucket,
        name: &str,
        attempt: &Attempt,
    ) -> Outcome {
        let user = match self.user_dirs() {
            Ok(user) => user,
            Err(out) => return out,
        };
        if user.elevated {
            return skipped(ELEVATED);
        }
        let root = scoop_root(&user);
        if !shim(&root).is_file() {
            return Outcome::failed(NO_SCOOP);
        }
        let earlier = match attempt.earlier() {
            Ok(earlier) => earlier,
            Err(err) => return io_failed("No se pudo leer el registro de intentos", &err),
        };
        let current = root
            .join("apps")
            .join(name)
            .join("current")
            .join("install.json");
        let recorded = || Outcome {
            undo: vec![UndoEntry::Scoop {
                run: run.to_owned(),
                step: step.id.clone(),
                app: name.to_owned(),
            }],
            ..Outcome::new(StepStatus::Ok)
        };
        if current.exists() {
            return if earlier {
                recorded()
            } else {
                Outcome::new(StepStatus::AlreadyDone)
            };
        }
        let bucket = match bucket {
            ScoopBucket::Main => "main",
            ScoopBucket::Extras => "extras",
        };
        if bucket != "main"
            && !root.join("buckets").join(bucket).is_dir()
            && let Err(out) = self.scoop(&user, run, &["bucket", "add", bucket])
        {
            return out;
        }
        if let Err(err) = attempt.mark() {
            return io_failed("No se pudo apuntar el intento de instalación", &err);
        }
        if let Err(out) = self.scoop(&user, run, &["install", &format!("{bucket}/{name}")]) {
            return out;
        }
        if !current.exists() {
            return Outcome::failed(&format!(
                "scoop terminó, pero {name} no aparece en {}.",
                text(&root.join("apps"))
            ));
        }
        recorded()
    }

    pub(crate) fn script_source(
        &mut self,
        run: &str,
        app: &App,
        source: &Source,
        attempt: &Attempt,
    ) -> Outcome {
        let Source::Script { url, sha256, args } = source else {
            return Outcome::failed("Esta app no se instala con un script.");
        };
        match self.user_dirs() {
            Err(out) => return out,
            Ok(user) if user.elevated => return skipped(ELEVATED_USER),
            Ok(_) => {}
        }
        let file = match self.user_download(run, &format!("{}.ps1", app.id)) {
            Ok(file) => file,
            Err(out) => return out,
        };
        if let Err(out) = fetch_pinned(&mut self.runner, &self.root, source, url, sha256, &file) {
            return out;
        }
        if let Err(err) = attempt.mark() {
            return io_failed("No se pudo apuntar el intento de instalación", &err);
        }
        let cmd = powershell(&self.root, &text(&file), args);
        self.command(&cmd)
    }

    fn uninstall_entry(&self, app: &App) -> Result<Option<(String, String, bool)>, String> {
        let settings = self.settings.as_ref().ok_or(NO_SETTINGS)?;
        let failed =
            |err: std::io::Error| format!("No se pudo leer el registro de tu usuario: {err}");
        let entry = |key: String| -> Result<Option<(String, String, bool)>, String> {
            let at = format!(r"{UNINSTALL}\{key}");
            let read = |value: &str| settings.read(Hive::Hkcu, &at, value).map_err(failed);
            Ok(
                match (read("QuietUninstallString")?, read("UninstallString")?) {
                    (Some(quiet), _) => Some((key, quiet, true)),
                    (None, Some(plain)) => Some((key, plain, false)),
                    _ => None,
                },
            )
        };
        if let Some(check) = &app.check
            && let Some(found) = entry(check.uninstall.clone())?
        {
            return Ok(Some(found));
        }
        let name = app.name.to_lowercase();
        let named = |display: String| {
            let display = display.to_lowercase();
            display == name || display.starts_with(&format!("{name} "))
        };
        for key in settings.subkeys(Hive::Hkcu, UNINSTALL).map_err(failed)? {
            let at = format!(r"{UNINSTALL}\{key}");
            let shown = settings
                .read(Hive::Hkcu, &at, "DisplayName")
                .is_ok_and(|d| d.is_some_and(named));
            if shown && let Some(found) = entry(key)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    pub(crate) fn user_github(
        &mut self,
        run: &str,
        step: &Step,
        app: &App,
        source: &Source,
        attempt: &Attempt,
    ) -> Outcome {
        let Source::Github {
            url, sha256, args, ..
        } = source
        else {
            return Outcome::failed("Esta app no se instala desde GitHub.");
        };
        let user = match self.user_dirs() {
            Ok(user) => user,
            Err(out) => return out,
        };
        if user.elevated {
            return skipped(ELEVATED_USER);
        }
        let recorded = |(key, command, quiet): (String, String, bool)| UndoEntry::Uninstall {
            run: run.to_owned(),
            step: step.id.clone(),
            key,
            command,
            quiet,
        };
        let earlier = match attempt.earlier() {
            Ok(earlier) => earlier,
            Err(err) => return io_failed("No se pudo leer el registro de intentos", &err),
        };
        match self.uninstall_entry(app) {
            Err(text) => return Outcome::failed(&text),
            Ok(Some(found)) if earlier => {
                return Outcome {
                    undo: vec![recorded(found)],
                    ..Outcome::new(StepStatus::Ok)
                };
            }
            Ok(Some(_)) => return Outcome::new(StepStatus::AlreadyDone),
            Ok(None) => {}
        }
        let file = match self.user_download(run, &format!("{}.exe", app.id)) {
            Ok(file) => file,
            Err(out) => return out,
        };
        if let Err(out) = fetch_pinned(&mut self.runner, &self.root, source, url, sha256, &file) {
            return out;
        }
        if let Err(err) = attempt.mark() {
            return io_failed("No se pudo apuntar el intento de instalación", &err);
        }
        let mut out = self.installer(&file, args);
        if matches!(out.status, StepStatus::Ok | StepStatus::RebootNeeded) {
            match self.uninstall_entry(app) {
                Ok(Some(found)) => out.undo.push(recorded(found)),
                Ok(None) => out.tail.push(NO_ENTRY.to_owned()),
                Err(text) => out.tail.push(text),
            }
        }
        out
    }
}
