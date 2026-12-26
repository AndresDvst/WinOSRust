use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::thread;
use std::time::Duration;

use winosrust_core::plan::Step;
use winosrust_core::run::StepStatus;
use winosrust_worker::exec::{Attempt, Executor, Outcome};

#[derive(Debug, Default)]
pub struct Fake {
    outcomes: BTreeMap<String, VecDeque<Outcome>>,
    crash: BTreeSet<String>,
    early: BTreeSet<String>,
    slow: BTreeMap<String, Duration>,
    calls: Vec<String>,
    resumed: Vec<String>,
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

    pub fn crash_early_on(mut self, step: &str) -> Fake {
        self.early.insert(step.to_owned());
        self
    }

    pub fn slow(mut self, step: &str, wait: Duration) -> Fake {
        self.slow.insert(step.to_owned(), wait);
        self
    }

    pub fn calls(&self) -> &[String] {
        &self.calls
    }

    pub fn resumed(&self) -> &[String] {
        &self.resumed
    }
}

impl Executor for Fake {
    fn run(&mut self, _run: &str, step: &Step, attempt: &Attempt) -> Outcome {
        self.calls.push(step.id.clone());
        if self.early.remove(&step.id) {
            panic!("simulated crash before {} started installing", step.id);
        }
        if attempt.earlier().expect("attempt marker") {
            self.resumed.push(step.id.clone());
        }
        attempt.mark().expect("attempt marker");
        if self.crash.remove(&step.id) {
            panic!("simulated crash in {}", step.id);
        }
        if let Some(wait) = self.slow.get(&step.id) {
            thread::sleep(*wait);
        }
        self.outcomes
            .get_mut(&step.id)
            .and_then(VecDeque::pop_front)
            .unwrap_or_else(|| Outcome::new(StepStatus::Ok))
    }
}
