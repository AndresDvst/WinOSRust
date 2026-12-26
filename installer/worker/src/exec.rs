use std::io;
use std::path::PathBuf;

use winosrust_core::plan::Step;
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;

use crate::files::{FILE_CAP, append_plain, read_optional};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub status: StepStatus,
    pub code: Option<i64>,
    pub tail: Vec<String>,
    pub undo: Vec<UndoEntry>,
}

impl Outcome {
    pub fn new(status: StepStatus) -> Outcome {
        Outcome {
            status,
            code: None,
            tail: Vec::new(),
            undo: Vec::new(),
        }
    }

    pub fn failed(text: &str) -> Outcome {
        Outcome {
            tail: vec![text.to_owned()],
            ..Outcome::new(StepStatus::Failed)
        }
    }
}

pub struct Attempt {
    file: PathBuf,
    step: String,
}

impl Attempt {
    pub fn new(file: PathBuf, step: &str) -> Attempt {
        Attempt {
            file,
            step: step.to_owned(),
        }
    }

    pub fn earlier(&self) -> io::Result<bool> {
        Ok(read_optional(&self.file, FILE_CAP)?.is_some_and(|bytes| {
            String::from_utf8_lossy(&bytes)
                .lines()
                .any(|l| l == self.step)
        }))
    }

    pub fn mark(&self) -> io::Result<()> {
        if self.earlier()? {
            return Ok(());
        }
        append_plain(&self.file, format!("{}\n", self.step).as_bytes())
    }
}

pub trait Executor {
    fn run(&mut self, run: &str, step: &Step, attempt: &Attempt) -> Outcome;
}
