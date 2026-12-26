use std::collections::BTreeSet;
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use winosrust_core::plan::{Plan, Process};
use winosrust_core::run::{Event, Log, Next, StepStatus, next_action};

use crate::sys::fake;
use crate::{AppWindow, PhaseCount, StepRow, StepState, Wizard};

const PROCESSES: [Process; 2] = [Process::Worker, Process::User];

pub struct Progress {
    plan: Plan,
    events: Vec<Event>,
    log: Log,
    rows: Rc<VecModel<StepRow>>,
    current: Option<String>,
    retried: BTreeSet<String>,
    boot: u32,
}

fn state(status: StepStatus) -> StepState {
    match status {
        StepStatus::Started => StepState::Started,
        StepStatus::Ok => StepState::Ok,
        StepStatus::AlreadyDone => StepState::AlreadyDone,
        StepStatus::Failed => StepState::Failed,
        StepStatus::Skipped => StepState::Skipped,
        StepStatus::RebootNeeded => StepState::RebootNeeded,
        StepStatus::Retry => StepState::Pending,
    }
}

impl Progress {
    pub fn new(plan: &Plan, rows: Vec<StepRow>) -> Self {
        Self {
            plan: plan.clone(),
            events: Vec::new(),
            log: Log::default(),
            rows: Rc::new(VecModel::from(rows)),
            current: None,
            retried: BTreeSet::new(),
            boot: 1,
        }
    }

    pub fn model(&self) -> ModelRc<StepRow> {
        ModelRc::from(self.rows.clone())
    }

    fn boot_id(&self) -> String {
        format!("boot-{}", self.boot)
    }

    fn index(&self, step: &str) -> Option<usize> {
        self.plan.steps.iter().position(|s| s.id == step)
    }

    fn set_row(&self, step: &str, state: StepState, detail: &str, because: &str) {
        if let Some(i) = self.index(step)
            && let Some(mut row) = self.rows.row_data(i)
        {
            row.state = state;
            row.detail = detail.into();
            row.because = because.into();
            self.rows.set_row_data(i, row);
        }
    }

    fn record(&mut self, step: &str, status: StepStatus, detail: &str, because: &str) {
        self.events.push(Event {
            t: self.events.len() as u64,
            boot: self.boot_id(),
            step: step.to_owned(),
            status,
            code: None,
            ms: 0,
            tail: Vec::new(),
            undo: Vec::new(),
        });
        self.log = Log::from_events(&self.events);
        self.set_row(step, state(status), detail, because);
    }

    fn finish(&mut self, step: &str) {
        let (status, detail) = fake::outcome(step, self.retried.contains(step));
        self.record(step, status, detail, "");
    }

    fn next(&mut self) -> Option<String> {
        let mut rebooted = false;
        loop {
            let boot = self.boot_id();
            let nexts: Vec<Next> = PROCESSES
                .iter()
                .map(|p| next_action(&self.plan, &self.log, *p, &boot))
                .collect();
            let first = nexts
                .iter()
                .filter_map(|n| match n {
                    Next::Run(step) | Next::Skip { step, .. } => {
                        self.index(step).map(|i| (i, n.clone()))
                    }
                    _ => None,
                })
                .min_by_key(|(i, _)| *i)
                .map(|(_, n)| n);
            match first {
                Some(Next::Run(step)) => return Some(step),
                Some(Next::Skip { step, because }) => {
                    let name = self
                        .index(&because)
                        .and_then(|i| self.rows.row_data(i))
                        .map(|r| r.name)
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| because.as_str().into());
                    self.record(&step, StepStatus::Skipped, "", &name);
                }
                _ if !rebooted && nexts.contains(&Next::NeedReboot) => {
                    self.boot += 1;
                    rebooted = true;
                }
                _ => return None,
            }
        }
    }

    pub fn tick(&mut self) -> bool {
        if let Some(step) = self.current.take() {
            self.finish(&step);
        }
        match self.next() {
            Some(step) => {
                self.record(&step, StepStatus::Started, "", "");
                self.current = Some(step);
                true
            }
            None => false,
        }
    }

    pub fn advance_to(&mut self, phase: u8) {
        while let Some(step) = self.next() {
            if self
                .index(&step)
                .is_none_or(|i| self.plan.steps[i].phase > phase)
            {
                return;
            }
            self.finish(&step);
        }
    }

    pub fn retry(&mut self, item: &str) -> bool {
        let failed: Vec<String> = self
            .plan
            .steps
            .iter()
            .filter(|s| s.item() == Some(item))
            .filter(|s| self.log.status(&s.id) == Some(StepStatus::Failed))
            .map(|s| s.id.clone())
            .collect();
        if failed.is_empty() {
            return false;
        }
        self.retried.extend(failed);
        let boot = self.boot_id();
        for process in PROCESSES {
            let t = self.events.len() as u64;
            let events = self
                .log
                .retry(&self.plan, &[item.to_owned()], process, &boot, t);
            for event in &events {
                self.set_row(&event.step, StepState::Pending, "", "");
            }
            self.events.extend(events);
        }
        true
    }

    pub fn show(&self, app: &AppWindow) {
        let wizard = app.global::<Wizard>();
        let count = |states: &[StepState]| {
            self.rows
                .iter()
                .filter(|r| states.contains(&r.state))
                .count() as i32
        };
        wizard.set_done(self.log.progress(&self.plan).0 as i32);
        wizard.set_ok_count(count(&[StepState::Ok]));
        wizard.set_fail_count(count(&[StepState::Failed]));
        wizard.set_skip_count(count(&[StepState::Skipped, StepState::AlreadyDone]));
        wizard.set_reboot_count(count(&[StepState::RebootNeeded]));
        let mut pending: Vec<PhaseCount> = Vec::new();
        for row in self.rows.iter().filter(|r| r.state == StepState::Pending) {
            match pending.last_mut() {
                Some(last) if last.number == row.phase => last.count += 1,
                _ => pending.push(PhaseCount {
                    number: row.phase,
                    count: 1,
                }),
            }
        }
        wizard.set_pending(ModelRc::new(VecModel::from(pending)));
        let current = self
            .current
            .as_deref()
            .and_then(|step| self.index(step))
            .and_then(|i| self.rows.row_data(i))
            .unwrap_or_default();
        let tail = if current.id.is_empty() {
            Vec::new()
        } else {
            fake::tail(&current.name)
        };
        let tail: Vec<slint::SharedString> = tail.into_iter().map(Into::into).collect();
        wizard.set_tail(ModelRc::new(VecModel::from(tail)));
        wizard.set_current(current);
    }
}
