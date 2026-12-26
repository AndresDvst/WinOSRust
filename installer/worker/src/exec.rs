use std::collections::{BTreeMap, BTreeSet, VecDeque};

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
    fn run(&mut self, run: &str, step: &Step) -> Outcome;
}

#[derive(Debug, Default)]
pub struct Fake {
    outcomes: BTreeMap<String, VecDeque<Outcome>>,
    crash: BTreeSet<String>,
    calls: Vec<String>,
}

impl Fake {
    pub fn new() -> Fake {
        Fake::default()
    }

    pub fn on(mut self, step: &str, outcome: Outcome) -> Fake {
        self.outcomes
            .entry(step.to_owned())
            .or_default()
            .push_back(outcome);
        self
    }

    pub fn crash_on(mut self, step: &str) -> Fake {
        self.crash.insert(step.to_owned());
        self
    }

    pub fn calls(&self) -> &[String] {
        &self.calls
    }
}

impl Executor for Fake {
    fn run(&mut self, _run: &str, step: &Step) -> Outcome {
        self.calls.push(step.id.clone());
        if self.crash.remove(&step.id) {
            panic!("simulated crash in {}", step.id);
        }
        self.outcomes
            .get_mut(&step.id)
            .and_then(VecDeque::pop_front)
            .unwrap_or_else(|| Outcome::new(StepStatus::Ok))
    }
}
