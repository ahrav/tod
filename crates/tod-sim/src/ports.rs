//! A slot's port wrappers. For each fallible port call of a live slot, `Engine::before` selects the grant; a
//! dead slot's wrappers answer fallible calls themselves, under `DEAD_SLOT_BOUND`. `Clock::now` and
//! `Entropy::next_u128` call their adapters directly.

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
use tod_core::verbs::{IntakeHealth, Lease, Settlement};

/// After a crash, the slot's next `DEAD_SLOT_BOUND` fallible calls return the port's unavailable error, and the
/// call after them panics with `DEAD_SLOT_PANIC`. `Clock::now` and `Entropy::next_u128` stand outside the count.
pub const DEAD_SLOT_BOUND: u64 = 64;

/// The first fallible call past `DEAD_SLOT_BOUND` panics with this `&'static str` payload.
pub const DEAD_SLOT_PANIC: &str = "a dead slot made a port call past the bound of 64";

pub const ILLEGAL_GRANT: &str = "the engine granted a fault that Method::allows rules out";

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
    SettleWait(CorrelationId, Settlement),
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
        let (fail_before, apply_and_fail) = match self {
            Self::Now | Self::Get | Self::Scan | Self::Read | Self::Ack => (true, false),
            Self::Commit | Self::Deliver => (true, true),
            Self::BlobPut | Self::BlobGet | Self::Lookup => (false, false),
        };
        match grant {
            Grant::Proceed | Grant::Crash => true,
            Grant::FailBefore => fail_before,
            Grant::ApplyAndFail => apply_and_fail,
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
    /// The caller receives the port's unavailable error before the call takes effect. For `deliver`, the
    /// destination drops the request and the caller receives `OutcomeUnknown`.
    FailBefore,
    /// An applied commit returns `Unavailable`; for `deliver`, the destination loses the response.
    ApplyAndFail,
    /// The slot dies: this call returns the port's unavailable error, and the slot's later fallible calls are
    /// dead calls.
    Crash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The adapter returned success; for a commit under `ApplyAndFail`, the commit applied.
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

/// Every `Engine` method runs on the rig's single thread. Among these methods, only `before` may run a role step
/// or call a wrapper.
pub trait Engine: Send + Sync {
    /// For each fallible port call on a live slot, the wrapper calls `before` once, outside its locks and before
    /// the adapter. A nested role step inside `before` uses a slot outside the active call stack.
    fn before(&self, slot: SlotId, call: &Call) -> Grant;

    /// For each call that reached its adapter, the wrapper calls `after` once with the adapter's true result.
    fn after(&self, slot: SlotId, call: &Call, outcome: &Outcome);

    fn start(&self, slot: SlotId, verb: &Verb, lease: Option<&Lease>);

    fn end(&self, slot: SlotId, verb: &Verb, probe: Option<&Probe>);
}

/// Takes `lock` with `try_lock` and recovers a poisoned lock.
///
/// # Panics
///
/// The helper panics with the lock's name if the rig's thread tries to acquire a lock it already holds.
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

/// A slot's wrappers share its death state. An engine that retains a slot's `Ports` must release that value at
/// the end of the run to break the reference cycle through `Gate`.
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
        run: impl FnOnce(Grant) -> Result<T, PortError>,
    ) -> Result<T, PortError> {
        let Some(grant) = self.admit(call) else {
            return Err(unavailable());
        };
        let result = run(grant);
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
            .pass(&Call::plain(Method::Now), |_| self.inner.now())
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.gate
            .pass(&Call::plain(Method::Get), |_| self.inner.get(key))
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.gate
            .pass(&Call::plain(Method::Scan), |_| self.inner.scan(kind))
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
        self.gate
            .pass(&call, |_| self.inner.put(compartment, bytes))
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        let call = Call::plain(Method::BlobGet);
        self.gate.pass(&call, |_| self.inner.get(compartment, hash))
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
            .pass(&call, |_| self.inner.read(source, after, max))
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        let call = Call::source(Method::Ack, source);
        self.gate.pass(&call, |_| self.inner.ack(source, through))
    }
}

