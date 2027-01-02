use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, Expect, IndexEntry, PageLimit, Record, RecordStore, Versioned,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::records::{
    Alert, CompartmentId, ContentHash, DeliveryId, DeliveryKey, EffectKind, Event, EventId,
    EventKind, EventStatus, Key, Operation, OperationId, OperationState, ScopeId, Serves,
    SourceCursor, SourceId, Task, TaskId, TaskState, Timestamp,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, RESTART_BOUND};
use tod_kernel::{
    DenialKind, EndCause, KernelError, PassKind, RequestKind, RunLimits, StandingAlert, Turn,
    Worker,
};

#[path = "support/p5_model.rs"]
#[allow(
    dead_code,
    reason = "the model path's support serves its own cases too"
)]
mod p5_model;
mod support;

use p5_model::Blobs;
use support::*;

const NO_ID_AT: Timestamp = Timestamp::from_millis(1 << 48);

struct World {
    rig: Rig,
    store: Arc<Hooked>,
    home: CompartmentId,
}

impl World {
    fn new() -> Self {
        let (rig, store) = Rig::over(Hooked::over);
        let apart = ScopeId::mint(rig.at(), rig.draw()).unwrap();
        let scope = rig.scope_record(rig.scope, None, &[rig.scope, apart]);
        rig.put(Record::Scope(scope));
        let home = CompartmentId::of(apart);
        let payload = rig.ports.ports().blob_store.put(home, b"an event");
        payload.expect("the payload of each event");
        Self { rig, store, home }
    }

    fn task(&self, change: impl FnOnce(&mut Task)) -> TaskId {
        let at = self.rig.at();
        let id = TaskId::mint(at, self.rig.draw()).unwrap();
        let mut task = Task::new(id, Serves::Goal, self.rig.scope, self.home, at);
        change(&mut task);
        self.rig.put(Record::Task(task));
        id
    }

    fn event(&self, source: &SourceId, task: Option<TaskId>) -> EventId {
        let (at, home) = (self.rig.at(), self.home);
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
        let (at, home) = (self.rig.at(), self.home);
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
        let note = alert.note(self.rig.scope, self.home, self.rig.at());
        self.rig.put(Record::Note(note.unwrap()));
        StandingAlert::new(alert, true)
    }

    fn row(&self, key: &Key) -> Versioned {
        self.rig.observer().get(key).unwrap().expect("a stored row")
    }

    fn operation_row(&self, alert: &Alert) -> Versioned {
        let Alert::OperationUnheld { operation, .. } = alert else {
            panic!("{alert:?}");
        };
        self.row(&Key::Operation(*operation))
    }

    fn date(&self, alert: &Alert, at: Timestamp) {
        let Record::Operation(mut operation) = self.operation_row(alert).into_record() else {
            panic!("an operation under its key");
        };
        operation.created_at = at;
        self.rig.put(Record::Operation(operation));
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
        let bare = world.task(|_| {});
        let noted = world.task(|task| task.state = TaskState::Done);
        world.operation(bare, "comment", state);
        let alert = world.noted(noted, "comment", state);
        world.event(&source, Some(bare));
        world.event(&source, Some(noted));
        listed.extend([Intended, Dispatched].contains(&state).then_some(alert));
    }
    let absent = TaskId::mint(world.rig.at(), world.rig.draw()).unwrap();
    world.noted(absent, "comment", Dispatched);
    world.event(&source, Some(absent));
    let quiet = world.task(|_| {});
    world.noted(quiet, "comment", Dispatched);
    let twice = world.task(|task| task.state = TaskState::Waiting);
    let mut pair = ["comment", "label"].map(|kind| world.noted(twice, kind, Dispatched));
    pair.sort_by_key(|one| match one.alert {
        Alert::OperationUnheld { operation, .. } => Some(operation),
        _ => None,
    });
    world.event(&source, Some(twice));
    world.event(&source, Some(twice));
    listed.extend(pair);
    let late = world.task(|_| {});
    world.date(&world.operation(late, "comment", Dispatched), NO_ID_AT);
    world.event(&source, Some(late));

