#![allow(
    dead_code,
    reason = "each test binary takes the part of the fixture it needs"
)]

use std::sync::Arc;

use tod::serve::setup::Opened;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction, Versioned};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::records::{
    Alert, Authority, Budget, CompartmentId, ContentHash, Cost, DeliveryId, DeliveryKey,
    DestinationId, EffectKind, Event, EventId, EventKind, Key, Note, Operation, OperationId,
    OperationState, Scope, ScopeId, Serves, Task, TaskId, Timestamp,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::EffectRequest;

use super::support::{START, source};

pub const EVENT_AT: u64 = START - 60_001;
pub const OPERATION_AT: u64 = START - 50_000;
const PAYLOAD: &[u8] = b"the payload that the compartment's file lacks";

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn effect() -> EffectRequest {
    let kind = EffectKind::new("comment").expect("an effect kind");
    let destination = DestinationId::new("private").expect("a destination");
    EffectRequest::new(kind, destination, PAYLOAD.to_vec())
}

pub struct Made {
    pub task: TaskId,
    pub operation: Operation,
}

impl Made {
    pub fn alert(&self) -> Alert {
        Alert::OperationUnheld {
            task: self.task,
            onset: at(OPERATION_AT),
            operation: self.operation.id,
        }
    }

    pub fn line(&self) -> String {
        format!(
            "alert kind=unheld subject={} onset_ms={OPERATION_AT} recorded=yes \
             reason=operations_unheld \
             cancel=tod_cancel_through_the_front_or_with_service_stopped",
            self.task
        )
    }

    pub fn note(&self, records: &dyn RecordStore) -> Option<Note> {
        let id = self.alert().id().expect("a note id");
        let row = records.get(&Key::Note(id)).expect("a read")?;
        let Record::Note(note) = row.into_record() else {
            panic!("a note under its key");
        };
        Some(note)
    }

    pub fn row(&self, records: &dyn RecordStore) -> Versioned {
        let row = records.get(&Key::Operation(self.operation.id));
        row.expect("a read").expect("the stored operation")
    }
}

pub fn plant(opened: &Opened) -> Made {
    let id = ScopeId::mint(at(EVENT_AT), 0x5c0).expect("a scope id");
    let home = CompartmentId::of(id);
    let effect = effect();
    let authority = Authority::empty()
        .with_read(home)
        .with_publish(effect.destination.clone());
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let scope = Scope::new(id, authority, budget, home, at(EVENT_AT));

    let task = TaskId::mint(at(EVENT_AT), 0x7a5).expect("a task id");
    let held = Task::new(task, Serves::Goal, id, home, at(EVENT_AT));

    let body = b"the event's payload";
    let stored = opened.blobs.put(home, body).expect("the event's payload");
    let event = EventId::mint(at(EVENT_AT), 0xe7e).expect("an event id");
    let key = DeliveryKey::new("unheld").expect("a delivery key");
    let delivery = DeliveryId::new(source(), key);
    let kind = EventKind::new("feed.mail").expect("an event kind");
    let mut pending = Event::new(event, delivery, kind, stored, id, home, at(EVENT_AT));
    pending.task = Some(task);

    let to = effect.destination;
    let operation = OperationId::derive(home, task, Serves::Goal, &effect.kind, &to);
    let lacks = ContentHash::of(PAYLOAD);
    let mut operation = Operation::new(operation, task, lacks, to, id, home, at(OPERATION_AT));
    operation.state = OperationState::Dispatched;
    let held_bytes = opened.blobs.get(home, &lacks).expect("a read");
    assert_eq!(held_bytes, None, "the compartment lacks the payload");

    let rows = [
        Record::Scope(scope),
        Record::Task(held),
        Record::Event(pending),
        Record::Operation(operation.clone()),
    ];
    let planted = rows.into_iter().fold(Transaction::new(), |planted, row| {
        planted.put(row, Expect::Absent)
    });
    opened.records.commit(planted).expect("the made root");
    Made { task, operation }
}

struct Asking;

impl ScriptedPeer for Asking {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        match reply {
            None => PeerMove::Ask(RunRequest::RequestEffect(effect())),
            Some(_) => PeerMove::Exit,
        }
    }
}

pub fn runner() -> Arc<InMemoryRunner> {
    let runner = InMemoryRunner::default();
    runner.on_submit(Box::new(|_| Box::new(Asking)));
    Arc::new(runner)
}
