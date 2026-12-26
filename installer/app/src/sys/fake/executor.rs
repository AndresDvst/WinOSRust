use std::collections::BTreeSet;

use winosrust_core::plan::{Plan, Process};
use winosrust_core::run::{Event, Log, Next, StepStatus, next_action};

const PROCESSES: [Process; 2] = [Process::Worker, Process::User];

pub struct Executor {
    plan: Plan,
    events: Vec<Event>,
    log: Log,
    boot: u32,
    current: Option<String>,
    failing: BTreeSet<String>,
    retried: BTreeSet<String>,
}

impl Executor {
    pub fn new(plan: &Plan) -> Self {
        Self::failing(plan, &["install:tinycorder"])
    }

    pub fn failing(plan: &Plan, steps: &[&str]) -> Self {
        Self {
            plan: plan.clone(),
            events: Vec::new(),
            log: Log::default(),
            boot: 1,
            current: None,
            failing: steps.iter().map(|s| (*s).to_owned()).collect(),
            retried: BTreeSet::new(),
        }
    }

    pub fn log(&self) -> &Log {
        &self.log
    }

    pub fn files(&self) -> (Vec<Event>, Vec<Event>) {
        self.events.iter().cloned().partition(|e| {
            self.plan
                .steps
                .iter()
                .any(|s| s.id == e.step && s.process == Process::User)
        })
    }

    pub fn boot(&self) -> String {
        format!("boot-{}", self.boot)
    }

    pub fn reboot(&mut self) {
        self.boot += 1;
    }

    fn record(&mut self, step: &str, status: StepStatus, tail: Vec<String>) {
        self.events.push(Event {
            t: self.events.len() as u64,
            boot: self.boot(),
            step: step.to_owned(),
            status,
            code: (status == StepStatus::Failed).then_some(1),
            ms: 0,
            tail,
            undo: Vec::new(),
        });
        self.log = Log::from_events(&self.events);
    }

    fn outcome(&self, step: &str) -> (StepStatus, Vec<String>) {
        if self.failing.contains(step) && !self.retried.contains(step) {
            let why = if step.starts_with("install:") {
                "El sha256 no coincide con el del catálogo. No se ha instalado nada."
            } else {
                "El paso terminó con el código 1."
            };
            return (StepStatus::Failed, vec![why.to_owned()]);
        }
        match step {
            "drivers" => (StepStatus::RebootNeeded, Vec::new()),
            "install:git" => (StepStatus::AlreadyDone, Vec::new()),
            _ => (StepStatus::Ok, Vec::new()),
        }
    }

    fn index(&self, step: &str) -> Option<usize> {
        self.plan.steps.iter().position(|s| s.id == step)
    }

    fn next(&self) -> Option<Next> {
        let boot = self.boot();
        PROCESSES
            .iter()
            .map(|p| next_action(&self.plan, &self.log, *p, &boot))
            .filter_map(|n| match &n {
                Next::Run(step) | Next::Skip { step, .. } => self.index(step).map(|i| (i, n)),
                _ => None,
            })
            .min_by_key(|(i, _)| *i)
            .map(|(_, n)| n)
    }

    fn tail(&self, step: &str) -> Vec<String> {
        let what = self
            .index(step)
            .and_then(|i| self.plan.steps[i].item())
            .unwrap_or(step);
        vec![
            format!("Buscando {what}…"),
            "Descargando 18,4 MB / 31,0 MB".to_owned(),
            "Comprobando la firma…".to_owned(),
        ]
    }

    pub fn tick(&mut self) -> bool {
        if let Some(step) = self.current.take() {
            let (status, tail) = self.outcome(&step);
            self.record(&step, status, tail);
        }
        loop {
            match self.next() {
                Some(Next::Run(step)) => {
                    let tail = self.tail(&step);
                    self.record(&step, StepStatus::Started, tail);
                    self.current = Some(step);
                    return true;
                }
                Some(Next::Skip { step, .. }) => {
                    self.record(&step, StepStatus::Skipped, Vec::new())
                }
                _ => return false,
            }
        }
    }

    pub fn retry(&mut self, item: &str) -> bool {
        let failed: Vec<String> = self
            .plan
            .steps
            .iter()
            .filter(|s| self.log.status(&s.id) == Some(StepStatus::Failed))
            .filter(|s| match s.item() {
                Some(own) => own == item,
                None => item.is_empty(),
            })
            .map(|s| s.id.clone())
            .collect();
        if failed.is_empty() {
            return false;
        }
        self.retried.extend(failed);
        let items: Vec<String> = if item.is_empty() {
            Vec::new()
        } else {
            vec![item.to_owned()]
        };
        let boot = self.boot();
        for process in PROCESSES {
            let t = self.events.len() as u64;
            let events = self.log.retry(&self.plan, &items, process, &boot, t);
            self.events.extend(events);
        }
        self.log = Log::from_events(&self.events);
        true
    }
}
