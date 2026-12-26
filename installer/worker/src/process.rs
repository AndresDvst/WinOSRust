use std::collections::VecDeque;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use winosrust_core::args::{Cmd, SystemRoot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmdResult {
    pub code: Option<i32>,
    pub tail: Vec<String>,
    pub timed_out: bool,
}

pub trait Runner {
    fn run(&mut self, cmd: &Cmd, timeout: Duration) -> io::Result<CmdResult>;
}

pub const LINE: usize = 512;

#[derive(Debug, Clone)]
pub struct ProcessRunner {
    pub tail: usize,
    pub dir: Option<PathBuf>,
    pub env: Option<Vec<(String, String)>>,
    pub kill_on_close: bool,
}

#[derive(Debug, Clone)]
pub struct Folders {
    pub system_root: SystemRoot,
    pub program_data: String,
    pub program_files: String,
    pub program_files_x86: String,
    pub profile: String,
    pub app_data: String,
    pub local_app_data: String,
    pub temp: String,
    pub common_files: String,
    pub common_files_x86: String,
    pub public: String,
    pub user_name: String,
    pub user_domain: String,
    pub computer_name: String,
}

const PATHEXT: &str = ".COM;.EXE;.BAT;.CMD;.VBS;.VBE;.JS;.JSE;.WSF;.WSH;.MSC";

pub fn clean_env(f: &Folders) -> Vec<(String, String)> {
    let root = f.system_root.as_str().trim_end_matches('\\');
    let system32 = format!(r"{root}\System32");
    let drive = root.get(..2).unwrap_or(root);
    let arch = if cfg!(target_arch = "aarch64") {
        "ARM64"
    } else {
        "AMD64"
    };
    let cpus = thread::available_parallelism().map_or(1, |n| n.get());
    let profile = f.profile.as_str();
    let home_drive = profile
        .get(..2)
        .filter(|d| d.ends_with(':'))
        .unwrap_or_default();
    let home_path = profile.get(home_drive.len()..).unwrap_or(profile);
    [
        ("SystemRoot", root.to_owned()),
        ("windir", root.to_owned()),
        ("SystemDrive", drive.to_owned()),
        ("ComSpec", format!(r"{system32}\cmd.exe")),
        ("PATHEXT", PATHEXT.to_owned()),
        (
            "PATH",
            format!(r"{system32};{system32}\Wbem;{system32}\WindowsPowerShell\v1.0"),
        ),
        ("ProgramData", f.program_data.clone()),
        ("ProgramFiles", f.program_files.clone()),
        ("ProgramFiles(x86)", f.program_files_x86.clone()),
        ("ProgramW6432", f.program_files.clone()),
        ("CommonProgramFiles", f.common_files.clone()),
        ("CommonProgramFiles(x86)", f.common_files_x86.clone()),
        ("CommonProgramW6432", f.common_files.clone()),
        ("ALLUSERSPROFILE", f.program_data.clone()),
        ("PUBLIC", f.public.clone()),
        ("USERPROFILE", f.profile.clone()),
        ("HOMEDRIVE", home_drive.to_owned()),
        ("HOMEPATH", home_path.to_owned()),
        ("USERNAME", f.user_name.clone()),
        ("USERDOMAIN", f.user_domain.clone()),
        ("COMPUTERNAME", f.computer_name.clone()),
        ("APPDATA", f.app_data.clone()),
        ("LOCALAPPDATA", f.local_app_data.clone()),
        ("TEMP", f.temp.clone()),
        ("TMP", f.temp.clone()),
        ("OS", "Windows_NT".to_owned()),
        ("PROCESSOR_ARCHITECTURE", arch.to_owned()),
        ("NUMBER_OF_PROCESSORS", cpus.to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

type Lines = Arc<Mutex<VecDeque<String>>>;

fn read_lines<R: Read + Send + 'static>(
    from: R,
    lines: Lines,
    keep: usize,
    done: mpsc::Sender<()>,
) {
    thread::spawn(move || {
        let mut from = from;
        let push = |raw: &[u8]| {
            let text = String::from_utf8_lossy(raw);
            let line: String = text.trim_end().chars().take(LINE).collect();
            if line.is_empty() {
                return;
            }
            let mut lines = lines.lock().unwrap_or_else(PoisonError::into_inner);
            lines.push_back(line);
            while lines.len() > keep {
                lines.pop_front();
            }
        };
        let mut buf = [0u8; 4096];
        let mut line = Vec::with_capacity(LINE * 4);
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            for &b in &buf[..n] {
                if b == b'\n' || b == b'\r' {
                    push(&line);
                    line.clear();
                } else if line.len() < LINE * 4 {
                    line.push(b);
                }
            }
        }
        push(&line);
        let _ = done.send(());
    });
}

impl Runner for ProcessRunner {
    fn run(&mut self, cmd: &Cmd, timeout: Duration) -> io::Result<CmdResult> {
        let mut command = Command::new(&cmd.program);
        command
            .args(&cmd.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = &self.dir {
            command.current_dir(dir);
        }
        if let Some(env) = &self.env {
            command.env_clear().envs(env.iter().map(|(k, v)| (k, v)));
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        #[cfg(windows)]
        let job = crate::windows::Job::new(self.kill_on_close)?;
        let mut child = command.spawn()?;
        #[cfg(windows)]
        if let Err(err) = job.assign(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
        let lines: Lines = Arc::default();
        let (done, finished) = mpsc::channel();
        let mut readers = 0;
        if let Some(out) = child.stdout.take() {
            read_lines(out, lines.clone(), self.tail, done.clone());
            readers += 1;
        }
        if let Some(err) = child.stderr.take() {
            read_lines(err, lines.clone(), self.tail, done);
            readers += 1;
        }
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break Some(status);
            }
            let left = timeout.saturating_sub(start.elapsed());
            if left.is_zero() {
                #[cfg(windows)]
                job.terminate();
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            thread::sleep(left.min(Duration::from_millis(50)));
        };
        for _ in 0..readers {
            if finished.recv_timeout(Duration::from_secs(1)).is_err() {
                break;
            }
        }
        let tail = lines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect();
        Ok(CmdResult {
            code: status.and_then(|s| s.code()),
            tail,
            timed_out: status.is_none(),
        })
    }
}
