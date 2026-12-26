use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::plan::{Plan, Process, Step, StepAction};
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
    pub fn parse(bytes: &[u8]) -> Result<Vec<Event>, LogError> {
        let complete = bytes.ends_with(b"\n");
        let lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
        let mut events = Vec::with_capacity(lines.len());
        for (i, line) in lines.iter().enumerate() {
            if line.trim_ascii().is_empty() {
                continue;
            }
            match serde_json::from_slice::<Event>(line) {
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

    pub fn from_lines(bytes: &[u8]) -> Result<Log, LogError> {
        Log::parse(bytes).map(|events| Log::from_events(&events))
    }

    pub fn from_files(plan: &Plan, user: &[Event], worker: &[Event]) -> Log {
        Log::from_events(owned(plan, Process::User, user).chain(owned(
            plan,
            Process::Worker,
            worker,
        )))
    }

    pub fn from_events<'e, I: IntoIterator<Item = &'e Event>>(events: I) -> Log {
        let mut last = BTreeMap::new();
        for e in events {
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

    pub fn rebooted(&self, step: &str) -> Option<&str> {
        self.last
            .get(step)
            .filter(|(status, _)| *status == StepStatus::RebootNeeded)
            .map(|(_, boot)| boot.as_str())
    }

    fn finished(&self, step: &str) -> bool {
        self.status(step).is_some_and(StepStatus::finished)
    }

    pub fn progress(&self, plan: &Plan) -> (usize, usize) {
        let done = plan.steps.iter().filter(|s| self.finished(&s.id)).count();
        (done, plan.steps.len())
    }

    pub fn retry(
        &mut self,
        plan: &Plan,
        items: &[ItemId],
        me: Process,
        boot: &str,
        t: u64,
    ) -> Vec<Event> {
        let by_id: BTreeMap<&str, &Step> = plan.steps.iter().map(|s| (s.id.as_str(), s)).collect();
        let mut held: BTreeSet<&str> = BTreeSet::new();
        let mut stack: Vec<&Step> = plan
            .steps
            .iter()
            .filter(|s| s.item().is_some_and(|i| items.iter().any(|x| x == i)))
            .collect();
        while let Some(s) = stack.pop() {
            if held.insert(&s.id) {
                stack.extend(s.deps.iter().filter_map(|d| by_id.get(d.as_str()).copied()));
            }
        }
        let clear: Vec<String> = plan
            .steps
            .iter()
            .filter(|s| s.process == me)
            .filter(|s| match self.status(&s.id) {
                None => false,
                Some(_) if s.phase == 9 => true,
                Some(StepStatus::Skipped) => true,
                Some(StepStatus::Failed) => s.item().is_none() || held.contains(s.id.as_str()),
                Some(_) => false,
            })
            .map(|s| s.id.clone())
            .collect();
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

    pub fn reboot_pending(&self, boot_id: &str) -> bool {
        self.last
            .values()
            .any(|(status, boot)| *status == StepStatus::RebootNeeded && boot == boot_id)
    }
}

pub fn owned<'e>(
    plan: &'e Plan,
    me: Process,
    events: &'e [Event],
) -> impl Iterator<Item = &'e Event> + 'e {
    events
        .iter()
        .filter(move |e| plan.steps.iter().any(|s| s.id == e.step && s.process == me))
}

pub fn append_line(path: &Path, event: &Event) -> io::Result<()> {
    let mut line = event.to_line().map_err(io::Error::other)?;
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    let mut old = Vec::new();
    file.read_to_end(&mut old)?;
    let mut keep = old.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    if keep < old.len() && serde_json::from_slice::<Event>(&old[keep..]).is_ok() {
        keep = old.len();
        line.insert(0, '\n');
    }
    file.set_len(keep as u64)?;
    file.seek(SeekFrom::Start(keep as u64))?;
    file.write_all(line.as_bytes())?;
    file.sync_all()
}

pub fn next_action(plan: &Plan, log: &Log, me: Process, boot_id: &str) -> Next {
    let reboot = log.reboot_pending(boot_id);
    let asked = log
        .last
        .values()
        .any(|(status, _)| *status == StepStatus::RebootNeeded);
    let held = |s: &Step| reboot && (7..=8).contains(&s.phase);
    let by_id: BTreeMap<&str, &Step> = plan.steps.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut wait = false;
    let mut pending = false;
    for s in plan.steps.iter().filter(|s| s.process == me) {
        if log.finished(&s.id) {
            continue;
        }
        pending = true;
        let gate = s.phase == 9 || (!asked && (7..=8).contains(&s.phase));
        let deps: Vec<&Step> = s
            .deps
            .iter()
            .filter_map(|d| by_id.get(d.as_str()).copied())
            .collect();
        if s.phase < 9
            && let Some(bad) = deps.iter().find(|d| {
                let ran_is_enough = matches!(
                    (&s.action, &d.action),
                    (StepAction::TweaksUser(_), StepAction::Tweaks(_))
                );
                log.status(&d.id).is_some_and(|st| {
                    st.finished() && !st.succeeded() && !(ran_is_enough && st == StepStatus::Failed)
                })
            })
        {
            return Next::Skip {
                step: s.id.clone(),
                because: bad.id.clone(),
            };
        }
        let open: Vec<&Step> = plan
            .steps
            .iter()
            .filter(|o| gate && o.phase < s.phase)
            .chain(deps)
            .filter(|d| !log.finished(&d.id))
            .collect();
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