impl Destination for Wrapper<InMemoryPorts> {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let call = Call::operation(Method::Deliver, operation);
        self.gate.pass(&call, |grant| {
            let destination = self.inner.destination();
            match grant {
                Grant::FailBefore => destination.drop_next_request(),
                Grant::ApplyAndFail => destination.lose_next_response(),
                Grant::Proceed | Grant::Crash => {}
            }
            destination.deliver(operation, payload)
        })
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        let call = Call::operation(Method::Lookup, operation);
        self.gate
            .pass(&call, |_| self.inner.destination().lookup(operation))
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

    type Watch = Box<dyn Fn(SlotId, &Call, &Outcome) + Send>;

    #[derive(Default)]
    pub(crate) struct Scripted {
        grants: Mutex<BTreeMap<(SlotId, u32), Grant>>,
        steps: Mutex<BTreeMap<(SlotId, u32), Step>>,
        calls: Mutex<BTreeMap<SlotId, u32>>,
        seen: Mutex<Vec<Seen>>,
        watch: Mutex<Option<Watch>>,
    }

    impl Scripted {
        pub(crate) fn grant(&self, slot: SlotId, nth: u32, grant: Grant) {
            hold(&self.grants, "grants").insert((slot, nth), grant);
        }

        pub(crate) fn nest(&self, slot: SlotId, nth: u32, step: impl FnOnce() + Send + 'static) {
            hold(&self.steps, "steps").insert((slot, nth), Box::new(step));
        }

        pub(crate) fn watch(&self, watch: impl Fn(SlotId, &Call, &Outcome) + Send + 'static) {
            *hold(&self.watch, "watch") = Some(Box::new(watch));
        }

        pub(crate) fn seen(&self) -> Vec<Seen> {
            hold(&self.seen, "seen").clone()
        }

        pub(crate) fn unused(&self) -> Vec<(SlotId, u32)> {
            let grants = hold(&self.grants, "grants")
                .keys()
                .copied()
                .collect::<Vec<_>>();
            let steps = hold(&self.steps, "steps")
                .keys()
                .copied()
                .collect::<Vec<_>>();
            [grants, steps].concat()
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
            if let Some(watch) = hold(&self.watch, "watch").as_ref() {
                watch(slot, call, outcome);
            }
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
        Port, Probe, SlotId, Verb, hold, slot_ports,
    };

    const A: SlotId = SlotId(0);
    const B: SlotId = SlotId(1);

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

    fn compartment() -> CompartmentId {
        CompartmentId::of(scope())
    }

    fn task(draw: u128) -> Task {
        let id = TaskId::mint(at(), draw).expect("a time inside the id range");
        Task::new(id, Serves::Goal, scope(), compartment(), at())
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
        let id = OperationId::derive(compartment(), task, Serves::Goal, &effect, &to());
        let hash = ContentHash::of(b"body");
        Operation::new(id, task, hash, to(), scope(), compartment(), at())
    }

    fn held(adapters: &InMemoryPorts, operation: &Operation) -> Vec<Vec<u8>> {
        let writes = adapters.destination().writes(&to());
        writes
            .iter()
            .filter(|write| write.operation_id() == operation.id)
            .map(|write| write.payload().to_vec())
            .collect()
    }

