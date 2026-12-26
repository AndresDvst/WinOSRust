use std::collections::BTreeSet;
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use winosrust_core::plan::Plan;

use crate::sys::fake;
use crate::{AppWindow, PhaseCount, StepRow, StepState, Wizard};

pub struct Progress {
    deps: Vec<Vec<usize>>,
    rows: Rc<VecModel<StepRow>>,
    current: Option<usize>,
    retried: BTreeSet<usize>,
}

impl Progress {
    pub fn new(plan: &Plan, rows: Vec<StepRow>) -> Self {
        let index = |id: &String| plan.steps.iter().position(|s| &s.id == id);
        let deps = plan
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                if s.phase == 9 {
                    (0..i).collect()
                } else {
                    s.deps.iter().filter_map(index).collect()
                }
            })
            .collect();
        Self {
            deps,
            rows: Rc::new(VecModel::from(rows)),
            current: None,
            retried: BTreeSet::new(),
        }
    }

    pub fn model(&self) -> ModelRc<StepRow> {
        ModelRc::from(self.rows.clone())
    }

    fn state(&self, i: usize) -> StepState {
        self.rows
            .row_data(i)
            .map_or(StepState::Pending, |r| r.state)
    }

    fn set(&self, i: usize, state: StepState, detail: &str, because: &str) {
        if let Some(mut row) = self.rows.row_data(i) {
            row.state = state;
            row.detail = detail.into();
            row.because = because.into();
            self.rows.set_row_data(i, row);
        }
    }

    fn pending(&self) -> Option<usize> {
        (0..self.rows.row_count()).find(|i| self.state(*i) == StepState::Pending)
    }

    fn blocked(&self, i: usize) -> Option<usize> {
        if self.rows.row_data(i).is_some_and(|r| r.phase == 9) {
            return None;
        }
        self.deps[i]
            .iter()
            .copied()
            .find(|d| matches!(self.state(*d), StepState::Failed | StepState::Skipped))
    }

    fn finish(&self, i: usize) {
        let id = self.rows.row_data(i).map(|r| r.id).unwrap_or_default();
        let (state, detail) = fake::outcome(&id, self.retried.contains(&i));
        self.set(i, state, detail, "");
    }

    fn skip(&self, i: usize, bad: usize) {
        let name = self.rows.row_data(bad).map(|r| r.name).unwrap_or_default();
        self.set(i, StepState::Skipped, "", &name);
    }

    pub fn tick(&mut self) -> bool {
        if let Some(i) = self.current.take() {
            self.finish(i);
        }
        while let Some(i) = self.pending() {
            match self.blocked(i) {
                Some(bad) => self.skip(i, bad),
                None => {
                    self.set(i, StepState::Started, "", "");
                    self.current = Some(i);
                    return true;
                }
            }
        }
        false
    }

    pub fn advance_to(&mut self, phase: i32) {
        while let Some(i) = self.pending() {
            if self.rows.row_data(i).is_none_or(|r| r.phase > phase) {
                return;
            }
            match self.blocked(i) {
                Some(bad) => self.skip(i, bad),
                None => self.finish(i),
            }
        }
    }

    pub fn retry(&mut self, item: &str) -> bool {
        let rows: Vec<StepRow> = self.rows.iter().collect();
        let failed = |r: &StepRow| r.state == StepState::Failed && r.item == item;
        if !rows.iter().any(failed) {
            return false;
        }
        for (i, row) in rows.iter().enumerate() {
            if row.phase == 9 || row.state == StepState::Skipped || failed(row) {
                if failed(row) {
                    self.retried.insert(i);
                }
                self.set(i, StepState::Pending, "", "");
            }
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
        wizard.set_done(count(&[
            StepState::Ok,
            StepState::AlreadyDone,
            StepState::Failed,
            StepState::Skipped,
            StepState::RebootNeeded,
        ]));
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
