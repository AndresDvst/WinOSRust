use winosrust_core::plan::{Plan, Process, Step, StepAction};
use winosrust_core::rules::TweakLevel;
use winosrust_core::run::{Event, Log, Next, StepStatus, next_action, owned};

use Process::{User, Worker};

fn step(id: &str, phase: u8, process: Process, deps: &[&str]) -> Step {
    let action = match id.split_once(':') {
        Some((_, item)) => StepAction::Install(item.into()),
        None if phase == 9 => StepAction::Summary,
        None => StepAction::RestorePoint,
    };
    Step {
        id: id.into(),
        phase,
        process,
        action,
        deps: deps.iter().map(|d| d.to_string()).collect(),
    }
}

fn plan() -> Plan {
    Plan {
        steps: vec![
            step("restore", 1, Worker, &[]),
            step("drivers", 3, Worker, &["restore"]),
            step("install:git", 5, Worker, &[]),
            step("scoop", 5, User, &["install:git"]),
            step("install:kopuz", 6, User, &["scoop"]),
            step("install:argus", 6, Worker, &[]),
            step("winrust:topbar", 7, Worker, &[]),
            step("post:kopuz", 8, User, &["install:kopuz"]),
            step("summary", 9, User, &[]),
        ],
        ..Plan::default()
    }
}

fn ev(step: &str, status: StepStatus, boot: &str) -> Event {
    Event {
        t: 0,
        boot: boot.into(),
        step: step.into(),
        status,
        code: None,
        ms: 0,
        tail: vec![],
        undo: vec![],
    }
}

fn log(events: &[(&str, StepStatus)]) -> Log {
    let events: Vec<Event> = events.iter().map(|(s, st)| ev(s, *st, "b1")).collect();
    Log::from_events(&events)
}

fn run(id: &str) -> Next {
    Next::Run(id.into())
}

use StepStatus::*;

#[test]
fn steps_run_in_plan_order_for_each_process() {
    let p = plan();
    assert_eq!(
        next_action(&p, &Log::default(), Worker, "b1"),
        run("restore")
    );
    let l = log(&[("restore", Ok)]);
    assert_eq!(next_action(&p, &l, Worker, "b1"), run("drivers"));
    assert_eq!(next_action(&p, &l, User, "b1"), Next::Wait);
}

#[test]
fn the_last_status_of_a_step_wins() {
    let l = log(&[("restore", Started), ("restore", Failed), ("restore", Ok)]);
    assert_eq!(l.status("restore"), Some(Ok));
    assert_eq!(l.status("drivers"), None);
}

#[test]
fn dependents_of_a_failed_step_are_skipped() {
    let p = plan();
    let l = log(&[("restore", Failed)]);
    assert_eq!(
        next_action(&p, &l, Worker, "b1"),
        Next::Skip {
            step: "drivers".into(),
            because: "restore".into()
        }
    );
    let l = log(&[("restore", Ok), ("drivers", Ok), ("install:git", Failed)]);
    assert_eq!(
        next_action(&p, &l, User, "b1"),
        Next::Skip {
            step: "scoop".into(),
            because: "install:git".into()
        }
    );
    let l = log(&[
        ("restore", Ok),
        ("drivers", Ok),
        ("install:git", Failed),
        ("scoop", Skipped),
    ]);
    assert_eq!(
        next_action(&p, &l, User, "b1"),
        Next::Skip {
            step: "install:kopuz".into(),
            because: "scoop".into()
        }
    );
}