    fn sent(adapters: &InMemoryPorts) -> Vec<OperationId> {
        adapters.destination().sends(&to())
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

    const fn plain(method: Method) -> Call {
        Call {
            method,
            keys: Keys::None,
        }
    }

    fn source_call(method: Method) -> Call {
        Call {
            method,
            keys: Keys::Source(source()),
        }
    }

    fn operation_call(method: Method, operation: &Operation) -> Call {
        Call {
            method,
            keys: Keys::Operation(operation.id, to()),
        }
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

    fn one() -> Position {
        Position::new(1).expect("a delivery's position")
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
        let expected = vec![
            Seen::Before(A, commit_call(&task)),
            Seen::After(A, commit_call(&task), Outcome::Done),
            Seen::Before(A, plain(Method::Get)),
            Seen::After(A, plain(Method::Get), Outcome::Done),
        ];
        assert_eq!(rig.engine.seen(), expected);
    }

    #[test]
    fn every_method_forwards_on_a_live_slot() {
        let rig = rig();
        let (task, operation) = (task(2), operation(3));
        rig.adapters.record_store().set(Timestamp::from_millis(70));
        rig.adapters
            .record_store()
            .commit(put(&task))
            .expect("a direct commit");
        rig.adapters.intake().push(&source(), arrival());
        let acked = Arc::new(Mutex::new(Vec::new()));
        let (watched, seen_acks) = (Arc::clone(&rig.adapters), Arc::clone(&acked));
        rig.engine.watch(move |_, call, _| {
            if call.method == Method::Ack {
                hold(&seen_acks, "acked").push(watched.intake().acked(&source()));
            }
        });
        let store = &rig.a.record_store;
        assert_eq!(store.now(), Ok(Timestamp::from_millis(70)));
        let rows = store.scan(RecordKind::Task).expect("a proceeding scan");
        let rows: Vec<Record> = rows.into_iter().map(|row| row.into_record()).collect();
        assert_eq!(rows, [Record::Task(task.clone())]);
        let hash = rig.a.blob_store.put(compartment(), b"blob").expect("a put");
        let raw = rig.adapters.ports().blob_store;
        assert_eq!(raw.get(compartment(), &hash), Ok(Some(b"blob".to_vec())));
        let got = rig.a.blob_store.get(compartment(), &hash);
        assert_eq!(got, Ok(Some(b"blob".to_vec())));
        rig.adapters.intake().fail_next_reads(&source(), 1);
        let first = rig.a.intake.read(&source(), Position::START, 4);
        assert_eq!(
            failed(first),
            Some(PortErrorKind::Unavailable),
            "the armed read"
        );
        let batch = rig.a.intake.read(&source(), Position::START, 4);
        assert_eq!(batch.expect("a proceeding read").arrivals(), [arrival()]);
        assert_eq!(rig.a.intake.ack(&source(), one()), Ok(()));
        assert_eq!(rig.adapters.intake().acked(&source()), one());
        assert_eq!(
            *hold(&acked, "acked"),
            [one()],
            "`after` sees the moved position"
        );
        let receipt = rig
            .a
            .destination
            .deliver(&operation, b"held")
            .expect("a delivery");
        let looked = rig.a.destination.lookup(&operation);
        assert_eq!(looked, Ok(Some(receipt)), "the lookup finds the held write");
        assert_eq!(held(&rig.adapters, &operation), [b"held".to_vec()]);
        let twin = InMemoryPorts::new(5);
        let _ = twin.worker();
        let draws = [rig.a.entropy.next_u128(), rig.a.entropy.next_u128()];
        let expected = [
            twin.ports().entropy.next_u128(),
            twin.ports().entropy.next_u128(),
        ];
        assert_eq!(
            draws, expected,
            "the wrapped stream is the adapter's stream"
        );
        let calls: Vec<Call> = rig
            .engine
            .seen()
            .into_iter()
            .filter_map(|seen| match seen {
                Seen::Before(A, call) => Some(call),
                _ => None,
            })
            .collect();
        let expected = [
            plain(Method::Now),
            plain(Method::Scan),
            plain(Method::BlobPut),
            plain(Method::BlobGet),
            source_call(Method::Read),
            source_call(Method::Read),
            source_call(Method::Ack),
            operation_call(Method::Deliver, &operation),
            operation_call(Method::Lookup, &operation),
        ];
        assert_eq!(calls, expected, "entropy draws reach no engine call");
        assert_eq!(
            rig.engine.seen().len(),
            2 * expected.len(),
            "one `after` for each"
        );
    }

    #[test]
    fn fail_before_returns_unavailable_and_leaves_the_adapter_unchanged() {
        let rig = rig();
        let task = task(2);
        rig.adapters.intake().push(&source(), arrival());
        rig.adapters.intake().fail_next_reads(&source(), 1);
        for nth in 0..4 {
            rig.engine.grant(A, nth, Grant::FailBefore);
        }
        let unavailable = Some(PortErrorKind::Unavailable);
        assert_eq!(
            failed(rig.a.record_store.get(&Key::Task(task.id))),
            unavailable
        );
        let commit = rig.a.record_store.commit(put(&task));
        assert_eq!(commit, Err(CommitError::Unavailable));
        assert_eq!(
            stored(&rig.adapters, &task),
            None,
            "the commit never reached the store"
        );
        assert_eq!(
            failed(rig.a.intake.read(&source(), Position::START, 4)),
            unavailable
        );
        assert_eq!(failed(rig.a.intake.ack(&source(), one())), unavailable);
        assert_eq!(
            rig.adapters.intake().acked(&source()),
            Position::START,
            "nothing acknowledged"
        );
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
        assert!(rig.engine.unused().is_empty());
        let raw = rig.adapters.ports().intake;
        let armed = raw.read(&source(), Position::START, 4);
        assert_eq!(
            failed(armed),
            unavailable,
            "the armed read failure still waits"
        );
        let batch = raw.read(&source(), Position::START, 4).expect("a read");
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
        let rows = Arc::new(Mutex::new(Vec::new()));
        let (watched, seen_rows, theirs) =
            (Arc::clone(&rig.adapters), Arc::clone(&rows), task.clone());
        rig.engine.watch(move |_, _, _| {
            hold(&seen_rows, "rows").push(stored(&watched, &theirs));
        });
        rig.engine.grant(A, 0, Grant::ApplyAndFail);
        rig.engine.grant(A, 1, Grant::ApplyAndFail);
        assert_eq!(
            rig.a.record_store.commit(put(&task)),
            Err(CommitError::Unavailable)
        );
        let row = Some(Record::Task(task.clone()));
        assert_eq!(stored(&rig.adapters, &task), row);
        let refused = rig.a.record_store.commit(put(&task));
        let conflict = CommitError::Conflict(Key::Task(task.id));
        assert_eq!(
            refused,
            Err(conflict.clone()),
            "a refused commit returns its true result"
        );
        let expected = vec![
            Seen::Before(A, commit_call(&task)),
            Seen::After(A, commit_call(&task), Outcome::Done),
            Seen::Before(A, commit_call(&task)),
            Seen::After(A, commit_call(&task), Outcome::Refused(conflict)),
        ];
        assert_eq!(rig.engine.seen(), expected);
        assert!(
            rig.engine.unused().is_empty(),
            "the second grant met the second commit"
        );
        let rows = hold(&rows, "rows").clone();
        assert_eq!(rows, [row.clone(), row], "`after` sees the applied row");
    }

    #[test]
    fn the_deliver_grants_drop_the_request_or_lose_the_answer() {
        for (grant, writes) in [(Grant::FailBefore, 0), (Grant::ApplyAndFail, 1)] {
            let rig = rig();
            let operation = operation(3);
            let views = Arc::new(Mutex::new(Vec::new()));
            let (watched, seen_views, theirs) = (
                Arc::clone(&rig.adapters),
                Arc::clone(&views),
                operation.clone(),
            );
            rig.engine.watch(move |_, _, _| {
                let view = (sent(&watched), held(&watched, &theirs).len());
                hold(&seen_views, "views").push(view);
            });
            rig.engine.grant(A, 0, grant);
            let result = rig.a.destination.deliver(&operation, b"body");
            let unknown = Some(PortErrorKind::OutcomeUnknown);
            assert_eq!(failed(result), unknown, "{grant:?}");
            let payloads = vec![b"body".to_vec(); writes];
            assert_eq!(held(&rig.adapters, &operation), payloads, "{grant:?}");
            assert_eq!(sent(&rig.adapters), [operation.id], "{grant:?}");
            let call = operation_call(Method::Deliver, &operation);
            let outcome = Outcome::Failed(PortErrorKind::OutcomeUnknown);
            let expected = vec![Seen::Before(A, call.clone()), Seen::After(A, call, outcome)];
            assert_eq!(rig.engine.seen(), expected, "{grant:?}");
            let views = hold(&views, "views").clone();
            assert_eq!(
                views,
                [(vec![operation.id], writes)],
                "{grant:?}: inside `after`"
            );
        }
    }

    #[test]
    fn a_nested_deliver_leaves_the_armed_control_for_the_outer_call() {
        for (grant, writes) in [(Grant::FailBefore, 0), (Grant::ApplyAndFail, 1)] {
            let rig = rig();
            let (outer, inner) = (operation(3), operation(4));
            let (b, nested) = (rig.b.clone(), inner.clone());
            rig.engine.grant(A, 0, grant);
            rig.engine.nest(A, 0, move || {
                let answer = b.destination.deliver(&nested, b"inner");
                assert!(answer.is_ok(), "{grant:?}: the nested call proceeds");
            });
            let result = rig.a.destination.deliver(&outer, b"outer");
            assert_eq!(
                held(&rig.adapters, &inner),
                [b"inner".to_vec()],
                "{grant:?}"
            );
            assert_eq!(
                failed(result),
                Some(PortErrorKind::OutcomeUnknown),
                "{grant:?}: the outer call meets its armed control"
            );
            let payloads = vec![b"outer".to_vec(); writes];
            assert_eq!(held(&rig.adapters, &outer), payloads, "{grant:?}");
            assert_eq!(sent(&rig.adapters), [inner.id, outer.id], "{grant:?}");
        }
    }

    #[test]
    fn a_crash_grant_on_a_commit_or_a_deliver_reaches_no_adapter() {
        let rig = rig();
        let task = task(2);
        rig.engine.grant(A, 0, Grant::Crash);
        assert_eq!(
            rig.a.record_store.commit(put(&task)),
            Err(CommitError::Unavailable)
        );
        assert!(rig.gate.is_dead());
        assert_eq!(stored(&rig.adapters, &task), None);
        assert_eq!(rig.engine.seen(), [Seen::Before(A, commit_call(&task))]);

        let rig = self::rig();
        let operation = operation(3);
        rig.engine.grant(A, 0, Grant::Crash);
        let result = rig.a.destination.deliver(&operation, b"body");
        assert_eq!(failed(result), Some(PortErrorKind::Unavailable));
        assert!(rig.gate.is_dead());
        assert_eq!(sent(&rig.adapters), [], "no attempt stands in `sends`");
        assert_eq!(held(&rig.adapters, &operation), Vec::<Vec<u8>>::new());
        let call = operation_call(Method::Deliver, &operation);
        assert_eq!(rig.engine.seen(), [Seen::Before(A, call)]);
    }

    #[test]
    fn a_crashed_slot_reaches_no_adapter_and_panics_past_the_bound() {
        assert_eq!(DEAD_SLOT_BOUND, 64);
        assert!(DEAD_SLOT_PANIC.ends_with("the bound of 64"));
        let rig = rig();
        let (task, operation) = (task(2), operation(3));
        rig.adapters.intake().push(&source(), arrival());
        rig.adapters.intake().fail_next_reads(&source(), 1);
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
        assert_eq!(failed(rig.a.intake.ack(&source(), one())), unavailable);
        assert_eq!(
            failed(rig.a.destination.deliver(&operation, b"body")),
            unavailable
        );
        assert_eq!(failed(rig.a.destination.lookup(&operation)), unavailable);
        assert_eq!(
            failed(rig.a.blob_store.put(compartment(), b"x")),
            unavailable
        );
        let hash = ContentHash::of(b"x");
        assert_eq!(
            failed(rig.a.blob_store.get(compartment(), &hash)),
            unavailable
        );
        let made = 9;
        assert_eq!(stored(&rig.adapters, &task), None);
        assert_eq!(rig.adapters.intake().acked(&source()), Position::START);
        assert_eq!(
            sent(&rig.adapters),
            [],
            "no deliver reached the destination"
        );
        let raw = rig.adapters.ports();
        assert_eq!(
            raw.blob_store.get(compartment(), &hash),
            Ok(None),
            "no blob put"
        );
        let armed = raw.intake.read(&source(), Position::START, 4);
        assert_eq!(
            failed(armed),
            unavailable,
            "the armed read failure still waits"
        );
        let seen = vec![Seen::Before(A, plain(Method::Get))];
        assert_eq!(
            rig.engine.seen(),
            seen,
            "only the crashed call reached the engine"
        );
        rig.adapters.clock().set(Timestamp::from_millis(40));
        assert_eq!(
            rig.a.clock.now(),
            Timestamp::from_millis(40),
            "the clock still answers"
        );
        let _draw = rig.a.entropy.next_u128();
        for _ in made..64 {
            assert_eq!(failed(store.now()), unavailable);
        }
        let past = catch_unwind(AssertUnwindSafe(|| store.now()));
        let payload = past.expect_err("the 65th dead call panics");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&DEAD_SLOT_PANIC));
        assert_eq!(rig.engine.seen(), seen, "no dead call reached the engine");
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
        let expected = vec![
            Seen::Before(A, plain(Method::Get)),
            Seen::Before(B, commit_call(&task)),
            Seen::After(B, commit_call(&task), Outcome::Done),
            Seen::After(A, plain(Method::Get), Outcome::Done),
        ];
        assert_eq!(rig.engine.seen(), expected);
        assert!(rig.engine.unused().is_empty());
    }