    let bound = world.task(|task| task.grants_since_step = RESTART_BOUND);
    let reads = world.sources_read();
    let mut alerts = world.rig.kernel.status().unwrap().alerts;
    assert!(
        matches!(alerts.remove(0).alert, Alert::RestartBound { task, .. } if task == bound),
        "the restart alerts stand ahead"
    );
    assert_eq!(alerts, listed);
    assert_eq!(world.sources_read(), reads + 1, "one read of the sources");
    assert_eq!(world.rig.kernel.unheld_alerts(), Ok(listed));
    let kind = PortErrorKind::Unavailable;
    for entry in [
        IndexEntry::PendingSource(source),
        IndexEntry::OperationTask(twice),
    ] {
        world.store.fail_read_of(entry.clone(), kind);
        let failed = world.rig.kernel.status();
        assert_eq!(failed, Err(KernelError::Unavailable), "{entry:?}");
    }
    world.store.fail_get_of(Key::Task(twice), kind);
    let failed = world.rig.kernel.status();
    assert_eq!(failed, Err(KernelError::Unavailable), "the task's read");
}

#[test]
fn a_page_outside_the_port_s_contract_ends_both_reads() {
    let world = World::new();
    let source = world.rig.source.clone();
    let [task, other] = [(); 2].map(|()| world.task(|_| {}));
    let [listed, strange] =
        [task, other].map(|task| world.noted(task, "comment", OperationState::Dispatched));
    let bound = [Some(task)].into_iter().chain([None; 64]);
    let rows: Vec<_> = bound
        .map(|task| world.row(&Key::Event(world.event(&source, task))))
        .collect();
    let (first, second) = (rows[0].clone(), rows[1].clone());
    let pending = IndexEntry::PendingSource(source);
    let pages = [
        (pending.clone(), rows),
        (pending.clone(), vec![second, first.clone()]),
        (pending, vec![first.clone(), first]),
        (
            IndexEntry::OperationTask(task),
            vec![world.operation_row(&strange.alert)],
        ),
    ];
    for (entry, page) in pages {
        let told = format!("{} rows of {entry:?}", page.len());
        world.store.answer_read_of(entry.clone(), page.clone());
        let read = world.rig.kernel.unheld_alerts();
        assert_eq!(read, Err(KernelError::Unavailable), "{told}");
        world.store.answer_read_of(entry, page);
        let read = world.rig.kernel.status();
        assert_eq!(read, Err(KernelError::Unavailable), "{told}");
    }
    let full = world.rig.kernel.unheld_alerts();
    assert_eq!(full, Ok(vec![listed]), "a page of 64 rows");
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
    let Alert::OperationUnheld { task, .. } = behind.alert else {
        panic!("{behind:?}");
    };
    world.event(&second, Some(task));
    let once = Ok(vec![behind, other]);
    assert_eq!(
        world.rig.kernel.unheld_alerts(),
        once,
        "a task of two sources"
    );
}

struct Once(RunRequest);

impl ScriptedPeer for Once {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        match reply {
            None => PeerMove::Ask(self.0.clone()),
            Some(_) => PeerMove::Exit,
        }
    }
}

fn started(world: &World, ports: tod_core::ports::wiring::Ports, asked: RunRequest) -> Worker {
    let runner = InMemoryRunner::default();
    runner.on_submit(Box::new(move |_| Box::new(Once(asked.clone()))));
    let limits = RunLimits::new(200, 600_000, PageLimit::MAX);
    let sources = vec![world.rig.source.clone()];
    let mut worker = Worker::new(ports, Arc::new(runner), sources, limits).unwrap();
    assert_eq!(worker.pass().did, PassKind::Claimed);
    assert_eq!(worker.pass().did, PassKind::Started);
    worker
}

