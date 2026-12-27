use std::collections::BTreeMap;
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use winosrust_core::plan::{Plan, Process, Step, StepAction};
use winosrust_core::run::{Event, Log, StepStatus, owned};

use crate::{AppWindow, PhaseCount, StepRow, StepState, Wizard};

pub struct Board {
    plan: Plan,
    rows: Rc<VecModel<StepRow>>,
}

fn state(status: Option<StepStatus>) -> StepState {
    match status {
        Some(StepStatus::Started) => StepState::Started,
        Some(StepStatus::Ok) => StepState::Ok,
        Some(StepStatus::AlreadyDone) => StepState::AlreadyDone,
        Some(StepStatus::Failed) => StepState::Failed,
        Some(StepStatus::Skipped) => StepState::Skipped,
        Some(StepStatus::RebootNeeded) => StepState::RebootNeeded,
        Some(StepStatus::Retry) | None => StepState::Pending,
    }
}

fn bad(status: Option<StepStatus>) -> bool {
    matches!(status, Some(StepStatus::Failed | StepStatus::Skipped))
}

fn strings(lines: &[String]) -> ModelRc<SharedString> {
    let lines: Vec<SharedString> = lines.iter().map(|l| l.as_str().into()).collect();
    ModelRc::new(VecModel::from(lines))
}

impl Board {
    pub fn new(plan: &Plan, rows: Vec<StepRow>) -> Self {
        Self {
            plan: plan.clone(),
            rows: Rc::new(VecModel::from(rows)),
        }
    }

    pub fn model(&self) -> ModelRc<StepRow> {
        ModelRc::from(self.rows.clone())
    }

    fn because(&self, step: &Step, log: &Log) -> Option<StepRow> {
        step.deps
            .iter()
            .find(|d| bad(log.status(d)))
            .and_then(|d| self.plan.steps.iter().position(|s| &s.id == d))
            .and_then(|i| self.rows.row_data(i))
    }

    pub fn show(&self, app: &AppWindow, user: &[Event], worker: &[Event], boot: &str) {
        let log = Log::from_files(&self.plan, user, worker);
        let log = &log;
        let last: BTreeMap<&str, &Event> = owned(&self.plan, Process::User, user)
            .chain(owned(&self.plan, Process::Worker, worker))
            .map(|e| (e.step.as_str(), e))
            .collect();
        let mut rebooting = 0;
        let mut current: Option<usize> = None;
        for (i, step) in self.plan.steps.iter().enumerate() {
            let Some(mut row) = self.rows.row_data(i) else {
                continue;
            };
            let status = log.status(&step.id);
            let event = last.get(step.id.as_str()).filter(|_| status.is_some());
            row.state = state(status);
            let own = matches!(
                step.action,
                StepAction::Drivers(_) | StepAction::DriversAll | StepAction::AppxRemove(_)
            );
            row.detail = match (status, event) {
                (Some(StepStatus::Failed | StepStatus::Skipped), Some(e)) => {
                    e.tail.last().map(String::as_str).unwrap_or_default().into()
                }
                (Some(_), Some(e)) if own => {
                    e.tail.last().map(String::as_str).unwrap_or_default().into()
                }
                _ => SharedString::new(),
            };
            let because = (status == Some(StepStatus::Skipped))
                .then(|| self.because(step, log))
                .flatten();
            row.because = because.as_ref().map(|b| b.name.clone()).unwrap_or_default();
            row.because_kind = because.map(|b| b.kind).unwrap_or_default();
            if status == Some(StepStatus::RebootNeeded) {
                if event.is_some_and(|e| e.boot == boot) {
                    rebooting += 1;
                } else {
                    row.state = StepState::Ok;
                }
            }
            if status == Some(StepStatus::Started) && current.is_none() {
                current = Some(i);
            }
            if self.rows.row_data(i).as_ref() != Some(&row) {
                self.rows.set_row_data(i, row);
            }
        }

        let wizard = app.global::<Wizard>();
        let count = |states: &[StepState]| {
            self.rows
                .iter()
                .filter(|r| states.contains(&r.state))
                .count() as i32
        };
        wizard.set_done(log.progress(&self.plan).0 as i32);
        wizard.set_ok_count(count(&[StepState::Ok]));
        wizard.set_fail_count(count(&[StepState::Failed]));
        wizard.set_skip_count(count(&[StepState::Skipped, StepState::AlreadyDone]));
        wizard.set_reboot_count(rebooting);
        wizard.set_reboot_pending(log.reboot_pending(boot));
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
        let row = current.and_then(|i| self.rows.row_data(i));
        let tail = current
            .and_then(|i| last.get(self.plan.steps[i].id.as_str()))
            .map(|e| e.tail.as_slice())
            .unwrap_or_default();
        wizard.set_tail(strings(tail));
        wizard.set_current(row.unwrap_or_default());
    }
}
