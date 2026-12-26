use winosrust_core::plan::Step;
use winosrust_core::run::StepStatus;
use winosrust_core::state::UndoEntry;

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

pub trait Executor {
    fn run(&mut self, run: &str, step: &Step, resumed: bool) -> Outcome;
}
