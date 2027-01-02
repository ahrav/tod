//! The base fixture: one scope that reads its own compartment and publishes to `tracker`, one registered
//! source, a kernel over the store a case passes in, and an observer handle that no case kills.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tod_core::ports::destination::Destination;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, InMemoryRecordStore, Put, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Authority, Budget, CancelRule, Cause, CompartmentId, Connection, ConnectionId, ConnectionState,
    ConnectorName, ConnectorVersion, ContentHash, CorrelationId, Cost, DeliveryKey, DestinationId,
    Event, EventId, EventKind, EventStatus, Key, Note, NoteId, Operation, OperationId,
    OperationState, Outcome, Scope, ScopeId, Serves, SourceCursor, SourceId, Task, TaskId,
    Timestamp, TraceEntry, Trigger, Wait, WorkerId,
};
use tod_core::verbs::{Lease, WaitRequest};
use tod_kernel::Kernel;

use super::blobs::BlobLog;
use super::destination::Scripted;
use super::store::{APPLIED, Applied, Hooked, NoScan};

pub const START: u64 = 1_000_000;
pub const STALE_AFTER_MS: u64 = 10_000;

/// A step that runs inside another port call, so a test places a peer's write between a verb's reads and its
/// commit or its destination call.
pub type Hook = Box<dyn FnOnce() + Send>;

pub fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The rig's kernel runs over the first worker's ports with the case's store and the rig's scripted
/// destination, labelled `rig`. `ports.record_store()` is the observer handle: the rig's own puts and reads
/// go through it, and the kernel's store wraps a further handle.
pub struct Rig {
    pub ports: InMemoryPorts,
    pub kernel: Kernel,
    pub destination: Arc<Scripted>,
    pub blobs: Arc<BlobLog>,
    pub scope: ScopeId,
    pub source: SourceId,
    draws: Cell<u128>,
    opened: RefCell<BTreeMap<TaskId, EventId>>,
    /// What the `Hooked` and `NoScan` stores over this rig's handles applied, in order.
    pub applied: Applied,
}

pub fn arrival(key: &str) -> Arrival {
    let kind = EventKind::new("build").unwrap();
    Arrival::new(DeliveryKey::new(key).unwrap(), kind, vec![], key.into())
}

pub fn wait_on(correlation: CorrelationId, deadline: u64) -> WaitRequest {
    let deadline = Timestamp::from_millis(deadline);
    WaitRequest::new(
        correlation,
        Trigger::CompletionEvent,
        deadline,
        CancelRule::WithTask,
    )
}

pub fn tracker() -> DestinationId {
    DestinationId::new("tracker").unwrap()
}

impl Rig {
    /// The rig with its kernel over the wrapper whose `scan` panics, so each case fails a verb that scans.
    pub fn new() -> Self {
        Self::over(NoScan::over).0
    }