    #[test]
    fn the_engine_records_the_marks() {
        let rig = rig();
        let task = task(2).id;
        let lease = Lease::new(task, FencingToken::new(1).expect("a token"), at());
        let dispatch = Verb::Dispatch(operation(3).id);
        let claim = Verb::Claim(task);
        let health = Verb::IntakeHealth(source());
        let probe = Probe {
            answer: IntakeHealth::new(HealthState::Quiet, Position::START, 0),
            judged: true,
        };
        let engine: &dyn super::Engine = rig.engine.as_ref();
        engine.start(A, &dispatch, Some(&lease));
        engine.start(A, &claim, None);
        engine.end(A, &claim, None);
        engine.end(A, &health, Some(&probe));
        let expected = vec![
            Seen::Start(A, dispatch, Some(lease)),
            Seen::Start(A, claim.clone(), None),
            Seen::End(A, claim, None),
            Seen::End(A, health, Some(probe)),
        ];
        assert_eq!(rig.engine.seen(), expected);
    }

    /// `row` returns the port, then whether `Grant::FailBefore` and `Grant::ApplyAndFail` are legal.
    const fn row(method: Method) -> (Port, bool, bool) {
        match method {
            Method::Now => (Port::RecordStore, true, false),
            Method::Get => (Port::RecordStore, true, false),
            Method::Scan => (Port::RecordStore, true, false),
            Method::Commit => (Port::RecordStore, true, true),
            Method::BlobPut => (Port::BlobStore, false, false),
            Method::BlobGet => (Port::BlobStore, false, false),
            Method::Read => (Port::Intake, true, false),
            Method::Ack => (Port::Intake, true, false),
            Method::Deliver => (Port::Destination, true, true),
            Method::Lookup => (Port::Destination, false, false),
        }
    }

