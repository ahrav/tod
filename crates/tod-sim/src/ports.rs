//! A slot's port wrappers consult `Engine::before` before each fallible port call.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::Clock;
use tod_core::ports::destination::Destination;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::intake::{Batch, Intake};
use tod_core::ports::record_store::{
    CommitError, Put, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DestinationId, EventId, Key, Operation, OperationId,
    Position, Receipt, SourceId, TaskId, Timestamp,
};
use tod_core::verbs::{IntakeHealth, Lease};

/// A dead slot's port calls return the port's unavailable error up to this count, and the next one panics.
pub const DEAD_SLOT_BOUND: u64 = 64;

pub const DEAD_SLOT_PANIC: &str = "a dead slot made a port call past the bound of 64";

pub const ILLEGAL_GRANT: &str = "the engine granted a fault that decision 1 rules out";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SlotId(pub u16);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verb {
    Intake(SourceId),
    IntakeHealth(SourceId),
    Bind(EventId),
    Claim(TaskId),
    CommitStep {
        handled: Vec<EventId>,
        waits: Vec<CorrelationId>,
        destinations: Vec<DestinationId>,
    },
    RegisterWait(CorrelationId),
    RequestEffect(DestinationId),
    Dispatch(OperationId),
    SettleWait {
        correlation: CorrelationId,
        completion: Option<EventId>,
    },
    RecordReceipt(OperationId),
    Reconcile(OperationId),
    CancelTask(TaskId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Port {
    RecordStore,
    BlobStore,
    Intake,
    Destination,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Method {
    Now,
    Get,
    Scan,
    Commit,
    BlobPut,
    BlobGet,
    Read,
    Ack,
    Deliver,
    Lookup,
}

impl Method {
    #[must_use]
    pub const fn port(self) -> Port {
        match self {
            Self::Now | Self::Get | Self::Scan | Self::Commit => Port::RecordStore,
            Self::BlobPut | Self::BlobGet => Port::BlobStore,
            Self::Read | Self::Ack => Port::Intake,
            Self::Deliver | Self::Lookup => Port::Destination,
        }
    }

    #[must_use]
    pub const fn allows(self, grant: Grant) -> bool {
        match grant {
            Grant::Proceed | Grant::Crash => true,
            Grant::FailBefore => !matches!(self, Self::BlobPut | Self::BlobGet | Self::Lookup),
            Grant::ApplyAndFail => matches!(self, Self::Commit | Self::Deliver),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Keys {
    None,
    Puts(Vec<Key>),
    Operation(OperationId, DestinationId),
    Source(SourceId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub method: Method,
    pub keys: Keys,
}

impl Call {
    #[must_use]
    pub const fn port(&self) -> Port {
        self.method.port()
    }

    const fn plain(method: Method) -> Self {
        Self {
            method,
            keys: Keys::None,
        }
    }

    fn operation(method: Method, operation: &Operation) -> Self {
        let keys = Keys::Operation(operation.id, operation.destination.clone());
        Self { method, keys }
    }

    fn source(method: Method, source: &SourceId) -> Self {
        let keys = Keys::Source(source.clone());
        Self { method, keys }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Grant {
    Proceed,
    FailBefore,
    ApplyAndFail,
    Crash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Failed(PortErrorKind),
    Refused(CommitError),
}

impl Outcome {
    fn of<T>(result: &Result<T, PortError>) -> Self {
        result
            .as_ref()
            .map_or_else(|error| Self::Failed(error.kind()), |_| Self::Done)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub answer: IntakeHealth,
    pub judged: bool,
}

/// `before` is the one place where an engine runs a nested role step.
pub trait Engine: Send + Sync {
    fn before(&self, slot: SlotId, call: &Call) -> Grant;

    fn after(&self, slot: SlotId, call: &Call, outcome: &Outcome);

    fn start(&self, slot: SlotId, verb: &Verb, lease: Option<&Lease>);

    fn end(&self, slot: SlotId, verb: &Verb, probe: Option<&Probe>);
}

#[track_caller]
pub fn hold<'a, T>(lock: &'a Mutex<T>, name: &str) -> MutexGuard<'a, T> {
    match lock.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => {
            panic!(
                "the lock {name} is already held; the rig takes each lock once on its one thread"
            )
        }
    }
}

pub struct Gate {
    slot: SlotId,
    engine: Arc<dyn Engine>,
    dead: AtomicBool,
    dead_calls: AtomicU64,
}

impl Gate {
    #[must_use]
    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }

    fn admit(&self, call: &Call) -> Option<Grant> {
        if self.is_dead() {
            let earlier = self.dead_calls.fetch_add(1, Ordering::Relaxed);
            if earlier >= DEAD_SLOT_BOUND {
                std::panic::panic_any(DEAD_SLOT_PANIC);
            }
            return None;
        }
        let grant = self.engine.before(self.slot, call);
        let method = call.method;
        assert!(
            method.allows(grant),
            "{ILLEGAL_GRANT}: {grant:?} on {method:?}"
        );
        match grant {
            Grant::Crash => {
                self.dead.store(true, Ordering::Relaxed);
                None
            }
            Grant::FailBefore if call.method != Method::Deliver => None,
            grant => Some(grant),
        }
    }

    fn after(&self, call: &Call, outcome: &Outcome) {
        self.engine.after(self.slot, call, outcome);
    }

    fn pass<T>(
        &self,
        call: &Call,
        run: impl FnOnce() -> Result<T, PortError>,
    ) -> Result<T, PortError> {
        if self.admit(call).is_none() {
            return Err(unavailable());
        }
        let result = run();
        self.after(call, &Outcome::of(&result));
        result
    }
}

fn unavailable() -> PortError {
    let detail = "the rig failed the simulated worker's port call before its effect";
    PortError::new(PortErrorKind::Unavailable, detail)
}

struct Wrapper<T: ?Sized> {
    gate: Arc<Gate>,
    inner: Arc<T>,
}

fn wrapped<T: ?Sized>(gate: &Arc<Gate>, inner: Arc<T>) -> Arc<Wrapper<T>> {
    let gate = Arc::clone(gate);
    Arc::new(Wrapper { gate, inner })
}

impl RecordStore for Wrapper<dyn RecordStore> {
    fn now(&self) -> Result<Timestamp, PortError> {
        self.gate
            .pass(&Call::plain(Method::Now), || self.inner.now())
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.gate
            .pass(&Call::plain(Method::Get), || self.inner.get(key))
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.gate
            .pass(&Call::plain(Method::Scan), || self.inner.scan(kind))
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let puts = transaction.puts().iter().map(Put::key).collect();
        let call = Call {
            method: Method::Commit,
            keys: Keys::Puts(puts),
        };
        let Some(grant) = self.gate.admit(&call) else {
            return Err(CommitError::Unavailable);
        };
        let result = self.inner.commit(transaction);
        let outcome = result
            .as_ref()
            .map_or_else(|error| Outcome::Refused(error.clone()), |()| Outcome::Done);
        self.gate.after(&call, &outcome);
        match (grant, result) {
            (Grant::ApplyAndFail, Ok(())) => Err(CommitError::Unavailable),
            (_, result) => result,
        }
    }
}

impl BlobStore for Wrapper<dyn BlobStore> {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let call = Call::plain(Method::BlobPut);
        self.gate.pass(&call, || self.inner.put(compartment, bytes))
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        let call = Call::plain(Method::BlobGet);
        self.gate.pass(&call, || self.inner.get(compartment, hash))
    }
}

impl Clock for Wrapper<dyn Clock> {
    fn now(&self) -> Timestamp {
        self.inner.now()
    }
}

impl Entropy for Wrapper<dyn Entropy> {
    fn next_u128(&self) -> u128 {
        self.inner.next_u128()
    }
}

impl Intake for Wrapper<dyn Intake> {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        let call = Call::source(Method::Read, source);
        self.gate
            .pass(&call, || self.inner.read(source, after, max))
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        let call = Call::source(Method::Ack, source);
        self.gate.pass(&call, || self.inner.ack(source, through))
    }
}

impl Destination for Wrapper<InMemoryPorts> {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let call = Call::operation(Method::Deliver, operation);
        let Some(grant) = self.gate.admit(&call) else {
            return Err(unavailable());
        };
        let destination = self.inner.destination();
        match grant {
            Grant::FailBefore => destination.drop_next_request(),
            Grant::ApplyAndFail => destination.lose_next_response(),
            Grant::Proceed | Grant::Crash => {}
        }
        let result = destination.deliver(operation, payload);
        self.gate.after(&call, &Outcome::of(&result));
        result
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        let call = Call::operation(Method::Lookup, operation);
        self.gate
            .pass(&call, || self.inner.destination().lookup(operation))
    }
}

#[must_use]
pub fn slot_ports(
    slot: SlotId,
    adapters: Arc<InMemoryPorts>,
    engine: Arc<dyn Engine>,
) -> (Ports, Arc<Gate>) {
    let gate = Arc::new(Gate {
        slot,
        engine,
        dead: AtomicBool::new(false),
        dead_calls: AtomicU64::new(0),
    });
    let inner = adapters.ports();
    let ports = Ports {
        record_store: wrapped(&gate, inner.record_store),
        blob_store: wrapped(&gate, inner.blob_store),
        clock: wrapped(&gate, inner.clock),
        entropy: wrapped(&gate, inner.entropy),
        intake: wrapped(&gate, inner.intake),
        destination: wrapped(&gate, adapters),
    };
    (ports, gate)
}

#[cfg(test)]
pub(crate) mod scripted {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use tod_core::verbs::Lease;

    use super::{Call, Engine, Grant, Outcome, Probe, SlotId, Verb, hold};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Seen {
        Before(SlotId, Call),
        After(SlotId, Call, Outcome),
        Start(SlotId, Verb, Option<Lease>),
        End(SlotId, Verb, Option<Probe>),
    }

    type Step = Box<dyn FnOnce() + Send>;

    #[derive(Default)]
    pub(crate) struct Scripted {
        grants: Mutex<BTreeMap<(SlotId, u32), Grant>>,
        steps: Mutex<BTreeMap<(SlotId, u32), Step>>,
        calls: Mutex<BTreeMap<SlotId, u32>>,
        seen: Mutex<Vec<Seen>>,
    }

    impl Scripted {
        pub(crate) fn grant(&self, slot: SlotId, nth: u32, grant: Grant) {
            hold(&self.grants, "grants").insert((slot, nth), grant);
        }

        pub(crate) fn nest(&self, slot: SlotId, nth: u32, step: impl FnOnce() + Send + 'static) {
            hold(&self.steps, "steps").insert((slot, nth), Box::new(step));
        }

        pub(crate) fn seen(&self) -> Vec<Seen> {
            hold(&self.seen, "seen").clone()
        }

        fn record(&self, seen: Seen) {
            hold(&self.seen, "seen").push(seen);
        }
    }

    impl Engine for Scripted {
        fn before(&self, slot: SlotId, call: &Call) -> Grant {
            let nth = {
                let mut calls = hold(&self.calls, "calls");
                let count = calls.entry(slot).or_default();
                *count += 1;
                *count - 1
            };
            self.record(Seen::Before(slot, call.clone()));
            let step = hold(&self.steps, "steps").remove(&(slot, nth));
            if let Some(step) = step {
                step();
            }
            let grant = hold(&self.grants, "grants").remove(&(slot, nth));
            grant.unwrap_or(Grant::Proceed)
        }

        fn after(&self, slot: SlotId, call: &Call, outcome: &Outcome) {
            self.record(Seen::After(slot, call.clone(), outcome.clone()));
        }

        fn start(&self, slot: SlotId, verb: &Verb, lease: Option<&Lease>) {
            self.record(Seen::Start(slot, verb.clone(), lease.cloned()));
        }

        fn end(&self, slot: SlotId, verb: &Verb, probe: Option<&Probe>) {
            self.record(Seen::End(slot, verb.clone(), probe.cloned()));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::{Arc, Mutex};

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::intake::Arrival;
    use tod_core::ports::record_store::{
        CommitError, Expect, Record, RecordKind, RecordStore, Transaction,
    };
    use tod_core::ports::wiring::{InMemoryPorts, Ports};
    use tod_core::records::{
        CompartmentId, ContentHash, DeliveryKey, DestinationId, EffectKind, EventKind,
        FencingToken, Key, Operation, OperationId, Position, ScopeId, Serves, SourceId, Task,
        TaskId, Timestamp,
    };
    use tod_core::verbs::{HealthState, IntakeHealth, Lease};

    use super::scripted::{Scripted, Seen};
    use super::{
        Call, DEAD_SLOT_BOUND, DEAD_SLOT_PANIC, Gate, Grant, ILLEGAL_GRANT, Keys, Method, Outcome,
        Probe, SlotId, Verb, hold, slot_ports,
    };

    const A: SlotId = SlotId(0);
    const B: SlotId = SlotId(1);

    /// Slot `A` over the first worker of one family and slot `B` over a second worker, both on one engine.
    struct Rig {
        engine: Arc<Scripted>,
        adapters: Arc<InMemoryPorts>,
        a: Ports,
        gate: Arc<Gate>,
        b: Ports,
    }

    fn rig() -> Rig {
        let engine = Arc::new(Scripted::default());
        let first = InMemoryPorts::new(5);
        let second = Arc::new(first.worker());
        let adapters = Arc::new(first);
        let (a, gate) = slot_ports(A, Arc::clone(&adapters), engine.clone());
        let (b, _) = slot_ports(B, second, engine.clone());
        Rig {
            engine,
            adapters,
            a,
            gate,
            b,
        }
    }

    fn at() -> Timestamp {
        Timestamp::from_millis(1)
    }

    fn scope() -> ScopeId {
        ScopeId::mint(at(), 1).expect("a time inside the id range")
    }

    fn task(draw: u128) -> Task {
        let id = TaskId::mint(at(), draw).expect("a time inside the id range");
        Task::new(id, Serves::Goal, scope(), CompartmentId::of(scope()), at())
    }

    fn put(task: &Task) -> Transaction {
        Transaction::new().put(Record::Task(task.clone()), Expect::Absent)
    }

    fn stored(adapters: &InMemoryPorts, task: &Task) -> Option<Record> {
        let row = adapters.record_store().get(&Key::Task(task.id));
        row.expect("the adapter answers")
            .map(|row| row.into_record())
    }

    fn to() -> DestinationId {
        DestinationId::new("tracker").expect("a valid destination id")
    }

    fn operation(draw: u128) -> Operation {
        let task = task(draw).id;
        let effect = EffectKind::new("comment").expect("a valid effect kind");
        let compartment = CompartmentId::of(scope());
        let id = OperationId::derive(compartment, task, Serves::Goal, &effect, &to());
        let hash = ContentHash::of(b"body");
        Operation::new(id, task, hash, to(), scope(), compartment, at())
    }

    fn held(adapters: &InMemoryPorts, operation: &Operation) -> usize {
        let writes = adapters.destination().writes(&to());
        writes
            .iter()
            .filter(|write| write.operation_id() == operation.id)
            .count()
    }

    fn sent(adapters: &InMemoryPorts, operation: &Operation) -> usize {
        let sends = adapters.destination().sends(&to());
        sends.iter().filter(|id| **id == operation.id).count()
    }

    fn source() -> SourceId {
        SourceId::new("ci").expect("a valid source id")
    }

    fn arrival() -> Arrival {
        let key = DeliveryKey::new("d1").expect("a valid delivery key");
        Arrival::new(
            key,
            EventKind::new("build").expect("a valid kind"),
            vec![],
            vec![1],
        )
    }

    fn commit_call(task: &Task) -> Call {
        Call {
            method: Method::Commit,
            keys: Keys::Puts(vec![Key::Task(task.id)]),
        }
    }

    fn failed<T>(result: Result<T, PortError>) -> Option<PortErrorKind> {
        result.err().map(|error| error.kind())
    }

    fn afters(seen: &[Seen]) -> usize {
        seen.iter()
            .filter(|seen| matches!(seen, Seen::After(..)))
            .count()
    }

    #[test]
    fn proceed_reaches_the_adapter() {
        let rig = rig();
        let task = task(2);
        assert_eq!(rig.a.record_store.commit(put(&task)), Ok(()));
        assert_eq!(
            stored(&rig.adapters, &task),
            Some(Record::Task(task.clone()))
        );
        let read = rig
            .a
            .record_store
            .get(&Key::Task(task.id))
            .expect("a proceeding read");
        assert_eq!(
            read.map(|row| row.into_record()),
            Some(Record::Task(task.clone()))
        );
        let get = Call {
            method: Method::Get,
            keys: Keys::None,
        };
        let expected = vec![
            Seen::Before(A, commit_call(&task)),
            Seen::After(A, commit_call(&task), Outcome::Done),
            Seen::Before(A, get.clone()),
            Seen::After(A, get, Outcome::Done),
        ];
        assert_eq!(rig.engine.seen(), expected);
    }

    #[test]
    fn fail_before_returns_unavailable_and_leaves_the_adapter_unchanged() {
        let rig = rig();
        let task = task(2);
        rig.adapters.intake().push(&source(), arrival());
        for nth in 0..4 {
            rig.engine.grant(A, nth, Grant::FailBefore);
        }
        let read = rig.a.record_store.get(&Key::Task(task.id));
        assert_eq!(
            read.map_err(|error| error.kind()),
            Err(PortErrorKind::Unavailable)
        );
        let commit = rig.a.record_store.commit(put(&task));
        assert_eq!(commit, Err(CommitError::Unavailable));
        assert_eq!(
            stored(&rig.adapters, &task),
            None,
            "the commit never reached the store"
        );
        let batch = rig.a.intake.read(&source(), Position::START, 4);
        assert_eq!(
            batch.map_err(|error| error.kind()),
            Err(PortErrorKind::Unavailable)
        );
        let one = Position::new(1).expect("a delivery's position");
        let ack = rig.a.intake.ack(&source(), one);
        assert_eq!(
            ack.map_err(|error| error.kind()),
            Err(PortErrorKind::Unavailable)
        );
        assert_eq!(
            rig.adapters.intake().acked(&source()),
            Position::START,
            "nothing acknowledged"
        );
        let plain = |method| Call {
            method,
            keys: Keys::None,
        };
        let source_call = |method| Call {
            method,
            keys: Keys::Source(source()),
        };
        let expected = vec![
            Seen::Before(A, plain(Method::Get)),
            Seen::Before(A, commit_call(&task)),
            Seen::Before(A, source_call(Method::Read)),
            Seen::Before(A, source_call(Method::Ack)),
        ];
        assert_eq!(
            rig.engine.seen(),
            expected,
            "four `before` calls and no `after`"
        );
        let batch = rig
            .a
            .intake
            .read(&source(), Position::START, 4)
            .expect("a proceeding read");
        assert_eq!(
            batch.arrivals(),
            [arrival()],
            "the delivery stands at the source"
        );
    }

    #[test]
    fn apply_and_fail_stores_the_commit_and_passes_a_refusal_through() {
        let rig = rig();
        let task = task(2);
        rig.engine.grant(A, 0, Grant::ApplyAndFail);
        rig.engine.grant(A, 1, Grant::ApplyAndFail);
        assert_eq!(
            rig.a.record_store.commit(put(&task)),
            Err(CommitError::Unavailable)
        );
        assert_eq!(
            stored(&rig.adapters, &task),
            Some(Record::Task(task.clone()))
        );
        let refused = rig.a.record_store.commit(put(&task));
        let conflict = CommitError::Conflict(Key::Task(task.id));
        assert_eq!(
            refused,
            Err(conflict.clone()),
            "a refused commit returns its true result"
        );
        let seen = rig.engine.seen();
        assert_eq!(seen[1], Seen::After(A, commit_call(&task), Outcome::Done));
        assert_eq!(
            seen[3],
            Seen::After(A, commit_call(&task), Outcome::Refused(conflict))
        );
    }

    #[test]
    fn the_deliver_grants_drop_the_request_or_lose_the_answer() {
        for (grant, writes) in [(Grant::FailBefore, 0), (Grant::ApplyAndFail, 1)] {
            let rig = rig();
            let operation = operation(3);
            rig.engine.grant(A, 0, grant);
            let result = rig.a.destination.deliver(&operation, b"body");
            let unknown = Err(PortErrorKind::OutcomeUnknown);
            assert_eq!(result.map_err(|error| error.kind()), unknown, "{grant:?}");
            assert_eq!(held(&rig.adapters, &operation), writes, "{grant:?}");
            assert_eq!(sent(&rig.adapters, &operation), 1, "{grant:?}");
            let call = Call {
                method: Method::Deliver,
                keys: Keys::Operation(operation.id, to()),
            };
            let outcome = Outcome::Failed(PortErrorKind::OutcomeUnknown);
            let expected = vec![Seen::Before(A, call.clone()), Seen::After(A, call, outcome)];
            assert_eq!(rig.engine.seen(), expected, "{grant:?}");
        }
    }

    #[test]
    fn a_nested_deliver_leaves_the_armed_control_for_the_outer_call() {
        for (grant, writes) in [(Grant::FailBefore, 0), (Grant::ApplyAndFail, 1)] {
            let rig = rig();
            let (outer, inner) = (operation(3), operation(4));
            let b = rig.b.clone();
            let nested = inner.clone();
            let answer = Arc::new(Mutex::new(None));
            let slot = Arc::clone(&answer);
            rig.engine.grant(A, 0, grant);
            rig.engine.nest(A, 0, move || {
                *hold(&slot, "answer") = Some(b.destination.deliver(&nested, b"body").is_ok());
            });
            let result = rig.a.destination.deliver(&outer, b"body");
            assert_eq!(
                *hold(&answer, "answer"),
                Some(true),
                "{grant:?}: the nested call proceeds"
            );
            assert_eq!(held(&rig.adapters, &inner), 1, "{grant:?}");
            let unknown = Err(PortErrorKind::OutcomeUnknown);
            let outer_kind = result.map_err(|error| error.kind());
            assert_eq!(
                outer_kind, unknown,
                "{grant:?}: the outer call meets its armed control"
            );
            assert_eq!(held(&rig.adapters, &outer), writes, "{grant:?}");
            assert_eq!(sent(&rig.adapters, &outer), 1, "{grant:?}");
        }
    }

    #[test]
    fn a_crashed_slot_reaches_no_adapter_and_panics_past_the_bound() {
        let rig = rig();
        let (task, operation) = (task(2), operation(3));
        let compartment = CompartmentId::of(scope());
        rig.adapters.intake().push(&source(), arrival());
        rig.engine.grant(A, 0, Grant::Crash);
        let unavailable = Some(PortErrorKind::Unavailable);
        assert_eq!(
            failed(rig.a.record_store.get(&Key::Task(task.id))),
            unavailable
        );
        assert!(rig.gate.is_dead());
        let store = &rig.a.record_store;
        assert_eq!(store.commit(put(&task)), Err(CommitError::Unavailable));
        assert_eq!(failed(store.now()), unavailable);
        assert_eq!(failed(store.scan(RecordKind::Task)), unavailable);
        assert_eq!(
            failed(rig.a.intake.read(&source(), Position::START, 4)),
            unavailable
        );
        let one = Position::new(1).expect("a delivery's position");
        assert_eq!(failed(rig.a.intake.ack(&source(), one)), unavailable);
        assert_eq!(
            failed(rig.a.destination.deliver(&operation, b"body")),
            unavailable
        );
        assert_eq!(failed(rig.a.destination.lookup(&operation)), unavailable);
        assert_eq!(failed(rig.a.blob_store.put(compartment, b"x")), unavailable);
        let hash = ContentHash::of(b"x");
        assert_eq!(
            failed(rig.a.blob_store.get(compartment, &hash)),
            unavailable
        );
        assert_eq!(stored(&rig.adapters, &task), None);
        assert_eq!(rig.adapters.intake().acked(&source()), Position::START);
        assert_eq!(
            sent(&rig.adapters, &operation),
            0,
            "no deliver reached the destination"
        );
        let made = 9;
        let seen = rig.engine.seen();
        assert_eq!(seen.len(), 1, "only the crashed call reached the engine");
        assert_eq!(afters(&seen), 0);
        rig.adapters.clock().set(Timestamp::from_millis(40));
        assert_eq!(
            rig.a.clock.now(),
            Timestamp::from_millis(40),
            "the clock still answers"
        );
        let _draw = rig.a.entropy.next_u128();
        for _ in made..DEAD_SLOT_BOUND {
            assert!(store.now().is_err());
        }
        let past = catch_unwind(AssertUnwindSafe(|| store.now()));
        let payload = past.expect_err("the call past the bound panics");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&DEAD_SLOT_PANIC));
        assert_eq!(
            rig.engine.seen().len(),
            1,
            "no dead call reached the engine"
        );
    }

    #[test]
    fn a_second_slots_call_from_inside_before_returns() {
        let rig = rig();
        let task = task(2);
        let (b, theirs) = (rig.b.clone(), task.clone());
        rig.engine.nest(A, 0, move || {
            assert_eq!(b.record_store.commit(put(&theirs)), Ok(()));
        });
        let read = rig
            .a
            .record_store
            .get(&Key::Task(task.id))
            .expect("a proceeding read");
        let read = read.map(|row| row.into_record());
        assert_eq!(
            read,
            Some(Record::Task(task.clone())),
            "the nested commit lands before the read"
        );
        let get = Call {
            method: Method::Get,
            keys: Keys::None,
        };
        let expected = vec![
            Seen::Before(A, get.clone()),
            Seen::Before(B, commit_call(&task)),
            Seen::After(B, commit_call(&task), Outcome::Done),
            Seen::After(A, get, Outcome::Done),
        ];
        assert_eq!(rig.engine.seen(), expected);
    }

    #[test]
    fn the_engine_records_the_marks() {
        let rig = rig();
        let task = task(2).id;
        let lease = Lease::new(task, FencingToken::new(1).expect("a token"), at());
        let claim = Verb::Claim(task);
        let health = Verb::IntakeHealth(source());
        let probe = Probe {
            answer: IntakeHealth::new(HealthState::Quiet, Position::START, 0),
            judged: true,
        };
        let engine: &dyn super::Engine = rig.engine.as_ref();
        engine.start(A, &claim, Some(&lease));
        engine.end(A, &health, Some(&probe));
        let expected = vec![
            Seen::Start(A, claim, Some(lease)),
            Seen::End(A, health, Some(probe)),
        ];
        assert_eq!(rig.engine.seen(), expected);
    }

    #[test]
    fn a_grant_that_the_table_rules_out_panics() {
        let legal = [
            (Method::Get, Grant::FailBefore, true),
            (Method::Commit, Grant::ApplyAndFail, true),
            (Method::Deliver, Grant::ApplyAndFail, true),
            (Method::Lookup, Grant::Crash, true),
            (Method::Lookup, Grant::FailBefore, false),
            (Method::BlobPut, Grant::FailBefore, false),
            (Method::Ack, Grant::ApplyAndFail, false),
            (Method::Read, Grant::ApplyAndFail, false),
        ];
        for (method, grant, allowed) in legal {
            assert_eq!(method.allows(grant), allowed, "{grant:?} on {method:?}");
        }
        let rig = rig();
        let operation = operation(3);
        rig.engine.grant(A, 0, Grant::FailBefore);
        let refused = catch_unwind(AssertUnwindSafe(|| rig.a.destination.lookup(&operation)));
        let payload = refused.expect_err("a fail-before grant on a lookup panics");
        let text = payload.downcast_ref::<String>().map_or("", String::as_str);
        assert!(text.starts_with(ILLEGAL_GRANT), "{text}");
        let call = Call {
            method: Method::Lookup,
            keys: Keys::Operation(operation.id, to()),
        };
        assert_eq!(rig.engine.seen(), vec![Seen::Before(A, call)]);
    }

    #[test]
    fn the_lock_helper_names_a_held_lock_and_recovers_a_poisoned_one() {
        let lock = Mutex::new(7);
        let held = catch_unwind(AssertUnwindSafe(|| {
            let _first = hold(&lock, "the world");
            let _second = hold(&lock, "the world");
        }));
        let payload = held.expect_err("a second take panics");
        let text = payload.downcast_ref::<String>().map_or("", String::as_str);
        assert!(text.contains("the world"), "{text}");
        assert!(lock.is_poisoned(), "the panic poisoned the lock");
        assert_eq!(*hold(&lock, "the world"), 7, "a poisoned lock is recovered");
    }

    #[test]
    fn the_adapters_are_send() {
        fn send<T: Send>() {}
        send::<InMemoryPorts>();
        send::<Ports>();
    }
}
