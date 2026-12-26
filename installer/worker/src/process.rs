use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use winosrust_core::args::Cmd;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmdResult {
    pub code: Option<i32>,
    pub tail: Vec<String>,
    pub timed_out: bool,
}

pub trait Runner {
    fn run(&mut self, cmd: &Cmd, timeout: Duration) -> io::Result<CmdResult>;
}

#[derive(Debug, Clone, Copy)]
pub struct ProcessRunner {
    pub tail: usize,
}

type Lines = Arc<Mutex<VecDeque<String>>>;

fn read_lines<R: Read + Send + 'static>(
    from: R,
    lines: Lines,
    keep: usize,
    done: mpsc::Sender<()>,
) {
    thread::spawn(move || {
        for chunk in BufReader::new(from).split(b'\n') {
            let Ok(chunk) = chunk else {
                break;
            };
            let line = String::from_utf8_lossy(&chunk).trim_end().to_owned();
            if line.is_empty() {
                continue;
            }
            let mut lines = lines.lock().unwrap_or_else(PoisonError::into_inner);
            lines.push_back(line);
            while lines.len() > keep {
                lines.pop_front();
            }
        }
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
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn()?;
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