#[test]
fn the_user_tweaks_run_after_a_partial_machine_pass_but_not_after_a_skipped_one() {
    let at = |id: &str, process: Process, action: StepAction, deps: &[&str]| Step {
        id: id.into(),
        phase: 2,
        process,
        action,
        deps: deps.iter().map(|d| d.to_string()).collect(),
    };
    let p = Plan {
        steps: vec![
            step("restore", 1, Worker, &[]),
            at(
                "tweaks",
                Worker,
                StepAction::Tweaks(TweakLevel::Extremo),
                &["restore"],
            ),
            at(
                "tweaks-user",
                User,
                StepAction::TweaksUser(TweakLevel::Extremo),
                &["tweaks"],
            ),
            at("other", User, StepAction::RestorePoint, &["tweaks"]),
        ],
        ..Plan::default()
    };
    let l = log(&[("restore", Ok), ("tweaks", Started)]);
    assert_eq!(next_action(&p, &l, User, "b1"), Next::Wait);
    let l = log(&[("restore", Ok), ("tweaks", Failed)]);
    assert_eq!(next_action(&p, &l, User, "b1"), run("tweaks-user"));
    let l = log(&[("restore", Ok), ("tweaks", Failed), ("tweaks-user", Ok)]);
    assert_eq!(
        next_action(&p, &l, User, "b1"),
        Next::Skip {
            step: "other".into(),
            because: "tweaks".into()
        }
    );
    let l = log(&[("restore", Failed), ("tweaks", Skipped)]);
    assert_eq!(
        next_action(&p, &l, User, "b1"),
        Next::Skip {
            step: "tweaks-user".into(),
            because: "tweaks".into()
        }
    );
}

#[test]
fn already_installed_steps_count_as_done() {
    let p = plan();
    let l = log(&[
        ("restore", Ok),
        ("drivers", Ok),
        ("install:git", AlreadyDone),
    ]);
    assert_eq!(next_action(&p, &l, User, "b1"), run("scoop"));
}

#[test]
fn waits_for_a_step_the_other_process_is_running() {
    let p = plan();
    let l = log(&[("restore", Ok), ("drivers", Ok), ("install:git", Started)]);
    assert_eq!(next_action(&p, &l, User, "b1"), Next::Wait);
    assert_eq!(next_action(&p, &l, Worker, "b1"), run("install:git"));
}

#[test]
fn a_pending_reboot_holds_phases_seven_and_eight_until_the_next_boot() {
    let p = plan();
    let done = [
        ("restore", Ok),
        ("drivers", RebootNeeded),
        ("install:git", Ok),
        ("install:argus", Ok),
    ];
    let l = log(&done);
    assert_eq!(next_action(&p, &l, Worker, "b1"), Next::NeedReboot);
    assert_eq!(next_action(&p, &l, User, "b1"), run("scoop"));
    assert_eq!(next_action(&p, &l, Worker, "b2"), run("winrust:topbar"));
    let mut more = done.to_vec();
    more.extend([("scoop", Ok), ("install:kopuz", Ok)]);
    let l = log(&more);
    assert_eq!(next_action(&p, &l, User, "b1"), Next::NeedReboot);
    assert_eq!(next_action(&p, &l, User, "b2"), run("post:kopuz"));
}

#[test]
fn phases_seven_and_eight_wait_for_earlier_steps_that_may_still_ask_for_a_reboot() {
    let p = plan();
    let next = |events: &[(&str, StepStatus)], me| next_action(&p, &log(events), me, "b1");
    let mut events = vec![
        ("restore", Ok),
        ("drivers", Ok),
        ("install:git", Ok),
        ("install:argus", Ok),
        ("scoop", Ok),
        ("install:kopuz", Started),
    ];
    assert_eq!(next(&events, Worker), Next::Wait);
    events.push(("install:kopuz", RebootNeeded));
    assert_eq!(next(&events, Worker), Next::NeedReboot);
    assert_eq!(next(&events, User), Next::NeedReboot);
    events.pop();
    events.push(("install:kopuz", Ok));
    assert_eq!(next(&events, Worker), run("winrust:topbar"));
    assert_eq!(next(&events, User), Next::Wait);
    events.push(("winrust:topbar", Ok));
    assert_eq!(next(&events, User), run("post:kopuz"));
}

#[test]
fn a_failed_earlier_step_does_not_skip_phases_seven_and_eight() {
    let p = plan();
    let l = log(&[
        ("restore", Ok),
        ("drivers", Failed),
        ("install:git", Ok),
        ("install:argus", Failed),
        ("scoop", Ok),
        ("install:kopuz", Ok),
    ]);
    assert_eq!(next_action(&p, &l, Worker, "b1"), run("winrust:topbar"));
}

