//! The run's peer: a child of the host that reads its wake context and derives its next request from the stored
//! operation.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

use tod_core::records::{CancelRule, CorrelationId, OperationState, Timestamp, Trigger, WaitState};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd, WaitRequest};
use tod_runner_child::wire;

use crate::{NAP_MS, PEER_LOG, effect, waits};

fn note(root: &Path, line: &str) {
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(PEER_LOG));
    if let Ok(mut log) = log {
        let whole = format!("{} {line}\n", std::process::id());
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
    note(
        root,
        &format!(
            "wake operation={stored:?} wait={wait:?} pending={}",
            context.pending_events.len()
        ),
    );
    if let Some(nap) = crate::number(NAP_MS) {
        std::thread::sleep(std::time::Duration::from_millis(nap as u64));
        note(root, "napped");
    }
    let mut pending = context.pending_events;
    if waits() && stored.is_none() {
        let correlation: CorrelationId = context
            .task
            .id
            .to_string()
            .parse()
            .expect("an id's text names an id of each type");
        let far = Timestamp::from_millis(4_000_000_000_000);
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
