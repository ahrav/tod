use std::sync::{Arc, Mutex};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, Record, RecordStore,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::records::{
    Alert, CompartmentId, ContentHash, DeliveryId, DeliveryKey, EffectKind, Event, EventId,
    EventKind, EventStatus, Key, Operation, OperationId, OperationState, Serves, SourceCursor,
    SourceId, Task, TaskId, TaskState,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, RESTART_BOUND};
use tod_kernel::{
    EndCause, KernelError, PassKind, RequestKind, RunLimits, StandingAlert, Turn, Worker,
};

mod support;

use support::*;

struct World {
    rig: Rig,
    store: Arc<Hooked>,
}

impl World {
    fn new() -> Self {
        let (rig, store) = Rig::over(Hooked::over);
        Self { rig, store }
    }

    fn task(&self, change: impl FnOnce(&mut Task)) -> TaskId {
        let (at, home) = (self.rig.at(), CompartmentId::of(self.rig.scope));
        let id = TaskId::mint(at, self.rig.draw()).unwrap();
        let mut task = Task::new(id, Serves::Goal, self.rig.scope, home, at);
        change(&mut task);
        self.rig.put(Record::Task(task));
        id
    }

    fn event(&self, source: &SourceId, task: Option<TaskId>) -> EventId {
        let (at, home) = (self.rig.at(), CompartmentId::of(self.rig.scope));
        let id = EventId::mint(at, self.rig.draw() << 64).unwrap();
        let key = DeliveryKey::new(&format!("{id:?}")).unwrap();
        let (delivery, kind) = (
            DeliveryId::new(source.clone(), key),
            EventKind::new("build").unwrap(),
        );
        let hash = ContentHash::of(b"an event");
        let mut event = Event::new(id, delivery, kind, hash, self.rig.scope, home, at);
        event.task = task;
        self.rig.put(Record::Event(event));
        id
    }

    fn operation(&self, task: TaskId, kind: &str, state: OperationState) -> Alert {
        let (at, home) = (self.rig.at(), CompartmentId::of(self.rig.scope));
        let kind = EffectKind::new(kind).unwrap();
        let id = OperationId::derive(home, task, Serves::Goal, &kind, &tracker());
        let hash = ContentHash::of(b"an absent payload");
        let mut operation = Operation::new(id, task, hash, tracker(), self.rig.scope, home, at);
        operation.state = state;
        self.rig.put(Record::Operation(operation));
        Alert::OperationUnheld {
            task,
            onset: at,
            operation: id,
        }
    }

    fn noted(&self, task: TaskId, kind: &str, state: OperationState) -> StandingAlert {
        let alert = self.operation(task, kind, state);
        let home = CompartmentId::of(self.rig.scope);
        let note = alert.note(self.rig.scope, home, self.rig.at()).unwrap();
        self.rig.put(Record::Note(note));
        StandingAlert::new(alert, true)
    }

    fn sources_read(&self) -> usize {
        let reads = self.store.page_reads().into_iter();
        reads
            .filter(|(entry, _)| *entry == IndexEntry::Source)
            .count()
    }
}

#[test]
fn the_read_lists_each_noted_operation_of_a_pending_task_that_no_outcome_settled() {
    use OperationState::{Confirmed, Dispatched, Failed, Intended, Unknown};
    let world = World::new();
    let source = world.rig.source.clone();
    let mut listed = Vec::new();
    for state in [Intended, Dispatched, Confirmed, Unknown, Failed] {
        let (bare, noted) = (world.task(|_| {}), world.task(|_| {}));
        world.operation(bare, "comment", state);
        let alert = world.noted(noted, "comment", state);
        world.event(&source, Some(bare));
        world.event(&source, Some(noted));
        listed.extend([Intended, Dispatched].contains(&state).then_some(alert));
    }
    let cancelled = world.task(|task| task.state = TaskState::Cancelled);
    world.noted(cancelled, "comment", Dispatched);
    world.event(&source, Some(cancelled));
    let absent = TaskId::mint(world.rig.at(), world.rig.draw()).unwrap();
    world.noted(absent, "comment", Dispatched);
    world.event(&source, Some(absent));
    let quiet = world.task(|_| {});
    world.noted(quiet, "comment", Dispatched);
    let twice = world.task(|_| {});
    let mut pair = ["comment", "label"].map(|kind| world.noted(twice, kind, Dispatched));
    pair.sort_by_key(|one| match one.alert {
        Alert::OperationUnheld { operation, .. } => Some(operation),
        _ => None,
    });
    world.event(&source, Some(twice));
    world.event(&source, Some(twice));
    listed.extend(pair);

    let bound = world.task(|task| task.grants_since_step = RESTART_BOUND);
    let commits = world.store.commit_attempts();
    let reads = world.sources_read();
    let mut alerts = world.rig.kernel.status().unwrap().alerts;
    assert!(
        matches!(alerts.remove(0).alert, Alert::RestartBound { task, .. } if task == bound),
        "the restart alerts stand ahead"
    );
    assert_eq!(alerts, listed);
    assert_eq!(world.sources_read(), reads + 1, "one read of the sources");
    assert_eq!(world.store.due_reads(DueIndex::ClaimableFrom), 0);
    assert_eq!(world.rig.kernel.unheld_alerts(), Ok(listed));
    assert_eq!(
        world.store.commit_attempts(),
        commits,
        "a read commits nothing"
    );

    let pending = IndexEntry::PendingSource(source);
    for failed in [
        |world: &World| world.rig.kernel.status().map(|_| ()),
        |world: &World| world.rig.kernel.unheld_alerts().map(|_| ()),
    ] {
        let (entry, kind) = (pending.clone(), PortErrorKind::Unavailable);
        world.store.fail_read_of(entry, kind);
        assert_eq!(failed(&world), Err(KernelError::Unavailable));
    }
}

