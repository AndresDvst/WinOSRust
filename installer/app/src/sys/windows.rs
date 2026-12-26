use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use winosrust_core::args::{SystemRoot, WinPath, reboot};
use winosrust_core::catalog::Catalog;
use winosrust_worker::exec::Executor;
use winosrust_worker::process::ProcessRunner;
use winosrust_worker::system::{System, TAIL};
use winosrust_worker::windows::{
    LaunchError, boot_id, documents, launch_worker, local_app_data, open_folder, program_data,
    program_files, system_root, winget_path,
};

use crate::live::{Host, Launched};

const NO_WINDOW: u32 = 0x0800_0000;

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

    fn system32(&self) -> PathBuf {
        PathBuf::from(self.root.as_str()).join("System32")
    }
}

impl Host for WindowsHost {
    fn machine(&self) -> PathBuf {
        self.machine.clone()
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

    fn executor(&self) -> Box<dyn Executor + Send> {
        let winget = program_files().ok().and_then(|pf| winget_path(&pf));
        let runner = ProcessRunner {
            tail: TAIL,
            dir: Some(self.system32()),
        };
        Box::new(System::new(
            Catalog::embedded(),
            winget,
            self.root.clone(),
            runner,
        ))
    }

    fn open_folder(&self, dir: &Path) -> Result<(), String> {
        open_folder(dir).map_err(|err| err.to_string())
    }

    fn export_dir(&self) -> Result<PathBuf, String> {
        documents().map_err(|err| err.to_string())
    }

    fn reboot(&self) -> Result<(), String> {
        let cmd = reboot(&self.root);
        let status = Command::new(&cmd.program)
            .args(&cmd.args)
            .current_dir(self.system32())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(NO_WINDOW)
            .status()
            .map_err(|err| format!("No se pudo ejecutar {}: {err}", cmd.program))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("shutdown devolvió {status}"))
        }
    }
}