#[test]
fn the_summary_waits_for_every_other_step_and_then_all_is_done() {
    let p = plan();
    let mut all: Vec<(&str, StepStatus)> = p
        .steps
        .iter()
        .filter(|s| s.phase < 9 && s.id != "post:kopuz")
        .map(|s| (s.id.as_str(), Ok))
        .collect();
    assert_eq!(next_action(&p, &log(&all), User, "b1"), run("post:kopuz"));
    assert_eq!(next_action(&p, &log(&all), Worker, "b1"), Next::Done);
    all.push(("post:kopuz", Failed));
    assert_eq!(next_action(&p, &log(&all), User, "b1"), run("summary"));
    all.push(("summary", Ok));
    assert_eq!(next_action(&p, &log(&all), User, "b1"), Next::Done);
}

#[test]
fn a_step_started_in_an_earlier_boot_runs_again() {
    let p = plan();
    let events = [ev("restore", Started, "b1")];
    let l = Log::from_events(&events);
    assert_eq!(next_action(&p, &l, Worker, "b2"), run("restore"));
    assert_eq!(next_action(&p, &l, User, "b2"), Next::Wait);
}

#[test]
fn progress_counts_finished_steps() {
    let p = plan();
    let l = log(&[
        ("restore", Ok),
        ("drivers", Skipped),
        ("install:git", Started),
    ]);
    assert_eq!(l.progress(&p), (2, 9));
}

fn replay(l: &Log, extra: &[Event]) -> Log {
    let mut events: Vec<Event> = l
        .steps()
        .map(|(step, status)| ev(step, status, "b1"))
        .collect();
    events.extend(extra.iter().cloned());
    Log::from_events(&events)
}

fn kopuz() -> Vec<String> {
    vec!["kopuz".to_string()]
}

fn ids(events: &[Event]) -> Vec<&str> {
    events.iter().map(|e| e.step.as_str()).collect()
}

#[test]
fn retry_runs_failed_items_and_what_they_held_back() {
    let p = plan();
    let mut l = log(&[
        ("restore", Ok),
        ("drivers", Ok),
        ("install:git", Ok),
        ("scoop", Ok),
        ("install:kopuz", Failed),
        ("install:argus", Failed),
        ("winrust:topbar", Ok),
        ("post:kopuz", Skipped),
        ("summary", Ok),
    ]);
    let events = l.retry(&p, &kopuz(), User, "b1", 5);
    assert_eq!(l.status("install:kopuz"), None);
    assert_eq!(l.status("post:kopuz"), None);
    assert_eq!(l.status("summary"), None);
    assert_eq!(l.status("install:argus"), Some(Failed));
    assert_eq!(next_action(&p, &l, User, "b1"), run("install:kopuz"));
    assert_eq!(next_action(&p, &l, Worker, "b1"), Next::Done);
    assert!(
        events
            .iter()
            .all(|e| e.status == Retry && e.t == 5 && e.boot == "b1")
    );
    assert_eq!(ids(&events), ["install:kopuz", "post:kopuz", "summary"]);
    assert!(l.retry(&p, &kopuz(), Worker, "b1", 5).is_empty());
}

#[test]
fn retry_also_reruns_the_failed_steps_an_item_depends_on() {
    let p = plan();
    let mut l = log(&[
        ("restore", Ok),
        ("drivers", Ok),
        ("install:git", Ok),
        ("scoop", Failed),
        ("install:kopuz", Skipped),
        ("install:argus", Ok),
        ("winrust:topbar", Ok),
        ("post:kopuz", Skipped),
        ("summary", Ok),
    ]);
    l.retry(&p, &kopuz(), User, "b1", 5);
    assert_eq!(next_action(&p, &l, User, "b1"), run("scoop"));
    let after = replay(&l, &[ev("scoop", Ok, "b1")]);
    assert_eq!(next_action(&p, &after, User, "b1"), run("install:kopuz"));
}

#[test]
fn retry_reruns_failed_steps_without_an_item() {
    let p = plan();
    let mut l = log(&[
        ("restore", Failed),
        ("drivers", Skipped),
        ("install:git", Ok),
    ]);
    assert!(l.retry(&p, &[], User, "b1", 5).is_empty());
    assert_eq!(l.status("restore"), Some(Failed));
    l.retry(&p, &[], Worker, "b1", 5);
    assert_eq!(l.status("restore"), None);
    assert_eq!(l.status("drivers"), None);
    assert_eq!(next_action(&p, &l, Worker, "b1"), run("restore"));
}