fn effect() -> RunRequest {
    let kind = EffectKind::new("comment").unwrap();
    let effect = EffectRequest::new(kind, tracker(), b"an absent payload".to_vec());
    RunRequest::RequestEffect(effect)
}

fn relayed(request: RequestKind, refused: Option<KernelError>) -> PassKind {
    PassKind::Relayed(Turn {
        dispatched: request == RequestKind::RequestEffect,
        request,
        refused,
    })
}

#[test]
fn a_dispatch_refused_for_any_other_cause_raises_no_note() {
    use KernelError::{
        Contended, LeaseLost, OutOfRange, OutcomeUnknown, TaskCancelled, Unavailable,
    };
    let causes = [
        Contended,
        LeaseLost,
        OutOfRange,
        OutcomeUnknown,
        TaskCancelled,
        Unavailable,
    ];
    for cause in causes {
        let world = World::new();
        let (rig, store, task) = (&world.rig, &world.store, world.task(|_| {}));
        let alert = world.operation(task, "comment", OperationState::Dispatched);
        let Alert::OperationUnheld { operation, .. } = alert else {
            panic!("{alert:?}");
        };
        let (own, mut row) = (Key::Operation(operation), rig.operation(operation));
        let (mut ports, _) = rig.worker_ports();
        ports.record_store = store.clone();
        if cause == OutOfRange {
            for _ in 0..18 {
                rig.put(Record::Operation(row.clone()));
            }
            ports.record_store = NoScan::capped(rig.worker_store(), 20);
        }
        let held = ports.blob_store.put(row.compartment, b"an absent payload");
        held.expect("the payload is held");
        let blobs = Counted::under(&mut ports);
        let mut worker = started(&world, ports, effect());
        let (other, clock) = (rig.other_worker(), rig.worker_store());
        store.after_get(own.clone(), || {});
        let mut did = relayed(RequestKind::RequestEffect, Some(cause.clone()));
        match cause {
            Contended => {
                let made = store.commit_attempts().len();
                store.refuse_attempt_after(made, CommitError::Conflict(own));
            }
            LeaseLost => {
                store.after_get(own, move || {
                    clock.advance(LEASE_TERM_MS + 1);
                    other.claim(task).unwrap();
                });
                did = PassKind::Ended(EndCause::LeaseLost);
            }
            OutcomeUnknown => {
                row.state = OperationState::Unknown;
                store.after_get(own, peer_put(rig, Record::Operation(row)));
                did = relayed(RequestKind::RequestEffect, None);
            }
            TaskCancelled => {
                store.after_get(own, move || other.cancel_task(task).unwrap());
                did = PassKind::Ended(EndCause::Cancelled);
            }
            Unavailable => locked(&blobs.faults).push(PortErrorKind::Unavailable),
            _ => {}
        }
        assert_eq!(worker.pass().did, did);
        let note = Key::Note(alert.id().unwrap());
        assert_eq!(rig.observer().get(&note), Ok(None), "{did:?}");
    }
}

#[test]
fn a_cancelled_task_is_off_both_reads_while_its_event_pends() {
    let world = World::new();
    let source = world.rig.source.clone();
    let task = world.task(|task| task.state = TaskState::Cancelled);
    world.noted(task, "comment", OperationState::Dispatched);
    let event = world.event(&source, Some(task));
    assert_eq!(world.rig.kernel.unheld_alerts(), Ok(vec![]), "the loop's");
    let status = world.rig.kernel.status().unwrap();
    assert_eq!(status.alerts, [], "the status's");
    assert_eq!(world.rig.event_status(event), EventStatus::Pending);
}

