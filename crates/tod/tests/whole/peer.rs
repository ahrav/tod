//! The run's peer: a child of the host that reads its wake context and derives its next request from the stored
//! operation.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

use tod_core::records::OperationState;
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd};
use tod_runner_child::wire;

use crate::{PEER_LOG, effect};

fn note(root: &Path, line: &str) {
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(PEER_LOG));
    if let Ok(mut log) = log {
        let _ = writeln!(log, "{} {line}", std::process::id());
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

/// Without a stored operation, the peer commits a continuing step that marks the pending events handled and
/// stores the effect's intent. The peer commits the finishing step only after the wake context or an effect
/// reply reports `Confirmed`.
pub fn play(root: &Path) -> ! {
    note(root, "start");
    let context = match ask(root, &RunRequest::WakeContext) {
        RunReply::WakeContext(context) => context,
        other => refused(root, "wake", &other),
    };
    let stored = context.operations.first().map(|operation| operation.state);
    note(
        root,
        &format!(
            "wake operation={stored:?} pending={}",
            context.pending_events.len()
        ),
    );
    let mut pending = context.pending_events;
    if stored.is_none() {
        let handled = std::mem::take(&mut pending);
        let step = Step::new(handled, vec![], vec![effect()], StepEnd::Continue);
        match ask(root, &RunRequest::CommitStep(step)) {
            RunReply::Stepped => note(root, "stepped continue"),
            other => refused(root, "continue", &other),
        }
    }
    if stored != Some(OperationState::Confirmed) {
        match ask(root, &RunRequest::RequestEffect(effect())) {
            RunReply::Effect(_, OperationState::Confirmed) => note(root, "effect confirmed"),
            other => refused(root, "effect", &other),
        }
    }
    let step = Step::new(pending, vec![], vec![], StepEnd::Finish);
    match ask(root, &RunRequest::CommitStep(step)) {
        RunReply::Stepped => note(root, "end finished"),
        other => refused(root, "finish", &other),
    }
    std::process::exit(0);
}