    #[test]
    fn a_grant_that_the_table_rules_out_panics() {
        let methods = [
            Method::Now,
            Method::Get,
            Method::Scan,
            Method::Commit,
            Method::BlobPut,
            Method::BlobGet,
            Method::Read,
            Method::Ack,
            Method::Deliver,
            Method::Lookup,
        ];
        for method in methods {
            let (port, fail_before, apply_and_fail) = row(method);
            assert_eq!(plain(method).port(), port, "{method:?}");
            assert!(method.allows(Grant::Proceed), "{method:?}");
            assert!(method.allows(Grant::Crash), "{method:?}");
            assert_eq!(method.allows(Grant::FailBefore), fail_before, "{method:?}");
            assert_eq!(
                method.allows(Grant::ApplyAndFail),
                apply_and_fail,
                "{method:?}"
            );
        }
        let rig = rig();
        let operation = operation(3);
        rig.engine.grant(A, 0, Grant::FailBefore);
        let refused = catch_unwind(AssertUnwindSafe(|| rig.a.destination.lookup(&operation)));
        let payload = refused.expect_err("a fail-before grant on a lookup panics");
        let text = payload.downcast_ref::<String>().map_or("", String::as_str);
        assert!(text.starts_with(ILLEGAL_GRANT), "{text}");
        let call = operation_call(Method::Lookup, &operation);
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