#[test]
fn a_step_or_a_wait_refused_for_an_event_s_payload_raises_no_note() {
    use tod_core::verbs::{Step, StepEnd};
    for request in [RequestKind::CommitStep, RequestKind::RegisterWait] {
        let world = World::new();
        let (rig, task) = (&world.rig, world.task(|_| {}));
        let alert = world.operation(task, "comment", OperationState::Dispatched);
        let event = world.event(&rig.source, Some(task));
        let asked = if request == RequestKind::CommitStep {
            let step = Step::new(vec![event], vec![], vec![], StepEnd::Continue);
            RunRequest::CommitStep(step)
        } else {
            let (mut row, job) = (rig.event(event), rig.correlation());
            row.correlation_id = Some(job);
            rig.put(Record::Event(row));
            RunRequest::RegisterWait(wait_on(job, u64::MAX))
        };
        let (mut ports, _) = rig.worker_ports();
        let blobs = Blobs::over(ports.blob_store.clone());
        ports.blob_store = blobs.clone();
        let mut worker = started(&world, ports, asked);
        blobs.lose_next_get();
        let missing = relayed(request, Some(KernelError::PayloadMissing));
        assert_eq!(worker.pass().did, missing);
        let note = Key::Note(alert.id().unwrap());
        assert_eq!(rig.observer().get(&note), Ok(None), "{missing:?}");
        let onset = rig.event(event).created_at;
        let back = Alert::EventUnheld { task, onset, event };
        let note = Key::Note(back.id().unwrap());
        assert_eq!(rig.observer().get(&note), Ok(None), "its bytes are back");
    }
}