fn numbered(list: &[(&str, StepStatus)], from: u64) -> Vec<Event> {
    list.iter()
        .enumerate()
        .map(|(i, (step, status))| {
            let mut e = ev(step, *status, "b1");
            e.t = from + i as u64;
            e
        })
        .collect()
}

#[test]
fn each_process_retries_its_own_steps_in_either_order() {
    let p = plan();
    let worker = numbered(
        &[("restore", Ok), ("drivers", Ok), ("install:git", Failed)],
        0,
    );
    let user = numbered(
        &[
            ("scoop", Skipped),
            ("install:kopuz", Skipped),
            ("post:kopuz", Skipped),
            ("summary", Ok),
        ],
        10,
    );
    let mut runs = Vec::new();
    for user_first in [true, false] {
        let (mut user, mut worker) = (user.clone(), worker.clone());
        for me in if user_first {
            [User, Worker]
        } else {
            [Worker, User]
        } {
            let mut l = Log::from_files(&p, &user, &worker);
            let events = l.retry(&p, &kopuz(), me, "b2", 50);
            assert!(
                events
                    .iter()
                    .all(|e| p.steps.iter().any(|s| s.id == e.step && s.process == me))
            );
            match me {
                User => user.extend(events),
                Worker => worker.extend(events),
            }
        }
        runs.push((user, worker));
    }
    assert_eq!(ids(&runs[0].1[3..]), ["install:git"]);
    assert_eq!(
        ids(&runs[0].0[4..]),
        ["scoop", "install:kopuz", "post:kopuz", "summary"]
    );
    assert_eq!(runs[0], runs[1]);
    let l = Log::from_files(&p, &runs[0].0, &runs[0].1);
    assert_eq!(next_action(&p, &l, Worker, "b2"), run("install:git"));
    assert_eq!(next_action(&p, &l, User, "b2"), Next::Wait);
}

#[test]
fn retry_events_replay_from_the_log_files() {
    let p = plan();
    let mut worker = numbered(&[("restore", Ok), ("drivers", Ok), ("install:git", Ok)], 0);
    let mut user = numbered(&[("scoop", Failed), ("install:kopuz", Skipped)], 3);
    let mut l = Log::from_files(&p, &user, &worker);
    worker.extend(l.retry(&p, &kopuz(), Worker, "b1", 10));
    user.extend(l.retry(&p, &kopuz(), User, "b1", 10));
    let file = |events: &[Event]| -> Vec<u8> {
        events
            .iter()
            .flat_map(|e| e.to_line().expect("line").into_bytes())
            .collect()
    };
    let reread = Log::from_files(
        &p,
        &Log::parse(&file(&user)).expect("user"),
        &Log::parse(&file(&worker)).expect("worker"),
    );
    assert_eq!(reread, l);
    assert_eq!(next_action(&p, &reread, User, "b2"), run("scoop"));
}

#[test]
fn events_keep_file_order_even_when_the_clock_goes_back() {
    let mut started = ev("restore", Started, "b1");
    started.t = 1000;
    let mut ok = ev("restore", Ok, "b1");
    ok.t = 400;
    assert_eq!(Log::from_events(&[started, ok]).status("restore"), Some(Ok));
}

#[test]
fn a_step_status_comes_only_from_its_own_process_file() {
    let p = plan();
    let worker = [
        ev("restore", Ok, "b1"),
        ev("scoop", Ok, "b1"),
        ev("not-in-plan", Ok, "b1"),
    ];
    let user = [
        ev("scoop", Failed, "b1"),
        ev("restore", Failed, "b1"),
        ev("summary", Ok, "b1"),
    ];
    let l = Log::from_files(&p, &user, &worker);
    assert_eq!(l.status("restore"), Some(Ok));
    assert_eq!(l.status("scoop"), Some(Failed));
    assert_eq!(l.status("summary"), Some(Ok));
    assert_eq!(l.status("not-in-plan"), None);
    let owned: Vec<&str> = owned(&p, User, &user).map(|e| e.step.as_str()).collect();
    assert_eq!(owned, ["scoop", "summary"]);
}
