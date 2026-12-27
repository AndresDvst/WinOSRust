use std::fs;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use winosrust_core::args::{SystemRoot, WinPath, reboot};
use winosrust_core::catalog::{App, Catalog};
use winosrust_core::drivers::Search;
use winosrust_core::hw::Detected;
use winosrust_core::plan::Process;
use winosrust_core::task::{run_value, schtasks_run};
use winosrust_worker::config::UserDirs;
use winosrust_worker::download::{DOWNLOAD_LIMIT, fetch_icon};
use winosrust_worker::exec::Executor;
use winosrust_worker::files::{READY, machine_run, run_id};
use winosrust_worker::icon::exe_icon;
use winosrust_worker::install::same_bytes;
use winosrust_worker::process::ProcessRunner;
use winosrust_worker::registry::{WinSettings, user_roots};
use winosrust_worker::system::drivers::{DRIVERS_TIMEOUT, search_drivers};
use winosrust_worker::system::{INSTALL_TIMEOUT, LIST_TIMEOUT, System, TAIL};
use winosrust_worker::undo::{Revert, Undoer};
use winosrust_worker::user::display_icons;
use winosrust_worker::windows::{
    LaunchError, boot_id, detect, documents, elevated, install_dir, installed_exe, launch_undo,
    launch_worker, local_app_data, machine_trusted, program_data, program_files,
    set_resume_at_logon, system_root, user_sid, winget_path, worker_alive,
};

use crate::live::{Host, Launched, Pixels};

const NO_WINDOW: u32 = 0x0800_0000;
const LONGEST: u64 =
    if DRIVERS_TIMEOUT.as_secs() > DOWNLOAD_LIMIT.as_secs() + INSTALL_TIMEOUT.as_secs() {
        DRIVERS_TIMEOUT.as_secs()
    } else {
        DOWNLOAD_LIMIT.as_secs() + INSTALL_TIMEOUT.as_secs()
    };
const QUIET: Duration = Duration::from_secs(2 * LIST_TIMEOUT.as_secs() + LONGEST + 5 * 60);
const TASK_START: Duration = Duration::from_secs(60);
const ICON_SIZE: u32 = 64;

pub struct WindowsHost {
    machine: PathBuf,
    user_root: PathBuf,
    root: SystemRoot,
}

impl WindowsHost {
    pub fn new() -> io::Result<WindowsHost> {
        Ok(WindowsHost {
            machine: program_data()?.join("WinOSRust"),
            user_root: local_app_data()?.join("WinOSRust"),
            root: system_root()?,
        })
    }

    fn windows(&self) -> PathBuf {
        PathBuf::from(self.root.as_str())
    }

    fn system32(&self) -> PathBuf {
        self.windows().join("System32")
    }

    fn runner(&self, kill_on_close: bool) -> ProcessRunner {
        ProcessRunner {
            tail: TAIL,
            dir: Some(self.system32()),
            env: None,
            kill_on_close,
        }
    }

    fn hidden(&self, program: &str, args: &[String]) -> Result<(), String> {
        let status = Command::new(program)
            .args(args)
            .current_dir(self.system32())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(NO_WINDOW)
            .status()
            .map_err(|err| format!("No se pudo ejecutar {program}: {err}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{program} devolvió {status}"))
        }
    }
}

fn ready_pid(ready: &Path) -> Option<(String, u32)> {
    let text = std::fs::read_to_string(ready).ok()?;
    let pid = text.split_whitespace().next()?.parse().ok()?;
    Some((text, pid))
}

impl Host for WindowsHost {
    fn machine(&self) -> PathBuf {
        self.machine.clone()
    }

    fn trusted(&self, machine: &Path) -> bool {
        machine_trusted(machine).unwrap_or(false)
    }

    fn elevated(&self) -> bool {
        elevated().unwrap_or(true)
    }

    fn user_root(&self) -> PathBuf {
        self.user_root.clone()
    }

    fn boot(&self) -> Result<String, String> {
        boot_id().map_err(|err| format!("No se pudo leer el identificador de arranque: {err}"))
    }

    fn poll(&self) -> Duration {
        Duration::from_millis(500)
    }

    fn quiet(&self) -> Duration {
        QUIET
    }

    fn launch(&self, selection: &Path) -> Launched {
        let Some(path) = selection.to_str().and_then(|p| WinPath::new(p).ok()) else {
            return Launched::Failed(format!("{} no es una ruta válida", selection.display()));
        };
        match launch_worker(&path) {
            Ok(worker) => Launched::Running(Box::new(move || worker.alive())),
            Err(LaunchError::Denied) => Launched::Denied,
            Err(LaunchError::Failed(err)) => Launched::Failed(err.to_string()),
        }
    }