#[test]
fn a_step_refused_for_an_event_s_payload_notes_the_event_and_a_refused_wait_notes_none() {
    use tod_core::verbs::{Step, StepEnd};
    for request in [RequestKind::CommitStep, RequestKind::RegisterWait] {
        let world = World::new();
        let (rig, task) = (&world.rig, world.task(|_| {}));
        let alert = world.operation(task, "comment", OperationState::Dispatched);
        let event = world.event(&rig.source, Some(task));
        let mut row = rig.event(event);
        let asked = if request == RequestKind::CommitStep {
            let step = Step::new(vec![event], vec![], vec![], StepEnd::Continue);
            RunRequest::CommitStep(step)
        } else {
            let job = rig.correlation();
            row.correlation_id = Some(job);
            rig.put(Record::Event(row.clone()));
            RunRequest::RegisterWait(wait_on(job, u64::MAX))
        };
        let mut worker = started(&world, rig.worker_ports().0, asked);
        let onset = row.created_at;
        let lost = Alert::EventUnheld { task, onset, event };
        // The blob store has no bytes of this hash, so each later read finds the payload gone.
        row.payload_hash = ContentHash::of(b"gone");
        rig.put(Record::Event(row));
        let missing = relayed(request, Some(KernelError::PayloadMissing));
        assert_eq!(worker.pass().did, missing);
        let noted = [alert, lost].map(|alert| {
            let note = Key::Note(alert.id().unwrap());
            rig.observer().get(&note).unwrap().is_some()
        });
        let of_step = request == RequestKind::CommitStep;
        assert_eq!(noted, [false, of_step], "{missing:?}");
    }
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
    let task = world.task(|_| {});
    world.event(&world.rig.source, Some(task));
    let alert = world.operation(task, "comment", OperationState::Dispatched);
    let note = Key::Note(alert.id().unwrap());
    let (runner, asking) = (InMemoryRunner::default(), Asking::default());
    let peer = asking.clone();
    runner.on_submit(Box::new(move |_| Box::new(peer.clone())));
    let (mut ports, _) = world.rig.worker_ports();
    ports.record_store = world.store.clone();
    let faults = Blobs::over(ports.blob_store.clone());
    ports.blob_store = faults.clone();
    let blobs = Counted::under(&mut ports);
    let limits = RunLimits::new(200, 600_000, PageLimit::MAX);
    let sources = vec![world.rig.source.clone()];
    let mut worker = Worker::new(ports, Arc::new(runner), sources, limits).unwrap();
    let missing = (KernelError::PayloadMissing, RunRefusal::Invalid);
    let mut run = |(error, told), arm: &dyn Fn(usize)| {
        assert_eq!(worker.pass().did, PassKind::Claimed);
        assert_eq!(worker.pass().did, PassKind::Started);
        let (made, put) = (
            world.store.commit_attempts().len(),
            blobs.puts_since(0).len(),
        );
        let refused = Turn {
            request: RequestKind::RequestEffect,
            refused: Some(error),
            dispatched: true,
        };
        arm(made);
        assert_eq!(worker.pass().did, PassKind::Relayed(refused));
        let commits = world.store.commit_attempts().split_off(made);
        let puts = blobs.puts_since(put);
        assert_eq!(worker.pass().did, PassKind::Ended(EndCause::PeerGone));
        let replies = std::mem::take(&mut *locked(&asking.0));
        assert_eq!(replies, [RunReply::Refused(told)]);
        world.rig.resume();
        world.rig.observer().advance(LEASE_TERM_MS + 1);
        (commits, puts)
    };
    let (kind, home) = (PortErrorKind::Unavailable, world.home);
    let paused = (KernelError::Denied(DenialKind::Publish), RunRefusal::Denied);
    let denied = run(paused, &|_| world.rig.pause());
    assert_eq!(denied, (vec![], vec![]), "a denied send");
    world.date(&alert, NO_ID_AT);
    let no_id = run(missing.clone(), &|_| {});
    assert_eq!(no_id, (vec![], vec![]), "an alert with no id");
    world.date(&alert, world.rig.at());
    let unread = run(missing.clone(), &|_| {
        world.store.fail_get_of(note.clone(), kind);
    });
    assert_eq!(unread, (vec![], vec![]), "a failed look for the note");
    let undated = run(missing.clone(), &|_| {
        let store = world.store.clone();
        let fail = move || store.fail_next_clock(kind);
        world.store.after_get(note.clone(), fail);
    });
    assert_eq!(undated, (vec![], vec![]), "a failed read of the clock");
    let text = alert.text().as_bytes();
    let unput = run(missing.clone(), &|_| {
        faults.fail_put_of(text, PortError::new(kind, "a refused put"));
    });
    assert_eq!(unput, (vec![], vec![home]), "a refused put of the text");
    assert_eq!(faults.refused(), [ContentHash::of(text)]);
    assert_eq!(world.rig.observer().get(&note), Ok(None));
    assert_eq!(world.rig.kernel.unheld_alerts(), Ok(vec![]));
    let lost = CommitError::Unavailable;
    let uncommitted = run(missing.clone(), &|made| {
        world.store.refuse_attempt_after(made, lost.clone());
    });
    assert_eq!(uncommitted, (vec![Err(lost.clone())], vec![home]));
    let lost = world.store.take_refused_transaction().expect("the commit");
    let puts: Vec<_> = lost
        .puts()
        .iter()
        .map(|put| (put.key(), put.expect()))
        .collect();
    assert_eq!(puts, [(note.clone(), Expect::Absent)], "the note alone");
    let Record::Note(put) = lost.puts()[0].record() else {
        panic!("a note under its key");
    };
    assert_eq!((put.scope, put.compartment), (world.rig.scope, home));
    assert!(lost.guards().is_empty(), "no fence and no check");
    assert_eq!(world.rig.observer().get(&note), Ok(None));
    assert_eq!(world.rig.kernel.unheld_alerts(), Ok(vec![]));
    let raised = run(missing.clone(), &|_| {});
    assert_eq!(raised, (vec![Ok(())], vec![home]));
    let standing = Ok(vec![StandingAlert::new(alert, true)]);
    assert_eq!(world.rig.kernel.unheld_alerts(), standing);
    let again = run(missing, &|_| {});
    assert_eq!(again, (vec![], vec![]), "a standing note is written once");
    assert_eq!(world.rig.kernel.unheld_alerts(), standing);
}
