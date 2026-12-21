//! The run's peer: a child of the host that reads its wake context and derives its next request from the stored
//! operation.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

use tod_core::ports::sandbox::{COMMAND_V1, Presence};
use tod_core::records::{CancelRule, CorrelationId, OperationState, Timestamp, Trigger, WaitState};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd, ToolRequest, WaitRequest};
use tod_runner_child::wire;

use crate::agent::Share;
use crate::{NAP_MS, PEER_LOG, Plan, RETOOL, effect, plan};

fn note(root: &Path, line: &str) {
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(PEER_LOG));
    if let Ok(mut log) = log {
        let stamp = if crate::feed::timed() {
            format!(" at_ms={}", crate::feed::unix_ms())
        } else {
            String::new()
        };
        let whole = format!("{} {line}{stamp}\n", std::process::id());
        let _ = log.write_all(whole.as_bytes());
    }
}

/// The peer exits with status 0 when the host's pipe ends before a reply and with status 10 on a frame it
/// cannot read.
fn ask(root: &Path, request: &RunRequest) -> RunReply {
    let frame = wire::request_frame(request).expect("the request fits one frame");
    let mut out = io::stdout().lock();
    if out.write_all(&frame).and_then(|()| out.flush()).is_err() {
        note(root, "end write-failed");
        std::process::exit(0);
    }
    match wire::read_reply(&mut io::stdin().lock()) {
        Ok(Some(reply)) => reply,
        Ok(None) => {
            note(root, "end host-closed");
            std::process::exit(0);
        }
        Err(fault) => {
            note(root, &format!("end fault {fault:?}"));
            std::process::exit(10);
        }
    }
}

fn refused(root: &Path, at: &str, reply: &RunReply) -> ! {
    let tag = match reply {
        RunReply::Refused(refusal) => format!("{refusal:?}"),
        RunReply::Effect(_, state) => format!("Effect({state:?})"),
        _ => "another reply".to_owned(),
    };
    note(root, &format!("end {at} {tag}"));
    std::process::exit(11);
}

fn step(root: &Path, at: &str, step: Step) {
    match ask(root, &RunRequest::CommitStep(step)) {
        RunReply::Stepped => note(root, &format!("stepped {at}")),
        other => refused(root, at, &other),
    }
}

