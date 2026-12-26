#[cfg(not(windows))]
use std::fs::OpenOptions;
use std::fs::{File, TryLockError};
use std::io::Write;
use std::path::Path;

use crate::WorkerError;

pub struct Lock {
    _file: File,
}

impl Lock {
    pub fn acquire(path: &Path) -> Result<Lock, WorkerError> {
        #[cfg(windows)]
        let mut file = crate::windows::open_lock(path)?;
        #[cfg(not(windows))]
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(WorkerError::Locked),
            Err(TryLockError::Error(err)) => return Err(err.into()),
        }
        file.set_len(0)?;
        file.write_all(std::process::id().to_string().as_bytes())?;
        file.sync_all()?;
        Ok(Lock { _file: file })
    }
}
