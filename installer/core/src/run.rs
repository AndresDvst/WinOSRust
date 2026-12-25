use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::plan::{Plan, Process, Step};
use crate::rules::ItemId;
use crate::state::UndoEntry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StepStatus {
    Started,
    Ok,
    AlreadyDone,
    Failed,
    Skipped,
    RebootNeeded,
    Retry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub t: u64,
    pub boot: String,
    pub step: String,
    pub status: StepStatus,
    pub code: Option<i64>,
    #[serde(default)]
    pub ms: u64,
    #[serde(default)]
    pub tail: Vec<String>,
    #[serde(default)]
    pub undo: Vec<UndoEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Log {
    last: BTreeMap<String, (StepStatus, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Run(String),
    Skip { step: String, because: String },
    Wait,
    NeedReboot,
    Done,
}

impl StepStatus {
    fn finished(self) -> bool {
        !matches!(self, StepStatus::Started | StepStatus::Retry)
    }

    pub(crate) fn succeeded(self) -> bool {
        matches!(
            self,
            StepStatus::Ok | StepStatus::AlreadyDone | StepStatus::RebootNeeded
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for LogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "event line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for LogError {}

impl Event {
    pub fn to_line(&self) -> serde_json::Result<String> {
        serde_json::to_string(self).map(|line| line + "\n")
    }
}

impl Log {
    pub fn parse(text: &str) -> Result<Vec<Event>, LogError> {
        let complete = text.ends_with('\n');
        let lines: Vec<&str> = text.lines().collect();
        let mut events = Vec::with_capacity(lines.len());
        for (i, line) in lines.iter().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Event>(line) {
                Ok(event) => events.push(event),
                Err(_) if !complete && i + 1 == lines.len() => {}
                Err(err) => {
                    return Err(LogError {
                        line: i + 1,
                        message: err.to_string(),
                    });
                }
            }
        }
        Ok(events)
    }

    pub fn from_lines(text: &str) -> Result<Log, LogError> {
        Log::parse(text).map(|events| Log::from_events(&events))
    }

    pub fn from_events<'e, I: IntoIterator<Item = &'e Event>>(events: I) -> Log {
        let mut ordered: Vec<&Event> = events.into_iter().collect();
        ordered.sort_by_key(|e| e.t);
        let mut last = BTreeMap::new();
        for e in ordered {
            if e.status == StepStatus::Retry {
                last.remove(&e.step);
            } else {
                last.insert(e.step.clone(), (e.status, e.boot.clone()));
            }
        }
        Log { last }
    }

    pub fn steps(&self) -> impl Iterator<Item = (&str, StepStatus)> {
        self.last
            .iter()
            .map(|(step, (status, _))| (step.as_str(), *status))
    }

    pub fn status(&self, step: &str) -> Option<StepStatus> {
        self.last.get(step).map(|(status, _)| *status)
    }

    fn finished(&self, step: &str) -> bool {
        self.status(step).is_some_and(StepStatus::finished)
    }

    pub fn progress(&self, plan: &Plan) -> (usize, usize) {
        let done = plan.steps.iter().filter(|s| self.finished(&s.id)).count();
        (done, plan.steps.len())
    }

    pub fn retry(&mut self, plan: &Plan, items: &[ItemId], boot: &str, t: u64) -> Vec<Event> {
        let by_id: BTreeMap<&str, &Step> = plan.steps.iter().map(|s| (s.id.as_str(), s)).collect();
        let bad = |id: &str| {
            matches!(
                self.status(id),
                Some(StepStatus::Failed | StepStatus::Skipped)
            )
        };
        let mut stack: Vec<&Step> = plan
            .steps
            .iter()
            .filter(|s| bad(&s.id) && s.item().is_none_or(|i| items.iter().any(|x| x == i)))
            .collect();
        let mut clear: BTreeSet<&str> = plan
            .steps
            .iter()
            .filter(|s| s.phase == 9 || self.status(&s.id) == Some(StepStatus::Skipped))
            .map(|s| s.id.as_str())
            .collect();
        while let Some(s) = stack.pop() {
            if clear.insert(&s.id) || s.phase != 9 {
                stack.extend(
                    s.deps
                        .iter()
                        .filter(|d| bad(d) && !clear.contains(d.as_str()))
                        .filter_map(|d| by_id.get(d.as_str()).copied()),
                );
            }
        }
        let clear: BTreeSet<String> = clear.into_iter().map(str::to_owned).collect();
        let mut events = Vec::new();
        for s in &plan.steps {
            if clear.contains(&s.id) && self.last.remove(&s.id).is_some() {
                events.push(Event {
                    t,
                    boot: boot.to_owned(),
                    step: s.id.clone(),
                    status: StepStatus::Retry,
                    code: None,
                    ms: 0,
                    tail: vec![],
                    undo: vec![],
                });
            }
        }
        events
    }

    fn reboot_pending(&self, boot_id: &str) -> bool {
        self.last
            .values()
            .any(|(status, boot)| *status == StepStatus::RebootNeeded && boot == boot_id)
    }
}

pub fn next_action(plan: &Plan, log: &Log, me: Process, boot_id: &str) -> Next {
    let reboot = log.reboot_pending(boot_id);
    let held = |s: &Step| reboot && (7..=8).contains(&s.phase);
    let by_id: BTreeMap<&str, &Step> = plan.steps.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut wait = false;
    let mut pending = false;
    for s in plan.steps.iter().filter(|s| s.process == me) {
        if log.finished(&s.id) {
            continue;
        }
        pending = true;
        let deps: Vec<&Step> = if s.phase == 9 {
            plan.steps.iter().filter(|o| o.phase < 9).collect()
        } else {
            s.deps
                .iter()
                .filter_map(|d| by_id.get(d.as_str()).copied())
                .collect()
        };
        if s.phase < 9
            && let Some(bad) = deps.iter().find(|d| {
                log.status(&d.id)
                    .is_some_and(|st| st.finished() && !st.succeeded())
            })
        {
            return Next::Skip {
                step: s.id.clone(),
                because: bad.id.clone(),
            };
        }
        let open: Vec<&&Step> = deps.iter().filter(|d| !log.finished(&d.id)).collect();
        if open.is_empty() {
            if held(s) {
                continue;
            }
            return Next::Run(s.id.clone());
        }
        wait |= open.iter().any(|d| d.process != me && !held(d));
    }
    match (pending, wait) {
        (false, _) => Next::Done,
        (true, true) => Next::Wait,
        (true, false) => Next::NeedReboot,
    }
}
