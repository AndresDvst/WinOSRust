use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use winosrust_core::run::{Event, Log, StepStatus};

use crate::WorkerError;
use crate::exec::Outcome;

pub const STATE: &str = "state.json";
pub const PLAN: &str = "plan.json";
pub const SELECTION: &str = "selection.json";
pub const USER_EVENTS: &str = "events-user.jsonl";
pub const WORKER_EVENTS: &str = "events-worker.jsonl";
pub const READY: &str = "ready";
pub const ERROR: &str = "error.txt";
pub const APPLIED: &str = "applied";
pub const RETRIED: &str = "retried";
pub const DETACHED: &str = "detached";
pub const SELECTION_CAP: u64 = 1 << 20;
pub const FILE_CAP: u64 = 16 << 20;
pub const ATTEMPTS: &str = "attempts";
pub const ERROR_CAP: u64 = 256 << 10;
pub const LINE: usize = crate::process::LINE;

pub fn state_path(machine: &Path) -> PathBuf {
    machine.join(STATE)
}

pub fn record_path(machine: &Path) -> PathBuf {
    machine.join("undo").join("record.json")
}

pub fn lock_path(machine: &Path) -> PathBuf {
    machine.join("lock")
}

pub fn machine_run(machine: &Path, run: &str) -> PathBuf {
    machine.join("runs").join(run)
}

pub fn user_run(user: &Path, run: &str) -> PathBuf {
    user.join("runs").join(run)
}

pub fn valid_run(name: &str) -> bool {
    (1..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub fn run_id(selection: &Path) -> Result<String, WorkerError> {
    let bad = || WorkerError::BadRun(selection.display().to_string());
    let name = selection
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .ok_or_else(bad)?;
    if valid_run(name) {
        Ok(name.to_owned())
    } else {
        Err(bad())
    }
}

#[cfg(windows)]
fn same_path(a: &Path, b: &Path) -> bool {
    a.to_str()
        .zip(b.to_str())
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
}

#[cfg(not(windows))]
fn same_path(a: &Path, b: &Path) -> bool {
    a.as_os_str() == b.as_os_str()
}

pub fn user_selection(user_root: &Path, selection: &Path) -> Result<String, WorkerError> {
    let id = run_id(selection)?;
    let dir = user_run(user_root, &id);
    if !same_path(selection, &dir.join(SELECTION)) {
        return Err(WorkerError::BadRun(selection.display().to_string()));
    }
    for path in [user_root, &user_root.join("runs"), &dir] {
        plain(path)?;
    }
    Ok(id)
}

fn link_error(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{} is a link or reparse point", path.display()),
    )
}

#[cfg(windows)]
pub(crate) fn reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_type().is_symlink()
        || meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
}

#[cfg(not(windows))]
pub(crate) fn reparse(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

pub fn plain(path: &Path) -> io::Result<()> {
    if reparse(&fs::symlink_metadata(path)?) {
        return Err(link_error(path));
    }
    Ok(())
}

pub fn ensure_dir(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Err(err) if err.kind() != io::ErrorKind::AlreadyExists => return Err(err),
        _ => {}
    }
    plain(path)?;
    if !fs::metadata(path)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a folder", path.display()),
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn open_plain(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    let file = options
        .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if reparse(&file.metadata()?) || !same_path(&crate::windows::final_path(&file)?, path) {
        return Err(link_error(path));
    }
    Ok(file)
}

#[cfg(not(windows))]
fn open_plain(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    use std::os::unix::fs::MetadataExt;
    let file = options.open(path)?;
    let link = fs::symlink_metadata(path)?;
    let meta = file.metadata()?;
    if reparse(&link) || (meta.dev(), meta.ino()) != (link.dev(), link.ino()) {
        return Err(link_error(path));
    }
    Ok(file)
}

pub fn read_capped(path: &Path, cap: u64) -> io::Result<Vec<u8>> {
    let file = open_plain(path, OpenOptions::new().read(true))?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a file", path.display()),
        ));
    }
    let mut bytes = Vec::new();
    file.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is larger than {cap} bytes", path.display()),
        ));
    }
    Ok(bytes)
}

pub fn read_optional(path: &Path, cap: u64) -> io::Result<Option<Vec<u8>>> {
    match read_capped(path, cap) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

pub fn empty_dir(dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    let mut first = Ok(());
    for entry in entries {
        let removed = entry.and_then(|entry| {
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path).or_else(|_| fs::remove_dir(&path))
            }
        });
        if first.is_ok() {
            first = removed;
        }
    }
    first
}

pub fn append_plain(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match plain(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
        _ => {}
    }
    open_plain(path, OpenOptions::new().append(true).create(true))?.write_all(bytes)
}

pub fn note_error(machine: &Path, run: Option<&str>, text: &str) -> io::Result<()> {
    let dir = run
        .map(|run| machine_run(machine, run))
        .filter(|dir| plain(dir).is_ok() && dir.is_dir())
        .unwrap_or_else(|| machine.to_path_buf());
    plain(&dir)?;
    let path = dir.join(ERROR);
    let mut line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(LINE)
        .collect();
    line.push('\n');
    let size = match fs::symlink_metadata(&path) {
        Ok(meta) => meta.len(),
        Err(err) if err.kind() == io::ErrorKind::NotFound => 0,
        Err(err) => return Err(err),
    };
    if size + line.len() as u64 > ERROR_CAP {
        return Ok(());
    }
    append_plain(&path, line.as_bytes())
}

pub fn new_run_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("r{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn read_events(path: &Path) -> Result<Vec<Event>, WorkerError> {
    match read_optional(path, FILE_CAP)? {
        Some(bytes) => Ok(Log::parse(&bytes)?),
        None => Ok(Vec::new()),
    }
}

pub fn finished(log: &Log, step: &str) -> bool {
    log.status(step)
        .is_some_and(|s| !matches!(s, StepStatus::Started | StepStatus::Retry))
}

pub fn event(step: &str, boot: &str, outcome: Outcome, ms: u64) -> Event {
    Event {
        t: now(),
        boot: boot.to_owned(),
        step: step.to_owned(),
        status: outcome.status,
        code: outcome.code,
        ms,
        tail: outcome.tail,
        undo: outcome.undo,
    }
}