#[test]
fn a_task_behind_64_pending_events_of_its_source_is_listed_once_the_page_holds_it() {
    let world = World::new();
    let (first, second) = (world.rig.source.clone(), SourceId::new("second").unwrap());
    let home = CompartmentId::of(world.rig.scope);
    let cursor = SourceCursor::new(second.clone(), 1, world.rig.scope, home, world.rig.at());
    world.rig.put(Record::SourceCursor(cursor));
    let ahead: Vec<_> = (0..64).map(|_| world.event(&first, None)).collect();
    let [behind, other] = [&first, &second].map(|source| {
        let task = world.task(|_| {});
        world.event(source, Some(task));
        world.noted(task, "comment", OperationState::Dispatched)
    });
    assert_eq!(world.rig.kernel.unheld_alerts(), Ok(vec![other.clone()]));
    let mut handled = world.rig.event(ahead[63]);
    handled.status = EventStatus::Handled;
    world.rig.put(Record::Event(handled));
    assert_eq!(world.rig.kernel.unheld_alerts(), Ok(vec![behind, other]));
}

#[derive(Clone, Default)]
struct Asking(Arc<Mutex<Vec<RunReply>>>);

impl ScriptedPeer for Asking {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            let kind = EffectKind::new("comment").unwrap();
            let effect = EffectRequest::new(kind, tracker(), b"an absent payload".to_vec());
            return PeerMove::Ask(RunRequest::RequestEffect(effect));
        };
        locked(&self.0).push(reply.clone());
        PeerMove::Exit
    }
}

#[test]
fn a_failed_commit_of_the_note_changes_no_answer_and_the_next_refusal_raises_it() {
    let world = World::new();
    let event = world.rig.take_in(arrival("goal"));
    let task = world.rig.kernel.bind(event).unwrap().expect("a new task");
    let alert = world.operation(task, "comment", OperationState::Dispatched);
    let note = Key::Note(alert.id().unwrap());
    let (runner, asking) = (InMemoryRunner::default(), Asking::default());
    let peer = asking.clone();
    runner.on_submit(Box::new(move |_| Box::new(peer.clone())));
    let mut ports = rig_ports(&world);
    let blobs = Counted::under(&mut ports);
    let limits = RunLimits::new(200, 600_000, PageLimit::MAX);
    let sources = vec![world.rig.source.clone()];
    let mut worker = Worker::new(ports, Arc::new(runner), sources, limits).unwrap();
    let refused = Turn {
        request: RequestKind::RequestEffect,
        refused: Some(KernelError::PayloadMissing),
        dispatched: true,
    };
    let mut run = |refuse: bool| {
        assert_eq!(worker.pass().did, PassKind::Claimed);
        assert_eq!(worker.pass().did, PassKind::Started);
        let (made, put) = (
            world.store.commit_attempts().len(),
            blobs.puts_since(0).len(),
        );
        if refuse {
            let lost = CommitError::Unavailable;
            world.store.refuse_attempt_after(made, lost);
        }
        assert_eq!(worker.pass().did, PassKind::Relayed(refused.clone()));
        let commits = world.store.commit_attempts().split_off(made);
        let puts = blobs.puts_since(put);
        assert_eq!(worker.pass().did, PassKind::Ended(EndCause::PeerGone));
        let replies = std::mem::take(&mut *locked(&asking.0));
        assert_eq!(replies, [RunReply::Refused(RunRefusal::Invalid)]);
        world.rig.observer().advance(LEASE_TERM_MS + 1);
        (commits, puts.len())
    };
    assert_eq!(run(true), (vec![Err(CommitError::Unavailable)], 1));
    let lost = world.store.take_refused_transaction().expect("the commit");
    let puts: Vec<_> = lost
        .puts()
        .iter()
        .map(|put| (put.key(), put.expect()))
        .collect();
    assert_eq!(puts, [(note.clone(), Expect::Absent)], "the note alone");
    assert!(lost.guards().is_empty(), "no fence and no check");
    assert_eq!(world.rig.observer().get(&note), Ok(None));
    assert_eq!(world.rig.kernel.unheld_alerts(), Ok(vec![]));
    assert_eq!(run(false), (vec![Ok(())], 1));
    let standing = Ok(vec![StandingAlert::new(alert, true)]);
    assert_eq!(world.rig.kernel.unheld_alerts(), standing);
    assert_eq!(run(false), (vec![], 0), "a standing note is written once");
    assert_eq!(world.rig.kernel.unheld_alerts(), standing);
}

fn rig_ports(world: &World) -> tod_core::ports::wiring::Ports {
    let mut ports = world.rig.ports.worker().ports();
    ports.record_store = world.store.clone();
    ports.destination = world.rig.destination.sharing("worker", vec![]);
    ports
}
