use std::io::ErrorKind;
use std::sync::Arc;

use tod_core::message::is_owner_bound;
use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Record, RecordStore, Versioned};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::records::{Authority, DestinationId, Key, TaskId};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd};

use super::setup::sink;
use crate::link::TurnEnd;
use crate::peer::{Course, Event, Move};
use crate::triage::course::Triage;
use crate::triage::inputs::{Snapshot, snapshot};
use crate::triage::judgment::Rule;
use crate::triage::session;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FixedPeer;

impl ScriptedPeer for FixedPeer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        match reply {
            None => PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) => {
                let handled = context.pending_events.clone();
                let step = Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            Some(_) => PeerMove::Exit,
        }
    }
}

#[must_use]
pub fn runner() -> InMemoryRunner {
    let runner = InMemoryRunner::dropping_ended_logs();
    runner.on_submit(Box::new(|_| Box::new(FixedPeer)));
    runner
}

pub type Tell = Arc<dyn Fn(String) + Send + Sync>;

const NEW: &[u8] = br#"{"act":"new"}"#;

/// `next` hands `course` the document `NEW` where it asks a session. A reply of `RunReply::Stepped` clears `line`, and the
/// drop of a `RulePeer` whose `line` still stands passes it to `tell`.
struct RulePeer {
    course: Option<Triage>,
    line: Option<String>,
    tell: Tell,
}

impl ScriptedPeer for RulePeer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(course) = &mut self.course else {
            return PeerMove::Exit;
        };
        let event = match reply {
            None => return PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) => Event::Context(context.clone()),
            Some(reply) => Event::Reply(reply.clone()),
        };
        if event == Event::Reply(RunReply::Stepped) {
            self.line = None;
        }
        let mut step = course.next(event);
        if step == Move::Session {
            step = course.next(Event::Ended(TurnEnd::EndTurn, NEW.to_vec()));
        }
        match step {
            Move::Ask(request) => PeerMove::Ask(request),
            Move::Session | Move::Exit => PeerMove::Exit,
        }
    }
}

impl Drop for RulePeer {
    fn drop(&mut self) {
        if let Some(line) = self.line.take() {
            (self.tell)(line);
        }
    }
}

/// The runner of `by_rule` reads the task's authority and its `Snapshot` inside `Runner::submit`. Where either read fails,
/// the peer exits at its first move, and `tell` receives the line that names the task.
#[must_use]
pub fn by_rule(
    (records, blobs): (Arc<dyn RecordStore>, Arc<dyn BlobStore>),
    rule: Rule,
    tell: Tell,
) -> InMemoryRunner {
    let read = move |task| -> Result<Snapshot, Unlaunched> {
        granted(&*records, task)?;
        let read = snapshot(&*records, &*blobs, task);
        read.map_err(|error| Unlaunched::Session(session::Unlaunched::Read(error)))
    };
    let runner = InMemoryRunner::dropping_ended_logs();
    runner.on_submit(Box::new(move |task| {
        let (course, line) = match read(task) {
            Ok(inputs) => (
                Some(Triage::by_rule(sink(), inputs, rule.clone())),
                format!("task {task} ended with no result: host"),
            ),
            Err(found) => (
                None,
                format!("task {task}: no session is launched: {found:?}"),
            ),
        };
        Box::new(RulePeer {
            course,
            line: Some(line),
            tell: Arc::clone(&tell),
        })
    }));
    runner
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unlaunched {
    Read(PortError),
    Publish,
    ReadGrant,
    Session(session::Unlaunched),
    Files(ErrorKind),
}

pub(super) fn granted(records: &dyn RecordStore, task: TaskId) -> Result<(), Unlaunched> {
    let row = |key| records.get(&key).map_err(Unlaunched::Read);
    let task = row(Key::Task(task))?.map(Versioned::into_record);
    let Some(Record::Task(task)) = task else {
        return Err(Unlaunched::Publish);
    };
    let scope = row(Key::Scope(task.scope))?.map(Versioned::into_record);
    let Some(Record::Scope(scope)) = scope else {
        return Err(Unlaunched::Publish);
    };
    if !publishes_alone(&scope.authority, &sink()) {
        return Err(Unlaunched::Publish);
    }
    let own = Authority::empty().with_read(task.compartment);
    if scope.authority != own.with_publish(sink()) {
        return Err(Unlaunched::ReadGrant);
    }
    Ok(())
}

fn publishes_alone(authority: &Authority, to: &DestinationId) -> bool {
    authority.publish_set().eq([to]) && !is_owner_bound(to)
}

#[cfg(test)]
mod tests {
    use tod_core::message::OWNER;
    use tod_core::records::{Authority, DestinationId};

    use super::publishes_alone;
    use crate::serve::setup::sink;

    #[test]
    fn a_scope_that_publishes_to_the_owner_alone_is_refused_against_the_owner() {
        let owner = DestinationId::new(OWNER).expect("a destination");
        let alone = |to: &DestinationId| Authority::empty().with_publish(to.clone());
        assert!(!publishes_alone(&alone(&owner), &owner));
        assert!(publishes_alone(&alone(&sink()), &sink()));
    }
}