/// Under the wait plan the peer parks behind one wait whose correlation id holds the task id's bits, and it
/// goes on to the effect once the wake context shows that wait settled. Without a stored operation, the peer
/// commits a continuing step that marks the pending events handled and stores the effect's intent. The peer
/// commits the finishing step only after the wake context or an effect reply reports `Confirmed`.
pub fn play(root: &Path) -> ! {
    note(root, "start");
    let context = match ask(root, &RunRequest::WakeContext) {
        RunReply::WakeContext(context) => context,
        other => refused(root, "wake", &other),
    };
    let stored = context.operations.first().map(|operation| operation.state);
    let wait = context.waits.first().map(|wait| wait.state);
    let named = if crate::feed::timed() {
        format!(" task={}", context.task.id)
    } else {
        String::new()
    };
    note(
        root,
        &format!(
            "wake operation={stored:?} wait={wait:?} pending={}{named}",
            context.pending_events.len()
        ),
    );
    if let Some(nap) = crate::number(NAP_MS) {
        std::thread::sleep(std::time::Duration::from_millis(nap as u64));
        note(root, "napped");
    }
    let think = crate::number(crate::feed::THINK_MS).map(|millis| std::time::Duration::from_millis(millis as u64));
    for _ in 0..crate::number(crate::feed::TURNS).unwrap_or(0) {
        if let Some(think) = think {
            std::thread::sleep(think);
        }
        step(
            root,
            "think",
            Step::new(vec![], vec![], vec![], StepEnd::Continue),
        );
    }
    let parks = plan() == Plan::Wait || plan().tools();
    let seen = |state| context.waits.iter().any(|wait| wait.state == state);
    let share = if !parks || stored.is_some() || seen(WaitState::Completed) {
        Share::Whole
    } else if context.waits.is_empty() {
        Share::Half
    } else if seen(WaitState::Open) {
        Share::Skip
    } else {
        Share::Whole
    };
    let task = context.task.id.to_string();
    let mut pending = context.pending_events;
    let unhandled = pending.len();
    let turns = crate::agent::work(
        root,
        &task,
        share,
        &mut pending,
        &|request| ask(root, request),
        &|line| note(root, line),
    );
    if let Err(reply) = turns {
        refused(root, "work", &reply);
    }
    let stored = if unhandled > 0 && pending.is_empty() {
        Some(OperationState::Intended)
    } else {
        stored
    };
    let model_turn = |turn: u32| {
        let question = format!("question {turn} of the task").into_bytes();
        // A turn answered `Busy` sent nothing, so the peer asks again, up to 20 times.
        let mut busy = 0;
        loop {
            match ask(root, &RunRequest::ModelCall(question.clone())) {
                RunReply::Model(answer) => {
                    note(root, &format!("model turn {turn}: {} bytes", answer.len()));
                    break;
                }
                RunReply::Refused(RunRefusal::Busy) if busy < 20 => {
                    busy += 1;
                    note(root, &format!("model turn {turn}: busy {busy}"));
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                // A fault whose recovery permits a new call is followed by one.
                RunReply::Refused(RunRefusal::Recover(recovery)) if busy < 20 => {
                    busy += 1;
                    note(root, &format!("model turn {turn}: fault, {recovery:?}"));
                }
                other => refused(root, "model", &other),
            }
        }
    };
    let agent = plan() == Plan::Agent;
    if plan() == Plan::Model && stored.is_none() {
        model_turn(1);
        model_turn(2);
    }
    if plan().tools() && stored.is_none() {
        let park = |at: &str, handled| {
            step(root, at, Step::new(handled, vec![], vec![], StepEnd::Park));
            std::process::exit(0);
        };
        let call_tool = || {
            let command = vec![COMMAND_V1, b'r', b'u', b'n'];
            match ask(root, &RunRequest::RunTool(ToolRequest::new(command))) {
                RunReply::Correlation(job) => note(root, &format!("tool job {job}")),
                other => refused(root, "tool", &other),
            }
        };
        let retool = std::env::var(RETOOL).is_ok_and(|set| !set.is_empty());
        // A call whose wait timed out or was cancelled is made again as a new call.
        let state = |state| context.waits.iter().find(|call| call.state == state);
        match state(WaitState::Completed).or(state(WaitState::Open)) {
            None => {
                if !context.waits.is_empty() {
                    let states: Vec<_> = context.waits.iter().map(|call| call.state).collect();
                    note(root, &format!("calling again behind {states:?}"));
                }
                if agent {
                    model_turn(1);
                }
                call_tool();
                park("park", std::mem::take(&mut pending));
            }
            Some(call) if call.state == WaitState::Open => {
                let job = call.correlation_id;
                let probe = RunRequest::JobRead {
                    job,
                    from: 0,
                    max: 0,
                };
                let presence = match ask(root, &probe) {
                    RunReply::Presence(presence) => presence,
                    other => refused(root, "probe", &other),
                };
                note(root, &format!("open call, job {presence:?}"));
                if retool && presence == Presence::Gone && context.waits.len() == 1 {
                    call_tool();
                }
                park("park-again", vec![]);
            }
            Some(call) => {
                let recall = std::env::var(crate::RECALL).is_ok_and(|set| !set.is_empty());
                let settled = |call: &&tod_core::records::Wait| call.state == WaitState::Completed;
                let newest_first: Vec<CorrelationId> = if recall {
                    let ids = context.waits.iter().filter(settled).map(|call| call.correlation_id);
                    ids.rev().collect()
                } else {
                    vec![call.correlation_id]
                };
                let mut read_one = false;
                for job in newest_first {
                    let read = RunRequest::JobRead {
                        job,
                        from: 0,
                        max: 64,
                    };
                    match ask(root, &read) {
                        RunReply::JobLog { bytes, next } => {
                            note(root, &format!("job log {} bytes, next {next}", bytes.len()));
                            read_one = true;
                            break;
                        }
                        RunReply::Refused(RunRefusal::Invalid) if recall => {
                            note(root, &format!("job log refused, job {job}"));
                        }
                        other => refused(root, "log", &other),
                    }
                }
                if !read_one {
                    if state(WaitState::Open).is_some() {
                        park("park-again", vec![]);
                    }
                    note(root, "calling again behind a refused read");
                    call_tool();
                    park("park-recall", std::mem::take(&mut pending));
                }
                if agent {
                    model_turn(2);
                }
            }
        }
    }
    if plan() == Plan::Wait && stored.is_none() {
        let correlation: CorrelationId = context
            .task
            .id
            .to_string()
            .parse()
            .expect("an id's text names an id of each type");
        let far = match crate::number(crate::WAIT_MS) {
            Some(millis) => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                let now = now.map_or(0, |since| since.as_millis() as u64);
                Timestamp::from_millis(now + millis as u64)
            }
            None => Timestamp::from_millis(4_000_000_000_000),
        };
        let request = WaitRequest::new(
            correlation,
            Trigger::CompletionEvent,
            far,
            CancelRule::WithTask,
        );
        match wait {
            None => {
                let handled = std::mem::take(&mut pending);
                step(
                    root,
                    "park",
                    Step::new(handled, vec![request], vec![], StepEnd::Park),
                );
                std::process::exit(0);
            }
            Some(WaitState::Open) => {
                step(
                    root,
                    "park-again",
                    Step::new(vec![], vec![], vec![], StepEnd::Park),
                );
                std::process::exit(0);
            }
            Some(_) => {}
        }
    }
    if stored.is_none() {
        let handled = std::mem::take(&mut pending);
        let intent = Step::new(handled, vec![], vec![effect()], StepEnd::Continue);
        step(root, "continue", intent);
    }
    if stored != Some(OperationState::Confirmed) {
        match ask(root, &RunRequest::RequestEffect(effect())) {
            RunReply::Effect(_, OperationState::Confirmed) => note(root, "effect confirmed"),
            other => refused(root, "effect", &other),
        }
    }
    step(
        root,
        "finish",
        Step::new(pending, vec![], vec![], StepEnd::Finish),
    );
    note(root, "end finished");
    std::process::exit(0);
}