    /// The rig with its kernel over the store `store` builds from a fresh handle of the rig's records, and that
    /// store, so the case arms its hooks and reads its handle.
    pub fn over<S: RecordStore + 'static>(
        store: impl FnOnce(InMemoryRecordStore) -> Arc<S>,
    ) -> (Self, Arc<S>) {
        let ports = InMemoryPorts::new(7);
        let at = Timestamp::from_millis(START);
        ports.record_store().set(at);
        ports.clock().set(at);
        let scope = ScopeId::mint(at, 1).unwrap();
        let applied = Applied::default();
        APPLIED.set(applied.clone());
        let store = store(ports.record_store().worker());
        let mut wired: Ports = ports.ports();
        let destination = Scripted::named("rig", wired.destination.clone(), vec![]);
        let blobs = BlobLog::wrapping(wired.blob_store.clone());
        wired.record_store = store.clone();
        wired.destination = destination.clone();
        wired.blob_store = blobs.clone();
        let kernel = Kernel::new(wired, WorkerId::mint(at, 2).unwrap());
        let source = SourceId::new("ci").unwrap();
        let rig = Self {
            ports,
            kernel,
            destination,
            blobs,
            scope,
            source,
            draws: Cell::new(3),
            opened: RefCell::default(),
            applied,
        };
        rig.put(Record::Scope(rig.scope_record(scope, None, &[scope])));
        let compartment = CompartmentId::of(scope);
        let cursor = SourceCursor::new(rig.source.clone(), STALE_AFTER_MS, scope, compartment, at);
        rig.put(Record::SourceCursor(cursor));
        (rig, store)
    }

    /// The handle the rig reads and writes through. No kernel runs over it, so no case kills it.
    pub fn observer(&self) -> &InMemoryRecordStore {
        self.ports.record_store()
    }

    /// A further handle over the rig's records, with its own commit count and kill.
    pub fn worker_store(&self) -> InMemoryRecordStore {
        APPLIED.set(self.applied.clone());
        self.ports.record_store().worker()
    }

    pub fn at(&self) -> Timestamp {
        Timestamp::from_millis(START)
    }

    pub fn draw(&self) -> u128 {
        let n = self.draws.get();
        self.draws.set(n + 1);
        n
    }

    pub fn scope_record(&self, id: ScopeId, parent: Option<ScopeId>, reads: &[ScopeId]) -> Scope {
        let authority = reads.iter().fold(Authority::empty(), |authority, &scope| {
            authority.with_read(CompartmentId::of(scope))
        });
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let authority = authority.with_publish(tracker());
        let mut scope = Scope::new(id, authority, budget, CompartmentId::of(id), self.at());
        scope.parent = parent;
        scope
    }

    /// Commits `record` under its next version through the observer handle.
    pub fn put(&self, record: Record) {
        let store = self.observer();
        let expect = match store.get(&record.key()).unwrap() {
            Some(row) => Expect::Version(row.version()),
            None => Expect::Absent,
        };
        assert_eq!(store.commit(Transaction::new().put(record, expect)), Ok(()));
    }

    pub fn store_scope(&self, paused_at: Option<Timestamp>) -> Record {
        let mut store = Scope::store(self.at());
        store.paused_at = paused_at;
        Record::Scope(store)
    }

    pub fn bent_store_scope(&self, paused_at: Option<Timestamp>) -> Record {
        let mut store = Scope::store(self.at());
        store.authority = store.authority.with_publish(tracker());
        store.paused_at = paused_at;
        Record::Scope(store)
    }

    pub fn pause(&self) {
        self.put(self.store_scope(Some(self.at())));
    }

    pub fn resume(&self) {
        self.put(self.store_scope(None));
    }

    pub fn pause_hook(&self) -> impl FnOnce() + Send + 'static {
        peer_put(self, self.store_scope(Some(self.at())))
    }

    pub fn row(&self, key: &Key) -> Versioned {
        self.observer().get(key).unwrap().expect("a stored record")
    }

    pub fn take_in(&self, arrival: Arrival) -> EventId {
        self.ports.intake().push(&self.source, arrival);
        let outcome = self.kernel.intake(&self.source, 8).unwrap();
        let [event] = outcome.stored[..] else {
            panic!("intake stored {:?} for one arrival", outcome.stored);
        };
        event
    }

    /// A task that `bind` makes for a new goal event, leased by the rig's kernel.
    pub fn leased_task(&self, key: &str) -> Lease {
        self.kernel.claim(self.new_task(key)).unwrap()
    }

    pub fn new_task(&self, key: &str) -> TaskId {
        let event = self.take_in(arrival(key));
        let task = self.kernel.bind(event).unwrap().expect("a new task");
        self.opened.borrow_mut().insert(task, event);
        task
    }

    /// `leased_apart` stores a task in the rig's home compartment under a new child scope, so the task's
    /// compartment differs from `CompartmentId::of` of its scope, and returns its lease with that scope.
    pub fn leased_apart(&self) -> (Lease, ScopeId) {
        let child = ScopeId::mint(self.at(), self.draw()).unwrap();
        let delegated = self.scope_record(child, Some(self.scope), &[self.scope]);
        self.put(Record::Scope(delegated));
        let id = TaskId::mint(self.at(), self.draw()).unwrap();
        let home = CompartmentId::of(self.scope);
        let task = Task::new(id, Serves::Goal, child, home, self.at());
        self.put(Record::Task(task));
        (self.kernel.claim(id).unwrap(), child)
    }

    pub fn correlation(&self) -> CorrelationId {
        CorrelationId::mint(self.at(), self.draw()).unwrap()
    }

    pub fn task(&self, id: TaskId) -> (Task, u64) {
        let row = self.row(&Key::Task(id));
        let version = row.version();
        match row.into_record() {
            Record::Task(task) => (task, version),
            other => panic!("{other:?} under a task key"),
        }
    }

    pub fn operation(&self, id: OperationId) -> Operation {
        match self.row(&Key::Operation(id)).into_record() {
            Record::Operation(operation) => operation,
            other => panic!("{other:?} under an operation key"),
        }
    }

    pub fn event(&self, id: EventId) -> Event {
        match self.row(&Key::Event(id)).into_record() {
            Record::Event(event) => event,
            other => panic!("{other:?} under an event key"),
        }
    }

    pub fn event_status(&self, id: EventId) -> EventStatus {
        self.event(id).status
    }

    pub fn wait(&self, id: CorrelationId) -> Wait {
        match self.row(&Key::Wait(id)).into_record() {
            Record::Wait(wait) => wait,
            other => panic!("{other:?} under a wait key"),
        }
    }

    /// A further worker's ports over the rig's records, with its record store behind `NoScan`, and that store,
    /// so a case kills its handle through `NoScan::records`. A kernel a case builds over a worker's own store
    /// takes its ports here, so a verb that scans fails on every worker.
    pub fn worker_ports(&self) -> (Ports, Arc<NoScan>) {
        let store = NoScan::over(self.worker_store());
        let mut ports: Ports = self.ports.worker().ports();
        ports.record_store = store.clone();
        ports.destination = self.destination.sharing("worker", vec![]);
        (ports, store)
    }

    /// A further worker over the same records, with its own kernel handle over a `NoScan` store.
    pub fn other_worker(&self) -> Kernel {
        let (ports, _) = self.worker_ports();
        Kernel::new(ports, WorkerId::mint(self.at(), self.draw()).unwrap())
    }

    pub fn note(&self, sources: Vec<Key>) -> Key {
        let id = NoteId::mint(self.at(), self.draw()).unwrap();
        let body = ContentHash::of(b"a derived note");
        let compartment = CompartmentId::of(self.scope);
        let mut note = Note::new(id, body, self.scope, compartment, self.at());
        note.sources = sources;
        self.put(Record::Note(note));
        Key::Note(id)
    }

    pub fn connection(&self) -> Key {
        self.connection_in(self.scope, CompartmentId::of(self.scope))
    }

    pub fn connection_in(&self, scope: ScopeId, compartment: CompartmentId) -> Key {
        let id = ConnectionId::new(&format!("connection-{}", self.draw())).unwrap();
        let mut connection = Connection::new(
            id.clone(),
            ConnectorName::new("intake-spool").unwrap(),
            ConnectorVersion::new("1").unwrap(),
            ContentHash::of(b"a manifest"),
            scope,
            compartment,
            self.at(),
        );
        connection.state = ConnectionState::Admitted;
        self.put(Record::Connection(connection));
        Key::Connection(id)
    }

    pub fn trace_entries(&self) -> Vec<TraceEntry> {
        let rows = self.observer().scan(RecordKind::TraceEntry).unwrap();
        let entries = rows.into_iter().map(|row| match row.into_record() {
            Record::TraceEntry(entry) => entry,
            other => panic!("{other:?} under a trace entry key"),
        });
        entries.collect()
    }

    /// `entry` requires exactly one stored trace entry matching `task`, `kind` and `inputs`.
    #[track_caller]
    pub fn entry(&self, task: TaskId, kind: &str, inputs: &[Key]) -> TraceEntry {
        let mut found = self.trace_entries();
        found.retain(|entry| {
            (entry.task, entry.kind.as_str(), &entry.inputs[..]) == (task, kind, inputs)
        });
        assert_eq!(
            found.len(),
            1,
            "one {kind} entry of {task:?} over {inputs:?}: {found:?}"
        );
        found.remove(0)
    }

    /// Each trace entry of a run of `task` whose key is outside `old` cites the task's first entry and has stored
    /// inputs. The first entry is a `bind` entry with an `outcome`; it cites the event that `new_task` bound.
    /// `runs_traced` returns the run entries' labels, sorted.
    #[track_caller]
    pub fn runs_traced(&self, task: TaskId, old: &[Key]) -> Vec<String> {
        let event = self.opened.borrow()[&task];
        assert_eq!(self.event(event).task, Some(task), "the event's task");
        let mut entries = self.trace_entries();
        entries.retain(|e| e.task == task && !old.contains(&Key::TraceEntry(e.id)));
        let is_first = |e: &TraceEntry| e.kind.as_str() == "bind" && e.outcome.is_some();
        let bind = entries.iter().position(is_first).expect("a first entry");
        let bind = entries.remove(bind);
        assert_eq!(bind.cause, Cause::By(Key::Event(event)), "the bound event");
        let first = Cause::By(Key::TraceEntry(bind.id));
        let own = |key: &Key| matches!(key, Key::Operation(id) if self.operation(*id).task == task);
        let failed = |e: &TraceEntry| matches!(e.outcome, Some(Outcome::Failed { .. }));
        let fact = |e: &TraceEntry| failed(e) || e.kind.as_str() == "receipt";
        entries.retain(|e| !(fact(e) && e.inputs.iter().any(own)));
        let labels = entries.iter().map(|entry| {
            assert_eq!(entry.cause, first, "the cause of {entry:?}");
            let stored = |key| self.observer().get(key).unwrap().is_some();
            assert!(entry.inputs.iter().all(stored), "the inputs of {entry:?}");
            String::from(entry.kind.as_str())
        });
        let mut labels: Vec<String> = labels.collect();
        labels.sort();
        labels
    }

    /// An `effect` entry holds no outcome, names stored operations of its compartment, each once and in ascending
    /// order, and cites the `bind` entry of its own task, which can be a task that asked for the operation earlier.
    #[track_caller]
    fn intent_in_form(&self, entry: &TraceEntry) {
        let rule =
            "an effect entry names operations in order, cites its bind entry and holds no outcome";
        let first = Cause::By(Key::TraceEntry(self.entry(entry.task, "bind", &[]).id));
        let home = |key: &Key| match self.observer().get(key).unwrap()?.into_record() {
            Record::Operation(operation) => Some(operation.compartment),
            _ => None,
        };
        let mut homes = entry.inputs.iter().map(home);
        let ordered = !entry.inputs.is_empty() && entry.inputs.is_sorted_by(|one, next| one < next);
        let named = ordered && homes.all(|home| home == Some(entry.compartment));
        let whole = named && entry.cause == first && entry.outcome.is_none();
        assert!(whole, "{rule}: {entry:?}");
    }

    /// Each commit in `applied` that puts operations as `Intended` puts one `effect` entry, whose inputs, as put and as
    /// stored, are the keys of exactly those in ascending order. No other commit puts one, and the store holds none beside
    /// these.
    #[track_caller]
    fn intents_by_commit(&self) {
        let rule = "each commit's effect entry names the intents it put, and no other entry does";
        let mut stored = self.trace_entries();
        stored.retain(|entry| entry.kind.as_str() == "effect");
        for commit in locked(&self.applied).iter() {
            let intended = |put: &Put| match put.record() {
                Record::Operation(row) => row.state == OperationState::Intended,
                _ => false,
            };
            let puts = commit.puts().iter().filter(|put| intended(put));
            let mut puts: Vec<Key> = puts.map(Put::key).collect();
            puts.sort();
            let keys: Vec<Key> = commit.puts().iter().map(Put::key).collect();
            let own = stored.extract_if(.., |entry| keys.contains(&Key::TraceEntry(entry.id)));
            let named: Vec<Vec<Key>> = own.map(|entry| entry.inputs).collect();
            let want = Vec::from_iter((!puts.is_empty()).then_some(puts));
            assert!(named == want, "{rule}: {named:?} for {want:?}");
            assert_eq!(
                commit
                    .puts()
                    .iter()
                    .filter_map(|p| match p.record() {
                        Record::TraceEntry(e) if e.kind.as_str() == "effect" =>
                            Some(e.inputs.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
                want
            );
        }
        assert!(stored.is_empty(), "{rule}: {stored:?}");
    }

    /// Each trace entry with `operation`'s key among its inputs must be an `effect` entry in form, or belong to the
    /// operation's task, hold that key as its sole input and cite the task's `bind` entry. `outcome_entries`
    /// returns sorted `"<kind> <outcome>"` strings of the entries beside the `effect` entries, and holds every `effect`
    /// entry of the store to the commit that put it.
    #[track_caller]
    pub fn outcome_entries(&self, operation: OperationId) -> Vec<String> {
        self.intents_by_commit();
        let key = Key::Operation(operation);
        let task = self.operation(operation).task;
        let first = Cause::By(Key::TraceEntry(self.entry(task, "bind", &[]).id));
        let mut entries = self.trace_entries();
        entries.retain(|entry| entry.inputs.contains(&key));
        let intent = |entry: &TraceEntry| entry.kind.as_str() == "effect";
        let (intents, outcomes): (Vec<_>, Vec<_>) = entries.into_iter().partition(intent);
        intents.iter().for_each(|entry| self.intent_in_form(entry));
        let mut found: Vec<String> = outcomes
            .into_iter()
            .map(|entry| {
                let held = (entry.task, &entry.inputs[..], &entry.cause);
                let want = (task, std::slice::from_ref(&key), &first);
                assert_eq!(held, want, "the task, inputs and cause of {entry:?}");
                let outcome = match &entry.outcome {
                    Some(Outcome::Completed) => String::from("completed"),
                    Some(Outcome::Failed { class, code }) => format!("{class:?} {}", code.as_str()),
                    None => String::from("none"),
                };
                format!("{} {outcome}", entry.kind.as_str())
            })
            .collect();
        found.sort();
        found
    }

    /// Each stored trace entry of `task` must be the task's one `bind` entry, an `effect` entry in form, or hold
    /// exactly one input, the key of a stored operation of `task`.
    #[track_caller]
    pub fn entries_in_form(&self, task: TaskId) {
        let rule = "each entry beside the bind entry holds one input, an operation of its task";
        let first = self.entry(task, "bind", &[]).id;
        let mut entries = self.trace_entries();
        entries.retain(|entry| entry.task == task && entry.id != first);
        for entry in entries {
            if entry.kind.as_str() == "effect" {
                self.intent_in_form(&entry);
                continue;
            }
            let named = match &entry.inputs[..] {
                [key @ Key::Operation(_)] => self.observer().get(key).unwrap(),
                _ => None,
            };
            match named.map(Versioned::into_record) {
                Some(Record::Operation(operation)) if operation.task == task => {}
                named => panic!("{rule}: {entry:?} names {named:?}"),
            }
        }
    }
}

/// `entry_set` sorts `entries` for comparison with `Rig::outcome_entries`.
pub fn entry_set(entries: &[&str]) -> Vec<String> {
    let mut set: Vec<String> = entries.iter().map(|entry| String::from(*entry)).collect();
    set.sort();
    set
}

/// A kernel of a further worker over a `NoScan` store whose destination is `destination`.
pub fn kernel_with(
    rig: &Rig,
    destination: Arc<dyn tod_core::ports::destination::Destination>,
) -> Kernel {
    let (mut ports, _) = rig.worker_ports();
    ports.destination = destination;
    Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap())
}

/// A kernel of a further worker whose record store is `store`.
pub fn kernel_on(rig: &Rig, store: Arc<Hooked>) -> Kernel {
    let mut ports: Ports = rig.ports.worker().ports();
    ports.record_store = store;
    ports.destination = rig.destination.sharing("worker", vec![]);
    Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap())
}

/// A kernel of a further worker whose record store is `store` and whose destination is `destination`.
pub fn kernel_of(
    rig: &Rig,
    store: Arc<dyn RecordStore>,
    destination: Arc<dyn Destination>,
) -> Kernel {
    let mut ports: Ports = rig.ports.worker().ports();
    ports.record_store = store;
    ports.destination = destination;
    Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap())
}

/// A peer's write of `record` under its stored version, through a handle of its own.
pub fn peer_put(rig: &Rig, record: Record) -> impl FnOnce() + Send + 'static {
    let store = rig.worker_store();
    move || {
        let expect = match store.get(&record.key()).unwrap() {
            Some(row) => Expect::Version(row.version()),
            None => Expect::Absent,
        };
        assert_eq!(store.commit(Transaction::new().put(record, expect)), Ok(()));
    }
}