    fn undoer(&self) -> Box<dyn Revert + Send> {
        Box::new(Undoer {
            runner: self.runner(false),
            settings: WinSettings,
            root: self.root.clone(),
            winget: program_files().ok().and_then(|pf| winget_path(&pf)),
            machine: self.machine.clone(),
            work: self.user_root.join("undo"),
            pass: Process::User,
            user: user_roots().ok().map(|roots| UserDirs {
                roots,
                elevated: elevated().unwrap_or(true),
            }),
            dirs: None,
            launcher: None,
        })
    }

    fn user_sid(&self) -> Result<String, String> {
        user_sid().map_err(|err| err.to_string())
    }

    fn launch_undo(&self) -> Launched {
        match launch_undo() {
            Ok(worker) => Launched::Running(Box::new(move || worker.alive())),
            Err(LaunchError::Denied) => Launched::Denied,
            Err(LaunchError::Failed(err)) => Launched::Failed(err.to_string()),
        }
    }

    fn executor(&self) -> Box<dyn Executor + Send> {
        let winget = program_files().ok().and_then(|pf| winget_path(&pf));
        let runner = self.runner(false);
        let mut system = System::new(
            Catalog::embedded(),
            winget,
            self.root.clone(),
            runner,
            self.user_root.clone(),
        );
        system.settings = Some(Box::new(WinSettings));
        system.machine = Some(self.machine.clone());
        system.user = user_roots().ok().map(|roots| UserDirs {
            roots,
            elevated: elevated().unwrap_or(true),
        });
        Box::new(system)
    }

    fn open_folder(&self, dir: &Path) -> Result<(), String> {
        let explorer = self.windows().join("explorer.exe");
        Command::new(&explorer)
            .raw_arg(format!("\"{}\"", dir.display()))
            .current_dir(self.windows())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(drop)
            .map_err(|err| format!("No se pudo abrir {}: {err}", explorer.display()))
    }

    fn export_dir(&self) -> Result<PathBuf, String> {
        documents().map_err(|err| err.to_string())
    }

    fn reboot(&self) -> Result<(), String> {
        let cmd = reboot(&self.root);
        self.hidden(&cmd.program, &cmd.args)
    }

    fn relaunch(&self, selection: &Path) -> Launched {
        let Ok(run) = run_id(selection) else {
            return Launched::Failed(format!("{} no es una ruta válida", selection.display()));
        };
        let ready = machine_run(&self.machine, &run).join(READY);
        let before = ready_pid(&ready).map(|(text, _)| text);
        let cmd = schtasks_run(&self.root);
        if let Err(text) = self.hidden(&cmd.program, &cmd.args) {
            return Launched::Failed(text);
        }
        let started = Instant::now();
        Launched::Running(Box::new(move || match ready_pid(&ready) {
            Some((text, pid)) if before.as_deref() != Some(text.as_str()) => worker_alive(pid),
            _ => started.elapsed() < TASK_START,
        }))
    }

    fn resume_at_logon(&self, on: bool) -> Result<(), String> {
        if !on {
            return set_resume_at_logon(None).map_err(|err| err.to_string());
        }
        let exe = installed_exe().map_err(|err| err.to_string())?;
        let path = exe
            .to_str()
            .and_then(|p| WinPath::new(p).ok())
            .ok_or_else(|| format!("{} no es una ruta válida", exe.display()))?;
        if exe.exists() {
            let trusted = install_dir()
                .and_then(|dir| machine_trusted(&dir))
                .unwrap_or(false);
            let same = std::env::current_exe()
                .and_then(|me| same_bytes(&me, &exe))
                .unwrap_or(false);
            if !trusted || !same {
                return Err(format!(
                    "{} no es este mismo WinOSRust instalado por un administrador",
                    exe.display()
                ));
            }
        }
        set_resume_at_logon(Some(&run_value(&path))).map_err(|err| err.to_string())
    }

    fn hardware(&self, catalog: &Catalog) -> Detected {
        detect(catalog)
    }

    fn installed_icons(&self, apps: &[App]) -> Vec<(String, Pixels)> {
        display_icons(&WinSettings, apps)
            .into_iter()
            .filter_map(|(id, path, index)| {
                let (width, height, rgba) = exe_icon(&path, index, ICON_SIZE)?;
                Some((
                    id,
                    Pixels {
                        width,
                        height,
                        rgba,
                    },
                ))
            })
            .collect()
    }

    fn fetch_icon(&self, url: &str, out: &Path) -> bool {
        fetch_icon(&mut self.runner(true), &self.root, url, out).is_ok()
    }

    fn search_drivers(&self) -> Search {
        let dir = self.user_root.join("drivers");
        if let Err(err) = fs::create_dir_all(&dir) {
            return Search::Failed(format!("No se pudo crear {}: {err}", dir.display()));
        }
        search_drivers(&mut self.runner(true), &self.root, &dir)
    }
}
