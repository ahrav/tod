//! A slot's port wrappers. For each fallible port call of a live slot, `Engine::before` selects the grant; a
//! dead slot's wrappers answer fallible calls themselves, under `DEAD_SLOT_BOUND`. `Clock::now` and
//! `Entropy::next_u128` each count toward the run bound through `Engine::local` before calling their adapter.
//! `Sandbox`, `Compute` and the model port's `submit`, `quote` and `call` reach their adapters with no grant, also on a
//! dead slot.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::Clock;
use tod_core::ports::destination::Destination;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::intake::{Batch, Intake};
use tod_core::ports::model_access::{
    ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRequest, ProviderRequest, Submitted,
};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, Guard, IndexEntry, PageLimit, PendingSummary, Put, Record,
    RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Cause, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, DestinationId, EventId,
    EventStatus, FencingToken, Key, ModelVersion, Operation, OperationId, OperationState, Position,
    Receipt, Serves, SourceId, TaskId, Timestamp, WaitState,
};
use tod_core::verbs::{IntakeHealth, Lease, Settlement, StepEnd};

use crate::report::Decision;

/// After a slot crashes, its first `DEAD_SLOT_BOUND` port calls that reach `Gate::admit` return the port's
/// unavailable error, and `ModelFault::Throttled` for a `forward`. The next such call panics with `DEAD_SLOT_PANIC`.
/// `Clock::now` and `Entropy::next_u128` call `Gate::local`.
pub const DEAD_SLOT_BOUND: u64 = 64;

/// After a slot crashes, `Gate::admit` panics with this `&'static str` payload on each call after the first
/// `DEAD_SLOT_BOUND` calls.
pub const DEAD_SLOT_PANIC: &str = "a dead slot made a port call past the bound of 64";

pub const ILLEGAL_GRANT: &str = "the engine granted a fault that Method::allows rules out";

/// The `forward` wrapper panics with `PLANTED_ANSWER` where the provider logs the call as sent and answers an error.
pub const PLANTED_ANSWER: &str = "the provider answered a planted error to a call that it sent";

/// `Clock::now`, `Entropy::next_u128`, and `RecordStore::max_version` panic with `LOCAL_BOUND_PANIC` when called
/// past the run's bound or after its first failure.
pub const LOCAL_BOUND_PANIC: &str =
    "a clock, entropy or version-query call came past the run's bound or after its first failure";

/// `slot_ports` panics when the slot number equals `Decision::NO_SLOT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SlotId(pub u16);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verb {
    Intake(SourceId),
    IntakeHealth(SourceId),
    Bind(EventId),
    Claim(TaskId),
    CommitStep {
        then: StepEnd,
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
    ModelAccess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Method {
    Now,
    Get,
    Scan,
    EventByDelivery,
    PendingSummary,
    PendingByCorrelation,
    OpenWaitsOfTask,
    RecordsWith,
    RecordsDue,
    Commit,
    BlobPut,
    BlobGet,
    Read,
    Ack,
    Deliver,
    Lookup,
    Forward,
}

impl Method {
    #[must_use]
    pub const fn port(self) -> Port {
        match self {
            Self::Now
            | Self::Get
            | Self::Scan
            | Self::EventByDelivery
            | Self::PendingSummary
            | Self::PendingByCorrelation
            | Self::OpenWaitsOfTask
            | Self::RecordsWith
            | Self::RecordsDue
            | Self::Commit => Port::RecordStore,
            Self::BlobPut | Self::BlobGet => Port::BlobStore,
            Self::Read | Self::Ack => Port::Intake,
            Self::Deliver | Self::Lookup => Port::Destination,
            Self::Forward => Port::ModelAccess,
        }
    }

    #[must_use]
    pub const fn allows(self, grant: Grant) -> bool {
        let (fail_before, apply_and_fail) = match self {
            Self::Now
            | Self::Get
            | Self::Scan
            | Self::EventByDelivery
            | Self::PendingSummary
            | Self::PendingByCorrelation
            | Self::OpenWaitsOfTask
            | Self::RecordsWith
            | Self::RecordsDue
            | Self::Read
            | Self::Ack => (true, false),
            Self::Commit | Self::Deliver | Self::Forward => (true, true),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskPut {
    pub id: TaskId,
    pub serves: Serves,
    pub compartment: CompartmentId,
}

/// `expect` specifies the put's precondition; the remaining fields hold proposed operation values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationPut {
    pub id: OperationId,
    pub task: TaskId,
    pub compartment: CompartmentId,
    pub state: OperationState,
    pub receipt: bool,
    pub destination: DestinationId,
    pub expect: Expect,
}

/// `expect` specifies the put's precondition; the remaining fields hold proposed wait values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitPut {
    pub id: CorrelationId,
    pub task: TaskId,
    pub compartment: CompartmentId,
    pub state: WaitState,
    pub expect: Expect,
}

/// A commit records a `Completion` for each `Handled` event put that names both a correlation id and a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Completion {
    pub event: EventId,
    pub wait: CorrelationId,
    pub task: TaskId,
    pub compartment: CompartmentId,
    pub expect: Expect,
}

/// `fences` and `checks` hold a commit's guards, each kind in the transaction's order, so the engine reads which
/// lease's task and token the forwarded transaction carries and which key versions it requires. `operations`
/// and `waits` hold the commit's puts of those two record kinds in the transaction's order. `completions` holds
/// each event the commit puts as `Handled` under a correlation id and a task, in the transaction's order. Every
/// other call holds none of the five.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub method: Method,
    pub keys: Keys,
    pub fences: Vec<(TaskId, FencingToken)>,
    pub checks: Vec<(Key, Expect)>,
    pub tasks: Vec<TaskPut>,
    pub operations: Vec<OperationPut>,
    pub waits: Vec<WaitPut>,
    pub completions: Vec<Completion>,
    /// `handled` records correlation IDs from `Handled` events the commit puts, regardless of task association.
    pub handled: Vec<CorrelationId>,
}

impl Call {
    #[must_use]
    pub const fn port(&self) -> Port {
        self.method.port()
    }

    /// A call of `method` that names no key.
    #[must_use]
    pub const fn plain(method: Method) -> Self {
        Self::keyed(method, Keys::None)
    }

    /// Each commit list preserves the order of its entries in `transaction`.
    #[must_use]
    pub fn commit(transaction: &Transaction) -> Self {
        let keys = Keys::Puts(transaction.puts().iter().map(Put::key).collect());
        let mut call = Self::keyed(Method::Commit, keys);
        for guard in transaction.guards() {
            match guard {
                Guard::Fence(task, token) => call.fences.push((*task, *token)),
                Guard::Check(key, expect) => call.checks.push((key.clone(), *expect)),
            }
        }
        for put in transaction.puts() {
            let expect = put.expect();
            match put.record() {
                Record::Task(held) => call.tasks.push(TaskPut {
                    id: held.id,
                    serves: held.serves,
                    compartment: held.compartment,
                }),
                Record::Operation(held) => call.operations.push(OperationPut {
                    id: held.id,
                    task: held.task,
                    compartment: held.compartment,
                    state: held.state,
                    receipt: held.receipt.is_some(),
                    destination: held.destination.clone(),
                    expect,
                }),
                Record::Wait(held) => call.waits.push(WaitPut {
                    id: held.correlation_id,
                    task: held.task,
                    compartment: held.compartment,
                    state: held.state,
                    expect,
                }),
                Record::Event(held) if held.status == EventStatus::Handled => {
                    call.handled.extend(held.correlation_id);
                    let completion = |(wait, task)| Completion {
                        event: held.id,
                        wait,
                        task,
                        compartment: held.compartment,
                        expect,
                    };
                    let named = held.correlation_id.zip(held.task);
                    call.completions.extend(named.map(completion));
                }
                _ => {}
            }
        }
        call
    }

    fn operation(method: Method, operation: &Operation) -> Self {
        let keys = Keys::Operation(operation.id, operation.destination.clone());
        Self::keyed(method, keys)
    }

    fn source(method: Method, source: &SourceId) -> Self {
        Self::keyed(method, Keys::Source(source.clone()))
    }

    const fn keyed(method: Method, keys: Keys) -> Self {
        Self {
            method,
            keys,
            fences: Vec::new(),
            checks: Vec::new(),
            tasks: Vec::new(),
            operations: Vec::new(),
            waits: Vec::new(),
            completions: Vec::new(),
            handled: Vec::new(),
        }
    }
}

/// `Method::allows` decides which grants are legal for a method, and a wrapper panics with `ILLEGAL_GRANT` at any
/// other. Proceed and crash are legal on every method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Grant {
    Proceed,
    /// The caller receives the port's unavailable error before the call takes effect, and `ModelFault::Throttled` for a
    /// `forward`. For `deliver`, the request reaches the destination, which drops it, and the caller receives
    /// `OutcomeUnknown`.
    FailBefore,
    /// An applied commit returns `Unavailable`, and a refused commit its own error; for `deliver`, the
    /// destination loses the response; for `forward`, the caller receives `ModelFault::Unknown`.
    ApplyAndFail,
    /// The slot dies: this call returns what `FailBefore` gives it, and `Gate::admit` counts each later call that
    /// reaches it in `dead_calls`.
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
/// or call a wrapper. Each slot keeps its live occupant while any of its frames remain on the stack.
pub trait Engine: Send + Sync {
    /// `Gate::admit` calls `before` once per live-slot admission, outside the wrapper's locks. `Gate::pass` passes the
    /// grant to `run` only if `Gate::admit` returns `Some(grant)`. A nested role step inside `before` uses a slot
    /// outside the active call stack.
    fn before(&self, slot: SlotId, call: &Call) -> Grant;

    /// `outcome` is the status of the adapter's own result: `Done` for a commit that applied under `ApplyAndFail`.
    fn after(&self, slot: SlotId, call: &Call, outcome: &Outcome);

    fn start(&self, slot: SlotId, verb: &Verb, lease: Option<&Lease>);

    fn end(&self, slot: SlotId, verb: &Verb, probe: Option<&Probe>);

    /// For both live and dead slots, the wrapper calls `local` once per `Clock::now` or `Entropy::next_u128`
    /// call. If `local` returns `true`, the wrapper calls the adapter; if it returns `false`, the wrapper panics
    /// with `LOCAL_BOUND_PANIC`.
    fn local(&self, slot: SlotId) -> bool;

    fn window(&self, _slot: SlotId, _stage: Stage) -> Option<Window> {
        None
    }

    /// The wrapper calls `reading` after a successful key or page read if the slot is still live. `read` builds
    /// the `Reading` on demand.
    fn reading(&self, _slot: SlotId, _read: &dyn Fn() -> Reading) {}

    fn found(&self, _slot: SlotId) -> Option<Option<Found>> {
        None
    }

    /// `marked` sends `PassMark::Start` before `run` and `PassMark::End` after `run` returns.
    fn pass(&self, _slot: SlotId, _mark: PassMark<'_>) {}

    /// Call `scans` once per new worker. A second call resets the live worker's `WorkerHistory`.
    fn scans(&self, _slot: SlotId, _source: &SourceId, _page: PageLimit) {}

    /// The wrapper calls `sent` once per call that the provider answered, with the provider's quote for that request.
    fn sent(&self, _correlation: CorrelationId, _quote: Cost, _billed: Cost, _lost: bool) {}

    /// `again` is true where the last `room` was for the same ask: its port calls move to the phase at hand.
    fn room(&self, _calls: u32, _again: bool) {}
}

pub type Leased = (TaskId, FencingToken);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassMark<'a> {
    Start {
        /// Both renewal rules require `lease` to identify a `Running` task at pass start.
        lease: Option<Leased>,
        kept: &'a [Leased],
    },
    End {
        started: bool,
        slack: bool,
        renewed: bool,
        ended: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slack {
    Swept(usize),
    Rested,
}

impl Slack {
    pub(crate) const fn then(earlier: Option<Self>, sweeps: usize) -> Self {
        match earlier {
            Some(Self::Swept(nth)) if nth < sweeps => Self::Swept(nth + 1),
            None if sweeps > 0 => Self::Swept(1),
            _ => Self::Rested,
        }
    }
}

/// The ground whose window `Engine::window` answers: `Protected` for the protected check of a finish, `Size`
/// for the `TooLarge` ground, and `Cut` for the `Size` ground's answer at the call's last new reading ahead of
/// its last read. For `Cut`, `refused` holds that answer and `passed` its negation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Protected,
    Size,
    Cut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Window {
    pub passed: bool,
    pub refused: bool,
}

/// `Row` identifies a key lookup; each page variant records the query selector and its `after` cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    Row,
    Page(IndexEntry, Option<Key>),
    Pending(CorrelationId, Option<EventId>),
    Open(TaskId, Option<CorrelationId>),
}

/// A key lookup records the requested key even on a miss, with `None` as its version. A page read records each
/// returned row's key and version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub asked: Asked,
    pub rows: Vec<(Key, Option<u64>)>,
}

impl Reading {
    fn row(key: &Key, held: Option<&Versioned>) -> Self {
        let rows = vec![(key.clone(), held.map(Versioned::version))];
        Self {
            asked: Asked::Row,
            rows,
        }
    }

    fn page(asked: Asked, page: &[Versioned]) -> Self {
        let rows = page
            .iter()
            .map(|row| (row.record().key(), Some(row.version())));
        Self {
            asked,
            rows: rows.collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    Sent,
    Stored(WaitState),
    Settled(OperationState),
    Denied,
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
    /// When `no_cause` is true, the store wrapper sets each trace entry's cause to `Cause::Unrecorded` before
    /// calling the adapter.
    no_cause: bool,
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

    fn local(&self) {
        if !self.engine.local(self.slot) {
            std::panic::panic_any(LOCAL_BOUND_PANIC);
        }
    }

    fn reading(&self, read: impl Fn() -> Reading) {
        self.engine.reading(self.slot, &read);
    }

    fn paged(
        &self,
        method: Method,
        asked: impl Fn() -> Asked,
        read: impl FnOnce(Grant) -> Result<Vec<Versioned>, PortError>,
    ) -> Result<Vec<Versioned>, PortError> {
        let page = self.pass(&Call::plain(method), read)?;
        self.reading(|| Reading::page(asked(), &page));
        Ok(page)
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

/// `uncaused` changes only the `cause` field of each `Record::TraceEntry`, setting it to `Cause::Unrecorded`,
/// preserving guard and put order and expectations.
fn uncaused(transaction: &Transaction) -> Transaction {
    let guarded = transaction
        .guards()
        .iter()
        .fold(Transaction::new(), |held, guard| match guard {
            Guard::Check(key, expect) => held.check(key.clone(), *expect),
            Guard::Fence(task, token) => held.fence(*task, *token),
        });
    transaction.puts().iter().fold(guarded, |held, put| {
        let mut record = put.record().clone();
        if let Record::TraceEntry(entry) = &mut record {
            entry.cause = Cause::Unrecorded;
        }
        held.put(record, put.expect())
    })
}

impl RecordStore for Wrapper<dyn RecordStore> {
    fn max_version(&self) -> u64 {
        self.gate.local();
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.gate
            .pass(&Call::plain(Method::Now), |_| self.inner.now())
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let call = Call::plain(Method::Get);
        let held = self.gate.pass(&call, |_| self.inner.get(key))?;
        self.gate.reading(|| Reading::row(key, held.as_ref()));
        Ok(held)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.gate
            .pass(&Call::plain(Method::Scan), |_| self.inner.scan(kind))
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        let call = Call::plain(Method::EventByDelivery);
        self.gate
            .pass(&call, |_| self.inner.event_by_delivery(delivery))
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        let call = Call::plain(Method::PendingSummary);
        self.gate
            .pass(&call, |_| self.inner.pending_event_summary(source))
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let read = |_| {
            self.inner
                .pending_events_by_correlation(correlation, after, limit)
        };
        let asked = || Asked::Pending(correlation, after);
        self.gate.paged(Method::PendingByCorrelation, asked, read)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let read = |_| self.inner.open_waits_of_task(task, after, limit);
        let asked = || Asked::Open(task, after);
        self.gate.paged(Method::OpenWaitsOfTask, asked, read)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let read = |_| self.inner.records_with(entry, after, limit);
        let asked = || Asked::Page(entry.clone(), after.cloned());
        self.gate.paged(Method::RecordsWith, asked, read)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let call = Call::plain(Method::RecordsDue);
        let read = |_| self.inner.records_due(index, through, after, limit);
        self.gate.pass(&call, read)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let call = Call::commit(&transaction);
        let Some(grant) = self.gate.admit(&call) else {
            return Err(CommitError::Unavailable);
        };
        let transaction = if self.gate.no_cause {
            uncaused(&transaction)
        } else {
            transaction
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
        self.gate.local();
        self.inner.now()
    }
}

impl Entropy for Wrapper<dyn Entropy> {
    fn next_u128(&self) -> u128 {
        self.gate.local();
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

    fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        self.inner.last(source)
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

impl ModelAccess for Wrapper<InMemoryPorts> {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        self.inner.model_access().submit(correlation, request)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        let provider = self.inner.model_access();
        provider.quote(model, prompt_len, max_output)
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        self.inner.model_access().call(correlation, request)
    }

    fn forward(
        &self,
        correlation: CorrelationId,
        request: &ProviderRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let call = Call::plain(Method::Forward);
        let Some(grant) = self.gate.admit(&call) else {
            return Err(ModelError::new(ModelFault::Throttled, "nothing was sent"));
        };
        let (provider, len) = (self.inner.model_access(), request.body.len() as u64);
        let earlier = provider.forwards().len();
        let answer = provider.forward(correlation, request);
        assert!(
            answer.is_ok() || provider.forwards().len() == earlier,
            "{PLANTED_ANSWER}: {answer:?}"
        );
        let lost = grant == Grant::ApplyAndFail && answer.is_ok();
        let mut outcome = Outcome::Failed(PortErrorKind::Refused);
        if let Ok(answer) = &answer {
            let quote = provider.quote(request.model, len, request.max_output);
            self.gate.engine.sent(correlation, quote, answer.cost, lost);
            outcome = Outcome::Done;
        }
        self.gate.after(&call, &outcome);
        if lost {
            return Err(ModelError::new(ModelFault::Unknown, "the answer is lost"));
        }
        answer
    }
}

/// # Panics
///
/// `slot_ports` panics when `slot.0 == Decision::NO_SLOT`.
#[must_use]
pub fn slot_ports(
    slot: SlotId,
    adapters: Arc<InMemoryPorts>,
    engine: Arc<dyn Engine>,
) -> (Ports, Arc<Gate>) {
    wired(slot, adapters, engine, false)
}

pub(crate) fn wired(
    slot: SlotId,
    adapters: Arc<InMemoryPorts>,
    engine: Arc<dyn Engine>,
    no_cause: bool,
) -> (Ports, Arc<Gate>) {
    assert_ne!(slot.0, Decision::NO_SLOT, "slot {} is reserved", slot.0);
    let gate = Arc::new(Gate {
        slot,
        engine,
        dead: AtomicBool::new(false),
        dead_calls: AtomicU64::new(0),
        no_cause,
    });
    let inner = adapters.ports();
    let ports = Ports {
        record_store: wrapped(&gate, inner.record_store),
        blob_store: wrapped(&gate, inner.blob_store),
        clock: wrapped(&gate, inner.clock),
        entropy: wrapped(&gate, inner.entropy),
        intake: wrapped(&gate, inner.intake),
        destination: wrapped(&gate, Arc::clone(&adapters)),
        sandbox: inner.sandbox,
        compute: inner.compute,
        model_access: wrapped(&gate, adapters),
    };
    (ports, gate)
}

#[cfg(test)]
pub(crate) mod scripted {
    use std::any::Any;
    use std::collections::BTreeMap;
    use std::collections::btree_map::Entry;
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::sync::{Arc, Mutex};

    use tod_core::records::{CorrelationId, Cost};
    use tod_core::verbs::Lease;

    use super::{Call, Engine, Grant, Leased, Outcome, PassMark, Probe, SlotId, Verb, hold};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Seen {
        Before(SlotId, Call),
        After(SlotId, Call, Outcome),
        Start(SlotId, Verb, Option<Lease>),
        End(SlotId, Verb, Option<Probe>),
    }

    type Step = Box<dyn FnOnce() + Send>;

    /// `after` clones the handle under the `watch` lock and runs the watcher with that lock released, so a
    /// watcher may call `release` or `watch`. A watcher that released itself leaves `after` the last handle,
    /// which `after` drops under `active`.
    type Watch = Arc<Mutex<Box<dyn Fn(SlotId, &Call, &Outcome) + Send>>>;

    #[derive(Default)]
    pub(crate) struct Scripted {
        pub(crate) operation_reads:
            Mutex<Option<std::collections::BTreeSet<tod_core::records::OperationId>>>,
        grants: Mutex<BTreeMap<(SlotId, u32), Grant>>,
        steps: Mutex<BTreeMap<(SlotId, u32), Step>>,
        calls: Mutex<BTreeMap<SlotId, u32>>,
        seen: Mutex<Vec<Seen>>,
        starts: Mutex<Vec<(Option<Leased>, Vec<Leased>)>>,
        sends: Mutex<Vec<(CorrelationId, [Cost; 2], bool)>>,
        room: Mutex<u32>,
        watch: Mutex<Option<Watch>>,
        /// `after` holds this lock while a watcher runs and while it drops its handle of the watcher, and `before`
        /// takes it first, so a wrapper call that reaches `before` from a watcher, or from the `Drop` of what a
        /// released watcher or a step it released captured, panics before it takes an ordinal, a step or a
        /// grant. On a dead slot, `Gate::admit` returns `None` for the first `DEAD_SLOT_BOUND` calls and panics with
        /// `DEAD_SLOT_PANIC` on subsequent calls. Each `Clock::now` or `Entropy::next_u128`
        /// call reaches `local`, which answers `true`.
        active: Mutex<()>,
    }

    /// `settle` catches the panic of `run` before the next callback of a series runs and keeps the first payload
    /// in `first`. Dropping a later payload could panic after `catch_unwind` returns, so `settle` leaks each later
    /// payload. `catch_unwind` catches only unwinding panics.
    fn settle(first: &mut Option<Box<dyn Any + Send>>, run: impl FnOnce()) {
        if let Err(payload) = catch_unwind(AssertUnwindSafe(run)) {
            if first.is_none() {
                *first = Some(payload);
            } else {
                std::mem::forget(payload);
            }
        }
    }

    fn resume(first: Option<Box<dyn Any + Send>>) {
        if let Some(payload) = first {
            resume_unwind(payload);
        }
    }

    /// The caller of `vacant` releases the map's guard before it drops a value handed back, so a capture whose
    /// `Drop` takes that lock can acquire it.
    #[must_use]
    fn vacant<V>(entry: Entry<'_, (SlotId, u32), V>, value: V) -> Option<V> {
        match entry {
            Entry::Vacant(vacant) => {
                vacant.insert(value);
                None
            }
            Entry::Occupied(_) => Some(value),
        }
    }

    /// Callers release the map's guard before they call `refuse`, so the refused script's `Drop` may acquire
    /// that lock. A registration made from a watcher runs while `after` holds `active` and the watcher's own lock.
    #[track_caller]
    fn refuse<V>(refused: Option<V>, what: &str, place: (SlotId, u32)) {
        if let Some(value) = refused {
            drop(value);
            panic!("a {what} already stands at {place:?}");
        }
    }

    impl Scripted {
        #[track_caller]
        pub(crate) fn grant(&self, slot: SlotId, nth: u32, grant: Grant) {
            let refused = vacant(hold(&self.grants, "grants").entry((slot, nth)), grant);
            refuse(refused, "grant", (slot, nth));
        }

        #[track_caller]
        pub(crate) fn nest(&self, slot: SlotId, nth: u32, step: impl FnOnce() + Send + 'static) {
            let refused = vacant(
                hold(&self.steps, "steps").entry((slot, nth)),
                Box::new(step),
            );
            refuse(refused, "step", (slot, nth));
        }

        #[track_caller]
        pub(crate) fn watch(&self, watch: impl Fn(SlotId, &Call, &Outcome) + Send + 'static) {
            let refused = {
                let mut held = hold(&self.watch, "watch");
                if held.is_some() {
                    Some(watch)
                } else {
                    *held = Some(Arc::new(Mutex::new(Box::new(watch))));
                    None
                }
            };
            if let Some(watch) = refused {
                drop(watch);
                panic!("a watch already stands");
            }
        }

        pub(crate) fn seen(&self) -> Vec<Seen> {
            hold(&self.seen, "seen").clone()
        }

        /// Each send with its quote and its bill.
        pub(crate) fn sends(&self) -> Vec<(CorrelationId, [Cost; 2], bool)> {
            hold(&self.sends, "sends").clone()
        }

        pub(crate) fn take_room(&self) -> u32 {
            std::mem::take(&mut *hold(&self.room, "room"))
        }

        pub(crate) fn take_starts(&self) -> Vec<(Option<Leased>, Vec<Leased>)> {
            std::mem::take(&mut *hold(&self.starts, "starts"))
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

        /// `release` takes both guards before it moves anything out, and unlocks both before it drops what the
        /// steps and the watch captured. It drops each step and the watch in its own `settle` call, and after the
        /// last drop it resumes the first panic those calls caught. The handle that `after` holds keeps a running
        /// watcher alive across its own `release`. The engine isolates each script it drops: one step, one
        /// watcher handle, one refused closure. Two captures of one closure that both panic at their drop abort
        /// the test process, so each test closure holds at most one such capture.
        pub(crate) fn release(&self) {
            let (steps, watch) = {
                let mut steps = hold(&self.steps, "steps");
                let mut watch = hold(&self.watch, "watch");
                (std::mem::take(&mut *steps), watch.take())
            };
            let mut first = None;
            for step in steps.into_values() {
                settle(&mut first, || drop(step));
            }
            settle(&mut first, || drop(watch));
            resume(first);
        }

        fn record(&self, seen: Seen) {
            hold(&self.seen, "seen").push(seen);
        }
    }

    impl Engine for Scripted {
        fn sent(&self, correlation: CorrelationId, quote: Cost, billed: Cost, lost: bool) {
            hold(&self.sends, "sends").push((correlation, [quote, billed], lost));
        }

        fn room(&self, calls: u32, again: bool) {
            *hold(&self.room, "room") += if again { 0 } else { calls };
        }

        fn reading(&self, _: SlotId, read: &dyn Fn() -> super::Reading) {
            if let Some(ids) = hold(&self.operation_reads, "operation reads").as_mut() {
                for (key, _) in read().rows {
                    if let tod_core::records::Key::Operation(id) = key {
                        ids.insert(id);
                    }
                }
            }
        }

        fn before(&self, slot: SlotId, call: &Call) -> Grant {
            drop(hold(&self.active, "active watch"));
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
            let watch = hold(&self.watch, "watch").clone();
            if let Some(watch) = watch {
                let _active = hold(&self.active, "active watch");
                let mut first = None;
                settle(&mut first, || {
                    (hold(&watch, "watcher"))(slot, call, outcome)
                });
                settle(&mut first, || drop(watch));
                resume(first);
            }
        }

        fn start(&self, slot: SlotId, verb: &Verb, lease: Option<&Lease>) {
            self.record(Seen::Start(slot, verb.clone(), lease.cloned()));
        }

        fn end(&self, slot: SlotId, verb: &Verb, probe: Option<&Probe>) {
            self.record(Seen::End(slot, verb.clone(), probe.cloned()));
        }

        fn pass(&self, _: SlotId, mark: PassMark<'_>) {
            if let PassMark::Start { lease, kept } = mark {
                hold(&self.starts, "starts").push((lease, kept.to_vec()));
            }
        }

        fn local(&self, _: SlotId) -> bool {
            true
        }
    }
}

#[cfg(test)]
#[path = "../tests/support/on_drop.rs"]
pub(crate) mod on_drop;

#[cfg(test)]
mod tests {
    use std::any::Any;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, mpsc};

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::intake::Arrival;
    use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelFault, ProviderRequest};
    use tod_core::ports::record_store::{
        CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
        RecordStore, Transaction, Versioned,
    };
    use tod_core::ports::wiring::{InMemoryPorts, Ports};
    use tod_core::ports::{blob_store, clock, destination, entropy, intake, record_store};
    use tod_core::records::{
        CancelRule, Cause, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId,
        DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EventStatus,
        FencingToken, Key, ModelVersion, Operation, OperationId, OperationState, PayloadRef,
        Position, RunId, ScopeId, Serves, SourceId, SubjectId, Task, TaskId, Timestamp, TraceEntry,
        TraceId, TraceKind, Trigger, Wait, WaitState,
    };
    use tod_core::verbs::{HealthState, IntakeHealth, Lease};

    use super::on_drop::OnDrop;
    use super::scripted::{Scripted, Seen};
    use super::{
        Call, Completion, DEAD_SLOT_BOUND, DEAD_SLOT_PANIC, Engine, Gate, Grant, ILLEGAL_GRANT,
        Keys, LOCAL_BOUND_PANIC, Method, OperationPut, Outcome, PLANTED_ANSWER, Port, Probe,
        SlotId, TaskPut, Verb, WaitPut, hold, slot_ports, uncaused, wired, wrapped,
    };

    const A: SlotId = SlotId(0);
    const B: SlotId = SlotId(1);

    struct Rig {
        engine: Arc<Scripted>,
        adapters: Arc<InMemoryPorts>,
        peer: Arc<InMemoryPorts>,
        a: Ports,
        gate: Arc<Gate>,
        b: Ports,
        gate_b: Arc<Gate>,
    }

    fn rig() -> Rig {
        let engine = Arc::new(Scripted::default());
        let first = InMemoryPorts::new(5);
        let peer = Arc::new(first.worker());
        let adapters = Arc::new(first);
        let (a, gate) = slot_ports(A, Arc::clone(&adapters), engine.clone());
        let (b, gate_b) = slot_ports(B, Arc::clone(&peer), engine.clone());
        Rig {
            engine,
            adapters,
            peer,
            a,
            gate,
            b,
            gate_b,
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

    fn operation(draw: u128, payload: &[u8]) -> Operation {
        let task = task(draw).id;
        let effect = EffectKind::new("comment").expect("a valid effect kind");
        let id = OperationId::derive(compartment(), task, Serves::Goal, &effect, &to());
        let hash = ContentHash::of(payload);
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

    fn arrival_keyed(key: &str) -> Arrival {
        let key = DeliveryKey::new(key).expect("a valid delivery key");
        Arrival::new(
            key,
            EventKind::new("build").expect("a valid kind"),
            vec![],
            vec![1],
        )
    }

    fn arrival() -> Arrival {
        arrival_keyed("d1")
    }

    const fn plain(method: Method) -> Call {
        Call {
            method,
            keys: Keys::None,
            fences: Vec::new(),
            checks: Vec::new(),
            tasks: Vec::new(),
            operations: Vec::new(),
            waits: Vec::new(),
            completions: Vec::new(),
            handled: Vec::new(),
        }
    }

    const fn task_put(task: &Task) -> TaskPut {
        TaskPut {
            id: task.id,
            serves: task.serves,
            compartment: task.compartment,
        }
    }

    fn source_call(method: Method) -> Call {
        Call {
            keys: Keys::Source(source()),
            ..plain(method)
        }
    }

    fn operation_call(method: Method, operation: &Operation) -> Call {
        Call {
            keys: Keys::Operation(operation.id, to()),
            ..plain(method)
        }
    }

    fn commit_call(task: &Task) -> Call {
        Call {
            keys: Keys::Puts(vec![Key::Task(task.id)]),
            tasks: vec![task_put(task)],
            ..plain(Method::Commit)
        }
    }

    fn failed<T>(result: Result<T, PortError>) -> Option<PortErrorKind> {
        result.err().map(|error| error.kind())
    }

    fn position(n: u64) -> Position {
        Position::new(n).expect("a delivery's position")
    }

    fn one() -> Position {
        position(1)
    }

    fn before_after(slot: SlotId, call: &Call, outcome: Outcome) -> [Seen; 2] {
        [
            Seen::Before(slot, call.clone()),
            Seen::After(slot, call.clone(), outcome),
        ]
    }

    #[test]
    fn the_indexed_store_reads_pass_through_or_fail_before() {
        let rig = rig();
        let raw = rig.adapters.ports();
        let key = DeliveryKey::new("d1").expect("a valid delivery key");
        let delivery = DeliveryId::new(source(), key);
        let correlation = CorrelationId::mint(at(), 9).expect("a time inside the id range");
        let owner = task(2).id;
        let limit = PageLimit::MAX;
        let store = &rig.a.record_store;
        assert_eq!(
            store.event_by_delivery(&delivery),
            raw.record_store.event_by_delivery(&delivery)
        );
        assert_eq!(
            store.pending_event_summary(&source()),
            raw.record_store.pending_event_summary(&source())
        );
        let pending = store.pending_events_by_correlation(correlation, None, limit);
        let expected = raw
            .record_store
            .pending_events_by_correlation(correlation, None, limit);
        assert_eq!(pending, expected);
        let waits = store.open_waits_of_task(owner, None, limit);
        assert_eq!(
            waits,
            raw.record_store.open_waits_of_task(owner, None, limit)
        );
        let methods = [
            Method::EventByDelivery,
            Method::PendingSummary,
            Method::PendingByCorrelation,
            Method::OpenWaitsOfTask,
        ];
        let proceeded: Vec<Seen> = methods
            .iter()
            .flat_map(|method| before_after(A, &plain(*method), Outcome::Done))
            .collect();
        assert_eq!(rig.engine.seen(), proceeded);
        for nth in 4..8 {
            rig.engine.grant(A, nth, Grant::FailBefore);
        }
        let unavailable = Some(PortErrorKind::Unavailable);
        assert_eq!(failed(store.event_by_delivery(&delivery)), unavailable);
        assert_eq!(failed(store.pending_event_summary(&source())), unavailable);
        let pending = store.pending_events_by_correlation(correlation, None, limit);
        assert_eq!(failed(pending), unavailable);
        assert_eq!(
            failed(store.open_waits_of_task(owner, None, limit)),
            unavailable
        );
        let mut expected = proceeded;
        expected.extend(methods.iter().map(|method| Seen::Before(A, plain(*method))));
        assert_eq!(
            rig.engine.seen(),
            expected,
            "a failed read calls no `after`"
        );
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
        let read = rig.a.record_store.get(&Key::Task(task.id));
        let raw = rig.adapters.record_store().get(&Key::Task(task.id));
        assert_eq!(
            read, raw,
            "the wrapped row is the adapter's row, version and all"
        );
        let expected = [
            before_after(A, &commit_call(&task), Outcome::Done),
            before_after(A, &plain(Method::Get), Outcome::Done),
        ]
        .concat();
        assert_eq!(rig.engine.seen(), expected);
    }

    #[test]
    fn every_method_forwards_on_a_live_slot() {
        let rig = rig();
        let (task, operation) = (task(2), operation(3, b"held"));
        let raw = rig.adapters.ports();
        rig.adapters.record_store().set(Timestamp::from_millis(70));
        let stored_row = Transaction::new().put(Record::Task(task.clone()), Expect::Version(1));
        for transaction in [put(&task), stored_row] {
            raw.record_store
                .commit(transaction)
                .expect("a direct commit");
        }
        for key in ["d1", "d2", "d3"] {
            rig.adapters.intake().push(&source(), arrival_keyed(key));
        }
        let acked = Arc::new(Mutex::new(Vec::new()));
        let (watched, seen_acks) = (Arc::clone(&rig.adapters), Arc::clone(&acked));
        rig.engine.watch(move |_, call, _| {
            if call.method == Method::Ack {
                hold(&seen_acks, "acked").push(watched.intake().acked(&source()));
            }
        });
        let store = &rig.a.record_store;
        assert_eq!(store.max_version(), raw.record_store.max_version());
        assert_eq!(store.now(), Ok(Timestamp::from_millis(70)));
        let row = store.get(&Key::Task(task.id));
        assert_eq!(row, raw.record_store.get(&Key::Task(task.id)));
        assert_eq!(row.expect("a read").map(|row| row.version()), Some(2));
        let rows = store.scan(RecordKind::Task);
        assert_eq!(rows, raw.record_store.scan(RecordKind::Task));
        assert_eq!(rows.expect("a scan").len(), 1);
        let hash = rig.a.blob_store.put(compartment(), b"blob").expect("a put");
        assert_eq!(
            raw.blob_store.get(compartment(), &hash),
            Ok(Some(b"blob".to_vec()))
        );
        let got = rig.a.blob_store.get(compartment(), &hash);
        assert_eq!(got, Ok(Some(b"blob".to_vec())));
        rig.adapters.intake().fail_next_reads(&source(), 1);
        let armed = rig.a.intake.read(&source(), Position::START, 4);
        assert_eq!(
            failed(armed),
            Some(PortErrorKind::Unavailable),
            "the armed read"
        );
        let first = rig.a.intake.read(&source(), Position::START, 1);
        assert_eq!(first, raw.intake.read(&source(), Position::START, 1));
        let first = first.expect("a read");
        assert_eq!(
            (first.arrivals(), first.position()),
            (&[arrival()][..], one())
        );
        let second = rig.a.intake.read(&source(), one(), 1);
        assert_eq!(second, raw.intake.read(&source(), one(), 1));
        let second = second.expect("a read");
        let expected = [arrival_keyed("d2")];
        assert_eq!(
            (second.arrivals(), second.position()),
            (&expected[..], position(2))
        );
        assert_eq!(rig.a.intake.ack(&source(), one()), Ok(()));
        assert_eq!(rig.adapters.intake().acked(&source()), one());
        assert_eq!(
            *hold(&acked, "acked"),
            [one()],
            "`after` sees the moved position"
        );
        let receipt = rig.a.destination.deliver(&operation, b"held");
        let receipt = receipt.expect("a delivery");
        assert_eq!(
            raw.destination.lookup(&operation),
            Ok(Some(receipt.clone()))
        );
        let looked = rig.a.destination.lookup(&operation);
        assert_eq!(looked, Ok(Some(receipt)), "the lookup finds the held write");
        assert_eq!(held(&rig.adapters, &operation), [b"held".to_vec()]);
        let twin = InMemoryPorts::new(5).ports().entropy;
        let draws = [rig.a.entropy.next_u128(), rig.a.entropy.next_u128()];
        let expected = [twin.next_u128(), twin.next_u128()];
        assert_eq!(
            draws, expected,
            "the wrapped stream is the adapter's stream"
        );
        let unavailable = Outcome::Failed(PortErrorKind::Unavailable);
        let expected = [
            before_after(A, &plain(Method::Now), Outcome::Done),
            before_after(A, &plain(Method::Get), Outcome::Done),
            before_after(A, &plain(Method::Scan), Outcome::Done),
            before_after(A, &plain(Method::BlobPut), Outcome::Done),
            before_after(A, &plain(Method::BlobGet), Outcome::Done),
            before_after(A, &source_call(Method::Read), unavailable),
            before_after(A, &source_call(Method::Read), Outcome::Done),
            before_after(A, &source_call(Method::Read), Outcome::Done),
            before_after(A, &source_call(Method::Ack), Outcome::Done),
            before_after(
                A,
                &operation_call(Method::Deliver, &operation),
                Outcome::Done,
            ),
            before_after(
                A,
                &operation_call(Method::Lookup, &operation),
                Outcome::Done,
            ),
        ]
        .concat();
        assert_eq!(
            rig.engine.seen(),
            expected,
            "entropy draws reach no engine call"
        );
    }

    #[test]
    fn last_answers_as_the_adapter_and_reaches_no_engine_call() {
        let rig = rig();
        rig.adapters.intake().push(&source(), arrival());
        assert_eq!(rig.a.intake.last(&source()), Ok(one()));
        assert_eq!(
            rig.engine.seen(),
            Vec::<Seen>::new(),
            "`last` reaches no engine call"
        );
    }

    #[test]
    fn the_wrapped_ports_pass_the_port_conformance_suites() {
        let rig = rig();
        record_store::conformance(rig.a.record_store.as_ref(), rig.b.record_store.as_ref(), 1);
        blob_store::conformance(rig.a.blob_store.as_ref(), 1);
        clock::conformance(rig.a.clock.as_ref());
        let twin = InMemoryPorts::new(5).ports().entropy;
        entropy::conformance(rig.a.entropy.as_ref(), Some(twin.as_ref()));
        let push = |source: &SourceId, arrival: Arrival| {
            rig.adapters.intake().push(source, arrival);
        };
        intake::conformance(rig.a.intake.as_ref(), &push, 1);
        let observe = |id: OperationId| -> Vec<Vec<u8>> {
            let writes = rig.adapters.destination().writes(&to());
            let writes = writes.iter().filter(|write| write.operation_id() == id);
            writes.map(|write| write.payload().to_vec()).collect()
        };
        let payloads: [&[u8]; 2] = [b"first", b"second"];
        destination::conformance(rig.a.destination.as_ref(), &to(), payloads, &observe, 1);
        shared_destination(&payloads);
        let halted = Arc::new(rig.adapters.worker());
        halted.record_store().kill_after(0);
        let (stopped, gate_c) = slot_ports(SlotId(2), halted, rig.engine.clone());
        record_store::conformance_indexed(
            rig.a.record_store.as_ref(),
            rig.b.record_store.as_ref(),
            stopped.record_store.as_ref(),
            2,
        );
        assert!(!gate_c.is_dead(), "the stopped handle's slot stays live");
        assert!(
            !rig.gate.is_dead() && !rig.gate_b.is_dead(),
            "both slots stay live"
        );
        assert_eq!(rig.engine.unused(), []);
    }

    /// An engine that grants `Proceed` and takes no lock, for a suite that calls the wrappers from threads.
    struct Passing;

    impl super::Engine for Passing {
        fn before(&self, _: SlotId, _: &Call) -> Grant {
            Grant::Proceed
        }

        fn after(&self, _: SlotId, _: &Call, _: &Outcome) {}

        fn start(&self, _: SlotId, _: &Verb, _: Option<&Lease>) {}

        fn end(&self, _: SlotId, _: &Verb, _: Option<&Probe>) {}

        fn local(&self, _: SlotId) -> bool {
            true
        }
    }

    /// An engine whose `local` refuses every clock and entropy call, as the run's engine does past its bound or
    /// after its first failure.
    struct Refusing;

    impl super::Engine for Refusing {
        fn before(&self, _: SlotId, _: &Call) -> Grant {
            Grant::Proceed
        }

        fn after(&self, _: SlotId, _: &Call, _: &Outcome) {}

        fn start(&self, _: SlotId, _: &Verb, _: Option<&Lease>) {}

        fn end(&self, _: SlotId, _: &Verb, _: Option<&Probe>) {}

        fn local(&self, _: SlotId) -> bool {
            false
        }
    }

    #[test]
    fn a_refused_clock_or_entropy_call_panics_with_a_text_that_names_both_causes() {
        let (ports, _) = slot_ports(A, Arc::new(InMemoryPorts::new(5)), Arc::new(Refusing));
        let clock = catch_unwind(AssertUnwindSafe(|| ports.clock.now()));
        let entropy = catch_unwind(AssertUnwindSafe(|| ports.entropy.next_u128()));
        for payload in [clock.map(|_| ()), entropy.map(|_| ())] {
            let payload = payload.expect_err("the refused call panics ahead of its adapter");
            assert_eq!(payload.downcast_ref::<&str>(), Some(&LOCAL_BOUND_PANIC));
        }
        assert_ne!(LOCAL_BOUND_PANIC, DEAD_SLOT_PANIC);
        assert!(
            LOCAL_BOUND_PANIC.contains("bound") && LOCAL_BOUND_PANIC.contains("first failure"),
            "the text names both causes: {LOCAL_BOUND_PANIC}"
        );
    }

    #[derive(Default)]
    struct Queried(AtomicUsize);

    impl RecordStore for Queried {
        fn max_version(&self) -> u64 {
            self.0.fetch_add(1, Ordering::Relaxed);
            7
        }
        fn now(&self) -> Result<Timestamp, PortError> {
            unreachable!("the case asks for the version bound alone")
        }
        fn get(&self, _: &Key) -> Result<Option<Versioned>, PortError> {
            unreachable!("the case asks for the version bound alone")
        }
        fn scan(&self, _: RecordKind) -> Result<Vec<Versioned>, PortError> {
            unreachable!("the case asks for the version bound alone")
        }
        fn event_by_delivery(&self, _: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            unreachable!("the case asks for the version bound alone")
        }
        fn pending_event_summary(&self, _: &SourceId) -> Result<PendingSummary, PortError> {
            unreachable!("the case asks for the version bound alone")
        }
        fn pending_events_by_correlation(
            &self,
            _: CorrelationId,
            _: Option<EventId>,
            _: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            unreachable!("the case asks for the version bound alone")
        }
        fn open_waits_of_task(
            &self,
            _: TaskId,
            _: Option<CorrelationId>,
            _: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            unreachable!("the case asks for the version bound alone")
        }
        fn records_with(
            &self,
            _: &IndexEntry,
            _: Option<&Key>,
            _: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            unreachable!("the case asks for the version bound alone")
        }
        fn records_due(
            &self,
            _: DueIndex,
            _: Timestamp,
            _: Option<&(Timestamp, Key)>,
            _: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            unreachable!("the case asks for the version bound alone")
        }
        fn commit(&self, _: Transaction) -> Result<(), CommitError> {
            unreachable!("the case asks for the version bound alone")
        }
    }

    #[test]
    fn a_version_query_asks_the_engine_ahead_of_its_adapter() {
        let engines: [(Arc<dyn Engine>, bool); 2] =
            [(Arc::new(Passing), true), (Arc::new(Refusing), false)];
        for (engine, admitted) in engines {
            let adapter = Arc::new(Queried::default());
            let gate = Arc::new(Gate {
                slot: A,
                engine,
                dead: AtomicBool::new(false),
                dead_calls: AtomicU64::new(0),
                no_cause: false,
            });
            let inner: Arc<dyn RecordStore> = adapter.clone();
            let store = wrapped(&gate, inner);
            let answer = catch_unwind(AssertUnwindSafe(|| store.max_version()));
            let reached = adapter.0.load(Ordering::Relaxed);
            if admitted {
                assert_eq!((answer.ok(), reached), (Some(7), 1));
            } else {
                let payload = answer.expect_err("the refused query panics");
                assert_eq!(payload.downcast_ref::<&str>(), Some(&LOCAL_BOUND_PANIC));
                assert_eq!(reached, 0, "the refused query reaches no adapter");
            }
        }
    }

    fn traced(draw: u128, cause: Cause, inputs: Vec<Key>) -> TraceEntry {
        let id = TraceId::mint(at(), draw).expect("a time inside the id range");
        let run = RunId::mint(at(), 1).expect("a time inside the id range");
        let kind = TraceKind::new("send").expect("a valid kind label");
        let payload = PayloadRef::Stored(ContentHash::of(&[]));
        let (cost, place) = (Cost::from_billionths(0), compartment());
        let owner = task(2).id;
        let mut entry = TraceEntry::new(id, owner, run, kind, payload, cost, scope(), place, at());
        (entry.cause, entry.inputs) = (cause, inputs);
        entry
    }

    /// `uncaused` returns the guards and the puts of its transaction in their order, each put with its
    /// expectation, and sets the cause of each trace entry to `Cause::Unrecorded`. A store wrapper whose gate
    /// holds `no_cause` stores an entry with that cause, and a wrapper of `slot_ports` stores the entry's own.
    #[test]
    fn the_planted_store_wrapper_rewrites_the_cause_of_each_trace_entry_and_nothing_else() {
        let completed = Some(tod_core::records::Outcome::Completed);
        let held = task(2);
        let sent = operation(2, b"x");
        let event = EventId::mint(at(), 9).expect("a time inside the id range");
        let mut first = traced(1, Cause::By(Key::Event(event)), Vec::new());
        first.outcome.clone_from(&completed);
        let by_first = Cause::By(Key::TraceEntry(first.id));
        let mut receipt = traced(2, by_first, vec![Key::Operation(sent.id)]);
        receipt.outcome.clone_from(&completed);
        let legacy = traced(3, Cause::Legacy, Vec::new());
        let built = |entries: [&TraceEntry; 3]| {
            let [first, receipt, legacy] = entries.map(|entry| Record::TraceEntry(entry.clone()));
            Transaction::new()
                .fence(held.id, held.fencing_token)
                .check(Key::Scope(scope()), Expect::Absent)
                .check(Key::Operation(sent.id), Expect::Version(4))
                .put(first, Expect::Absent)
                .put(Record::Operation(sent.clone()), Expect::Version(4))
                .put(receipt, Expect::Absent)
                .put(Record::Task(held.clone()), Expect::Version(7))
                .put(legacy, Expect::Version(1))
        };
        let unrecorded = |entry: &TraceEntry| {
            let mut entry = entry.clone();
            entry.cause = Cause::Unrecorded;
            entry
        };
        let given = built([&first, &receipt, &legacy]);
        let entries = [&first, &receipt, &legacy].map(unrecorded);
        let planted = built(entries.each_ref());
        assert_ne!(given, planted);
        let outcomes = |transaction: &Transaction| -> Vec<_> {
            let puts = transaction.puts().iter();
            let entries = puts.filter_map(|put| match put.record() {
                Record::TraceEntry(entry) => Some(entry.outcome.clone()),
                _ => None,
            });
            entries.collect()
        };
        let kept = vec![completed.clone(), completed, None];
        assert_eq!(outcomes(&given), kept);
        assert_eq!(outcomes(&uncaused(&given)), kept, "each entry's outcome");
        assert_eq!(uncaused(&given), planted);
        assert_eq!(uncaused(&planted), planted);
        for (no_cause, cause) in [(true, Cause::Unrecorded), (false, first.cause.clone())] {
            let adapters = Arc::new(InMemoryPorts::new(5));
            let (ports, _) = wired(A, Arc::clone(&adapters), Arc::new(Passing), no_cause);
            let put = Transaction::new().put(Record::TraceEntry(first.clone()), Expect::Absent);
            assert_eq!(
                ports.record_store.commit(put),
                Ok(()),
                "no_cause {no_cause}"
            );
            let row = adapters.record_store().get(&Key::TraceEntry(first.id));
            let stored = row
                .expect("the adapter answers")
                .map(Versioned::into_record);
            let mut expected = first.clone();
            expected.cause = cause;
            let expected = Some(Record::TraceEntry(expected));
            assert_eq!(stored, expected, "no_cause {no_cause}");
        }
    }

    /// The shared destination suite races two threads on each handle, which the scripted engine's locks
    /// refuse. The rig's two handles of one destination, wired as `rig` wires them, run it under `Passing`.
    fn shared_destination(payloads: &[&[u8]; 2]) {
        let first = InMemoryPorts::new(5);
        let peer = Arc::new(first.worker());
        let adapters = Arc::new(first);
        let (a, _) = slot_ports(A, Arc::clone(&adapters), Arc::new(Passing));
        let (b, _) = slot_ports(B, peer, Arc::new(Passing));
        let observe = |id: OperationId| -> Vec<Vec<u8>> {
            let writes = adapters.destination().writes(&to());
            let writes = writes.iter().filter(|write| write.operation_id() == id);
            writes.map(|write| write.payload().to_vec()).collect()
        };
        let (a, b) = (a.destination.as_ref(), b.destination.as_ref());
        destination::conformance_shared(a, b, &to(), *payloads, &observe, 3);
    }

    const NONE: [(SlotId, u32); 0] = [];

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
        assert_eq!(rig.engine.unused(), NONE);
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
        let (first, second, guarded) = (task(2), task(4), task(6));
        let both = || {
            Transaction::new()
                .check(Key::Task(guarded.id), Expect::Absent)
                .put(Record::Task(first.clone()), Expect::Absent)
                .put(Record::Task(second.clone()), Expect::Absent)
        };
        let rows = [
            Some(Record::Task(first.clone())),
            Some(Record::Task(second.clone())),
        ];
        let invoked = Arc::new(Mutex::new(Vec::new()));
        let (watched, tasks, expected_rows, calls) = (
            Arc::clone(&rig.adapters),
            [first.clone(), second.clone()],
            rows.clone(),
            Arc::clone(&invoked),
        );
        rig.engine.watch(move |slot, call, outcome| {
            hold(&calls, "invoked").push((slot, call.clone(), outcome.clone()));
            let seen = tasks.each_ref().map(|task| stored(&watched, task));
            assert_eq!(seen, expected_rows, "`after` sees both applied rows");
        });
        let call = Call {
            keys: Keys::Puts(vec![Key::Task(first.id), Key::Task(second.id)]),
            checks: vec![(Key::Task(guarded.id), Expect::Absent)],
            tasks: vec![task_put(&first), task_put(&second)],
            ..plain(Method::Commit)
        };
        rig.engine.grant(A, 0, Grant::ApplyAndFail);
        rig.engine.grant(A, 1, Grant::ApplyAndFail);
        assert_eq!(
            rig.a.record_store.commit(both()),
            Err(CommitError::Unavailable)
        );
        assert_eq!(
            *hold(&invoked, "invoked"),
            [(A, call.clone(), Outcome::Done)],
            "the watcher ran once after the applied commit"
        );
        assert_eq!(
            [first.clone(), second.clone()].map(|task| stored(&rig.adapters, &task)),
            rows
        );
        let refused = rig.a.record_store.commit(both());
        let conflict = CommitError::Conflict(Key::Task(first.id));
        assert_eq!(
            refused,
            Err(conflict.clone()),
            "a refused commit returns its true result"
        );
        assert_eq!(
            *hold(&invoked, "invoked"),
            [
                (A, call.clone(), Outcome::Done),
                (A, call.clone(), Outcome::Refused(conflict.clone())),
            ],
            "the watcher ran once after the refused commit"
        );
        let expected = [
            before_after(A, &call, Outcome::Done),
            before_after(A, &call, Outcome::Refused(conflict)),
        ]
        .concat();
        assert_eq!(
            rig.engine.seen(),
            expected,
            "the guard's key stays out of the call"
        );
        assert_eq!(
            rig.engine.unused(),
            NONE,
            "the second grant met the second commit"
        );
    }

    #[test]
    fn the_deliver_grants_drop_the_request_or_lose_the_answer() {
        for (grant, writes) in [(Grant::FailBefore, 0), (Grant::ApplyAndFail, 1)] {
            let rig = rig();
            let operation = operation(3, b"body");
            let invoked = Arc::new(Mutex::new(Vec::new()));
            let (watched, theirs, calls) = (
                Arc::clone(&rig.adapters),
                operation.clone(),
                Arc::clone(&invoked),
            );
            rig.engine.watch(move |slot, call, outcome| {
                hold(&calls, "invoked").push((slot, call.clone(), outcome.clone()));
                assert_eq!(sent(&watched), [theirs.id], "{grant:?}: inside `after`");
                assert_eq!(
                    held(&watched, &theirs).len(),
                    writes,
                    "{grant:?}: inside `after`"
                );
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
            assert_eq!(
                *hold(&invoked, "invoked"),
                [(A, call.clone(), outcome.clone())],
                "{grant:?}: the watcher ran once after the granted delivery"
            );
            assert_eq!(
                rig.engine.seen(),
                before_after(A, &call, outcome),
                "{grant:?}"
            );
        }
    }

    #[test]
    fn a_nested_deliver_leaves_the_armed_control_for_the_outer_call() {
        for (grant, writes) in [(Grant::FailBefore, 0), (Grant::ApplyAndFail, 1)] {
            let rig = rig();
            let (outer, inner) = (operation(3, b"outer"), operation(4, b"inner"));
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
            let (outer_call, inner_call) = (
                operation_call(Method::Deliver, &outer),
                operation_call(Method::Deliver, &inner),
            );
            let expected = vec![
                Seen::Before(A, outer_call.clone()),
                Seen::Before(B, inner_call.clone()),
                Seen::After(B, inner_call, Outcome::Done),
                Seen::After(
                    A,
                    outer_call,
                    Outcome::Failed(PortErrorKind::OutcomeUnknown),
                ),
            ];
            assert_eq!(rig.engine.seen(), expected, "{grant:?}");
            assert_eq!(rig.engine.unused(), NONE, "{grant:?}");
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
        assert_eq!(
            rig.b.record_store.commit(put(&task)),
            Ok(()),
            "the peer slot stays live"
        );
        assert!(!rig.gate_b.is_dead());
        assert_eq!(
            stored(&rig.adapters, &task),
            Some(Record::Task(task.clone()))
        );
        let dead = rig.a.record_store.get(&Key::Task(task.id));
        assert_eq!(failed(dead), Some(PortErrorKind::Unavailable));
        let expected = [
            vec![Seen::Before(A, commit_call(&task))],
            before_after(B, &commit_call(&task), Outcome::Done).to_vec(),
        ]
        .concat();
        assert_eq!(
            rig.engine.seen(),
            expected,
            "the dead read reached no engine call"
        );

        let rig = self::rig();
        let operation = operation(3, b"body");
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
        let (task, operation) = (task(2), operation(3, b"body"));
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
        let twin = InMemoryPorts::new(5).ports().entropy;
        assert_eq!(
            rig.a.entropy.next_u128(),
            twin.next_u128(),
            "the stream still draws the adapter's values"
        );
        for _ in made..64 {
            assert_eq!(failed(store.now()), unavailable);
        }
        let past = catch_unwind(AssertUnwindSafe(|| store.now()));
        let payload = past.expect_err("the 65th dead call panics");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&DEAD_SLOT_PANIC));
        assert_eq!(rig.engine.seen(), seen, "no dead call reached the engine");
    }

    #[test]
    fn the_trace_s_run_wide_slot_number_is_refused_as_a_slot() {
        let engine: Arc<Scripted> = Arc::new(Scripted::default());
        let adapters = Arc::new(InMemoryPorts::new(5));
        let refused = catch_unwind(AssertUnwindSafe(|| {
            let _ = slot_ports(SlotId(u16::MAX), Arc::clone(&adapters), engine.clone());
        }));
        assert!(
            refused.is_err(),
            "slot u16::MAX is the trace's run-wide mark"
        );
        let (_, gate) = slot_ports(SlotId(u16::MAX - 1), adapters, engine);
        assert!(!gate.is_dead(), "the slot below it is a slot");
    }

    #[test]
    fn building_a_slots_ports_takes_no_worker_of_the_family() {
        let family = Arc::new(InMemoryPorts::new(5));
        let engine: Arc<Scripted> = Arc::new(Scripted::default());
        let (_ports, gate) = slot_ports(A, Arc::clone(&family), engine);
        assert!(!gate.is_dead());
        let twin = InMemoryPorts::new(5);
        let next = family.worker().ports().entropy;
        let expected = twin.worker().ports().entropy;
        assert_eq!(
            next.next_u128(),
            expected.next_u128(),
            "the family's next worker draws the first worker's stream"
        );
    }

    #[test]
    fn the_scripted_engine_refuses_a_second_script_at_one_place() {
        let rig = rig();
        rig.engine.grant(A, 0, Grant::FailBefore);
        rig.engine.nest(A, 0, || {});
        rig.engine.watch(|_, _, _| {});
        let grant = catch_unwind(AssertUnwindSafe(|| rig.engine.grant(A, 0, Grant::Crash)));
        assert!(grant.is_err(), "a second grant at (A, 0)");
        let step = catch_unwind(AssertUnwindSafe(|| rig.engine.nest(A, 0, || {})));
        assert!(step.is_err(), "a second step at (A, 0)");
        let watch = catch_unwind(AssertUnwindSafe(|| rig.engine.watch(|_, _, _| {})));
        assert!(watch.is_err(), "a second watch");
        let read = rig.a.record_store.get(&Key::Task(task(2).id));
        assert_eq!(
            failed(read),
            Some(PortErrorKind::Unavailable),
            "the first grant stands"
        );
    }

    #[test]
    fn the_scripted_engine_drops_a_refused_script_with_its_lock_released() {
        let rig = rig();
        let (ran, first) = mpsc::channel();
        rig.engine.nest(A, 0, move || {
            ran.send(()).expect("the case waits for the first step");
        });
        let (listed, lists) = mpsc::channel();
        let engine = Arc::clone(&rig.engine);
        // The capture's `Drop` takes the steps lock, so a refusal that drops it under that lock panics inside a
        // panic and aborts the test process.
        let listing = OnDrop::new(move || {
            let _ = listed.send(engine.unused());
        });
        let refused = catch_unwind(AssertUnwindSafe(|| {
            rig.engine.nest(A, 0, move || drop(listing));
        }));
        let payload = refused.expect_err("a second step at (A, 0) panics");
        assert_eq!(
            message(&*payload),
            "a step already stands at (SlotId(0), 0)"
        );
        assert_eq!(
            lists.try_recv(),
            Ok(vec![(A, 0)]),
            "the capture sees the first step"
        );
        let _ = rig.a.record_store.now();
        assert!(first.try_recv().is_ok(), "the first step runs at (A, 0)");
        assert_eq!(rig.engine.unused(), NONE, "no script stays unreached");
    }

    /// `peer_probe` builds a capture whose `Drop` calls B's store wrapper.
    fn peer_probe(rig: &Rig) -> OnDrop {
        let b = rig.b.clone();
        OnDrop::new(move || {
            let _ = b.record_store.get(&Key::Task(task(2).id));
        })
    }

    /// `peer_untouched` asserts that no call reached B's engine methods and that B's slot is live.
    fn peer_untouched(rig: &Rig) {
        let peer = rig
            .engine
            .seen()
            .iter()
            .any(|seen| matches!(seen, Seen::Before(B, _)));
        assert!(!peer, "the peer's call records nothing");
        assert!(!rig.gate_b.is_dead(), "the peer's slot stays live");
    }

    #[test]
    fn a_released_watcher_drops_its_captures_under_the_active_guard() {
        let rig = rig();
        let engine = Arc::downgrade(&rig.engine);
        rig.engine.grant(B, 0, Grant::FailBefore);
        let probe = peer_probe(&rig);
        rig.engine.watch(move |_, _, _| {
            let _held = &probe;
            engine
                .upgrade()
                .expect("the rig holds the engine")
                .release();
        });
        let entered = catch_unwind(AssertUnwindSafe(|| {
            let _ = rig.a.record_store.get(&Key::Task(task(2).id));
        }));
        let payload = entered.expect_err("the capture's wrapper call panics");
        let text = message(&*payload);
        assert!(
            text.contains("active watch"),
            "the panic names the guard: {text}"
        );
        assert_eq!(
            rig.engine.unused(),
            [(B, 0)],
            "the peer's grant stays queued"
        );
        peer_untouched(&rig);
        let read = rig.b.record_store.get(&Key::Task(task(2).id));
        assert_eq!(
            failed(read),
            Some(PortErrorKind::Unavailable),
            "B's first call takes the grant at (B, 0)"
        );
        assert_eq!(rig.engine.unused(), NONE);
    }

    #[test]
    fn a_watcher_that_panics_after_its_release_keeps_its_own_panic() {
        let rig = rig();
        let engine = Arc::downgrade(&rig.engine);
        rig.engine.grant(B, 0, Grant::FailBefore);
        let probe = peer_probe(&rig);
        rig.engine.watch(move |_, _, _| {
            let _held = &probe;
            engine
                .upgrade()
                .expect("the rig holds the engine")
                .release();
            panic!("the watcher fails after its release");
        });
        let failed_call = catch_unwind(AssertUnwindSafe(|| {
            let _ = rig.a.record_store.get(&Key::Task(task(2).id));
        }));
        let payload = failed_call.expect_err("the watcher's panic reaches the caller");
        assert_eq!(message(&*payload), "the watcher fails after its release");
        assert_eq!(
            rig.engine.unused(),
            [(B, 0)],
            "the capture's call took nothing"
        );
        peer_untouched(&rig);
    }

    #[test]
    fn a_watcher_s_release_drops_each_step_on_its_own() {
        let rig = rig();
        let engine = Arc::downgrade(&rig.engine);
        let (dropped, drops) = mpsc::channel::<()>();
        for nth in [0, 1] {
            let (probe, dropped) = (peer_probe(&rig), dropped.clone());
            rig.engine.nest(B, nth, move || drop((probe, dropped)));
        }
        drop(dropped);
        rig.engine.watch(move |_, _, _| {
            engine
                .upgrade()
                .expect("the rig holds the engine")
                .release();
        });
        let released = catch_unwind(AssertUnwindSafe(|| {
            let _ = rig.a.record_store.get(&Key::Task(task(2).id));
        }));
        let payload = released.expect_err("the first capture's wrapper call panics");
        let text = message(&*payload);
        assert!(
            text.contains("active watch"),
            "the panic names the guard: {text}"
        );
        assert_eq!(
            drops.try_recv(),
            Err(mpsc::TryRecvError::Disconnected),
            "both steps dropped"
        );
        assert_eq!(rig.engine.unused(), NONE, "the release took both steps");
        peer_untouched(&rig);
    }

    /// `failing_payload` builds a capture whose `Drop` panics with a payload whose own `Drop` panics.
    fn failing_payload() -> OnDrop {
        OnDrop::new(|| {
            std::panic::panic_any(OnDrop::new(|| panic!("a later payload's drop fails")));
        })
    }

    #[test]
    fn a_release_keeps_the_first_panic_when_a_later_payload_fails_to_drop() {
        let rig = rig();
        let (dropped, drops) = mpsc::channel();
        let first = OnDrop::new(|| panic!("the first step's capture fails"));
        let last = OnDrop::new(move || {
            let _ = dropped.send(());
        });
        rig.engine.nest(A, 0, move || drop(first));
        let second = failing_payload();
        rig.engine.nest(A, 1, move || drop(second));
        rig.engine.nest(A, 2, move || drop(last));
        let released = catch_unwind(AssertUnwindSafe(|| rig.engine.release()));
        let payload = released.expect_err("the first capture's panic reaches the caller");
        assert_eq!(message(&*payload), "the first step's capture fails");
        assert_eq!(drops.try_recv(), Ok(()), "the third step drops");
        assert_eq!(rig.engine.unused(), NONE, "the release took every step");
    }

    #[test]
    fn a_released_watcher_keeps_its_panic_when_a_later_payload_fails_to_drop() {
        let rig = rig();
        let engine = Arc::downgrade(&rig.engine);
        let capture = failing_payload();
        rig.engine.watch(move |_, _, _| {
            let _held = &capture;
            engine
                .upgrade()
                .expect("the rig holds the engine")
                .release();
            panic!("the watcher fails after its release");
        });
        let failed_call = catch_unwind(AssertUnwindSafe(|| {
            let _ = rig.a.record_store.get(&Key::Task(task(2).id));
        }));
        let payload = failed_call.expect_err("the watcher's panic reaches the caller");
        assert_eq!(message(&*payload), "the watcher fails after its release");
        assert_eq!(rig.engine.unused(), NONE);
    }

    fn message(payload: &(dyn Any + Send)) -> String {
        payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| {
                payload
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_owned())
            })
            .unwrap_or_default()
    }

    #[test]
    fn a_watcher_releases_its_engine_and_the_call_ends() {
        let rig = rig();
        let engine = Arc::downgrade(&rig.engine);
        let (ran, runs) = mpsc::channel();
        rig.engine.nest(B, 0, || {});
        rig.engine.watch(move |_, _, _| {
            ran.send(()).expect("the test counts the watcher's runs");
            engine
                .upgrade()
                .expect("the rig holds the engine")
                .release();
        });
        let first = rig.a.record_store.get(&Key::Task(task(2).id));
        assert!(
            first.is_ok(),
            "the watched call ends with the adapter's answer"
        );
        let _ = rig.a.record_store.get(&Key::Task(task(3).id));
        assert_eq!(runs.try_iter().count(), 1, "the released watcher runs once");
        let afters = rig
            .engine
            .seen()
            .iter()
            .filter(|seen| matches!(seen, Seen::After(..)))
            .count();
        assert_eq!(afters, 2, "each call records its outcome once");
        assert_eq!(
            rig.engine.unused(),
            [],
            "the release dropped the queued step"
        );
    }

    #[test]
    fn a_watcher_entering_a_wrapper_panics_before_the_peer_call_counts() {
        let rig = rig();
        let b = rig.b.clone();
        rig.engine.grant(B, 0, Grant::FailBefore);
        rig.engine.watch(move |_, _, _| {
            let _ = b.record_store.get(&Key::Task(task(2).id));
        });
        let entered = catch_unwind(AssertUnwindSafe(|| {
            let _ = rig.a.record_store.get(&Key::Task(task(2).id));
        }));
        let payload = entered.expect_err("a watcher's wrapper call panics");
        let text = message(&*payload);
        assert!(
            text.contains("active watch"),
            "the panic names the guard: {text}"
        );
        assert_eq!(
            rig.engine.unused(),
            [(B, 0)],
            "the peer's grant stays queued"
        );
        let peer = rig
            .engine
            .seen()
            .iter()
            .any(|seen| matches!(seen, Seen::Before(B, _)));
        assert!(!peer, "the peer's call records nothing");
        rig.engine.release();
    }

    #[test]
    fn a_watcher_that_registers_a_second_watch_gets_the_duplicate_panic() {
        let rig = rig();
        let engine = Arc::downgrade(&rig.engine);
        let (ran, runs) = mpsc::channel();
        let (kept, offers) = mpsc::channel::<()>();
        rig.engine.watch(move |_, _, _| {
            ran.send(()).expect("the test counts the watcher's runs");
            let offered = kept.clone();
            let engine = engine.upgrade().expect("the rig holds the engine");
            engine.watch(move |_, _, _| {
                let _ = offered.send(());
            });
        });
        for draw in [2, 3] {
            let refused = catch_unwind(AssertUnwindSafe(|| {
                let _ = rig.a.record_store.get(&Key::Task(task(draw).id));
            }));
            let payload = refused.expect_err("a second watch panics");
            assert_eq!(message(&*payload), "a watch already stands");
        }
        assert_eq!(
            runs.try_iter().count(),
            2,
            "the first watch stays installed"
        );
        rig.engine.release();
        assert_eq!(
            offers.try_recv(),
            Err(mpsc::TryRecvError::Disconnected),
            "every refused watch was dropped and none ran"
        );
    }

    #[test]
    fn the_scripted_engine_lists_what_no_call_reached() {
        let rig = rig();
        rig.engine.grant(A, 0, Grant::Proceed);
        rig.engine.grant(A, 3, Grant::FailBefore);
        rig.engine.nest(B, 1, || {});
        let _ = rig.a.record_store.now();
        let _ = rig.b.record_store.now();
        assert_eq!(rig.engine.unused(), [(A, 3), (B, 1)]);
    }

    #[test]
    fn a_released_engine_drops_what_its_scripts_held() {
        let rig = rig();
        let (engine, peer) = (Arc::downgrade(&rig.engine), Arc::downgrade(&rig.peer));
        let (b, watched) = (rig.b.clone(), rig.b.clone());
        rig.engine.grant(A, 0, Grant::Crash);
        rig.engine.nest(A, 1, move || {
            let ports: Ports = b;
            let _ = ports.record_store.now();
        });
        rig.engine.watch(move |_, _, _| {
            let ports: &Ports = &watched;
            let _ = ports.record_store.now();
        });
        let _ = rig.a.record_store.now();
        assert!(rig.gate.is_dead(), "the step at (A, 1) stays unreached");
        rig.engine.release();
        drop(rig);
        assert!(engine.upgrade().is_none(), "nothing holds the engine");
        assert!(
            peer.upgrade().is_none(),
            "nothing holds the peer's adapters"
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
        let expected = vec![
            Seen::Before(A, plain(Method::Get)),
            Seen::Before(B, commit_call(&task)),
            Seen::After(B, commit_call(&task), Outcome::Done),
            Seen::After(A, plain(Method::Get), Outcome::Done),
        ];
        assert_eq!(rig.engine.seen(), expected);
        assert_eq!(rig.engine.unused(), NONE);
    }

    #[test]
    fn the_engine_records_the_marks() {
        let rig = rig();
        let task = task(3).id;
        let lease = Lease::new(task, FencingToken::new(1).expect("a token"), at());
        let dispatch = Verb::Dispatch(operation(3, b"body").id);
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
            Method::EventByDelivery => (Port::RecordStore, true, false),
            Method::PendingSummary => (Port::RecordStore, true, false),
            Method::PendingByCorrelation => (Port::RecordStore, true, false),
            Method::OpenWaitsOfTask => (Port::RecordStore, true, false),
            Method::RecordsWith => (Port::RecordStore, true, false),
            Method::RecordsDue => (Port::RecordStore, true, false),
            Method::Commit => (Port::RecordStore, true, true),
            Method::BlobPut => (Port::BlobStore, false, false),
            Method::BlobGet => (Port::BlobStore, false, false),
            Method::Read => (Port::Intake, true, false),
            Method::Ack => (Port::Intake, true, false),
            Method::Deliver => (Port::Destination, true, true),
            Method::Lookup => (Port::Destination, false, false),
            Method::Forward => (Port::ModelAccess, true, true),
        }
    }

    const METHODS: [Method; 17] = [
        Method::Now,
        Method::Get,
        Method::Scan,
        Method::EventByDelivery,
        Method::PendingSummary,
        Method::PendingByCorrelation,
        Method::OpenWaitsOfTask,
        Method::RecordsWith,
        Method::RecordsDue,
        Method::Commit,
        Method::BlobPut,
        Method::BlobGet,
        Method::Read,
        Method::Ack,
        Method::Deliver,
        Method::Lookup,
        Method::Forward,
    ];

    #[test]
    fn a_grant_that_the_table_rules_out_panics() {
        for method in METHODS {
            let (port, fail_before, apply_and_fail) = row(method);
            assert_eq!(method.port(), port, "{method:?}");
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
        let operation = operation(3, b"body");
        let call = operation_call(Method::Lookup, &operation);
        assert_eq!(
            call.port(),
            Port::Destination,
            "a call's port is its method's"
        );
        rig.engine.grant(A, 0, Grant::FailBefore);
        let refused = catch_unwind(AssertUnwindSafe(|| rig.a.destination.lookup(&operation)));
        let payload = refused.expect_err("a fail-before grant on a lookup panics");
        let text = payload.downcast_ref::<String>().map_or("", String::as_str);
        assert!(text.starts_with(ILLEGAL_GRANT), "{text}");
        assert_eq!(rig.engine.seen(), vec![Seen::Before(A, call)]);
    }

    fn delivery() -> DeliveryId {
        let key = DeliveryKey::new("d1").expect("a valid delivery key");
        DeliveryId::new(source(), key)
    }

    fn correlation() -> CorrelationId {
        CorrelationId::mint(at(), 9).expect("a time inside the id range")
    }

    /// `invoke` makes one call of `method` through `ports`, with the arguments that `invoked` and `untouched`
    /// read: `task(2)`, `operation(3, b"body")` and the blob `x`. It returns `None` for a successful call and
    /// `Some(kind)` for a `PortError` or a `CommitError::Unavailable`.
    ///
    /// # Panics
    ///
    /// On a commit that the store refused.
    fn invoke(ports: &Ports, method: Method) -> Option<PortErrorKind> {
        let (task, operation) = (task(2), operation(3, b"body"));
        let (store, limit) = (&ports.record_store, PageLimit::MAX);
        match method {
            Method::Now => failed(store.now()),
            Method::Get => failed(store.get(&Key::Task(task.id))),
            Method::Scan => failed(store.scan(RecordKind::Task)),
            Method::EventByDelivery => failed(store.event_by_delivery(&delivery())),
            Method::PendingSummary => failed(store.pending_event_summary(&source())),
            Method::PendingByCorrelation => {
                failed(store.pending_events_by_correlation(correlation(), None, limit))
            }
            Method::OpenWaitsOfTask => failed(store.open_waits_of_task(task.id, None, limit)),
            Method::RecordsWith => {
                failed(store.records_with(&IndexEntry::OperationTask(task.id), None, limit))
            }
            Method::RecordsDue => {
                failed(store.records_due(DueIndex::ClaimableFrom, at(), None, limit))
            }
            Method::Commit => match store.commit(put(&task)) {
                Ok(()) => None,
                Err(CommitError::Unavailable) => Some(PortErrorKind::Unavailable),
                Err(refusal) => panic!("the store refused the commit: {refusal}"),
            },
            Method::BlobPut => failed(ports.blob_store.put(compartment(), b"x")),
            Method::BlobGet => failed(ports.blob_store.get(compartment(), &ContentHash::of(b"x"))),
            Method::Read => failed(ports.intake.read(&source(), Position::START, 4)),
            Method::Ack => failed(ports.intake.ack(&source(), one())),
            Method::Deliver => failed(ports.destination.deliver(&operation, b"body")),
            Method::Lookup => failed(ports.destination.lookup(&operation)),
            Method::Forward => forwarded(ports),
        }
    }

    fn forward(ports: &Ports, id: CorrelationId) -> Result<ModelAnswer, ModelError> {
        let request = ProviderRequest {
            body: b"body",
            model: &ModelVersion::new("m").expect("a version"),
            max_output: 64,
        };
        ports.model_access.forward(id, &request)
    }

    /// `forwarded` returns `Unavailable` for a call that the wrapper kept from the adapter and `OutcomeUnknown` for a
    /// lost answer.
    fn forwarded(ports: &Ports) -> Option<PortErrorKind> {
        let id = CorrelationId::mint(at(), ports.entropy.next_u128()).expect("an id");
        let fault = forward(ports, id).err()?.fault();
        Some(match fault {
            ModelFault::Throttled => PortErrorKind::Unavailable,
            ModelFault::Unknown => PortErrorKind::OutcomeUnknown,
            fault => panic!("a fault of another class: {fault:?}"),
        })
    }

    #[test]
    fn a_forward_sent_and_answered_by_a_planted_error_is_refused_and_one_under_a_spent_id_is_not() {
        for grant in [Grant::Proceed, Grant::ApplyAndFail] {
            let rig = rig();
            rig.engine.grant(A, 0, grant);
            let planted = ModelError::new(ModelFault::Invalid, "planted");
            rig.adapters.model_access().fail_next(planted);
            let call = catch_unwind(AssertUnwindSafe(|| forward(&rig.a, correlation())));
            let payload = call.expect_err("the wrapper panics");
            let text = payload.downcast_ref::<String>().map_or("", String::as_str);
            assert!(text.starts_with(PLANTED_ANSWER), "{grant:?}: {text}");
            assert_eq!(rig.engine.sends(), [], "{grant:?}");
            let spent = forward(&rig.a, correlation()).map_err(|error| error.fault());
            assert_eq!(spent, Err(ModelFault::Invalid), "{grant:?}");
            assert_eq!(rig.engine.sends(), [], "{grant:?}");
        }
    }

    #[test]
    fn a_sent_forward_keeps_its_bill_and_an_apply_and_fail_grant_loses_its_answer() {
        let costs = [64, 32].map(|output| Cost::from_billionths(4 * 1_000 + output * 4_000));
        let unknown = Some(PortErrorKind::OutcomeUnknown);
        for (grant, fault) in [(Grant::Proceed, None), (Grant::ApplyAndFail, unknown)] {
            let rig = rig();
            rig.engine.grant(A, 0, grant);
            assert_eq!(forwarded(&rig.a), fault, "{grant:?}");
            let id = rig.adapters.model_access().forwards()[0].correlation;
            let sends = [(id, costs, fault.is_some())];
            assert_eq!(rig.engine.sends(), sends, "{grant:?}");
            let seen = before_after(A, &plain(Method::Forward), Outcome::Done);
            assert_eq!(rig.engine.seen(), seen, "{grant:?}");
        }
    }

    /// `invoked` predicts the `Call` the engine sees for `invoke`'s call of `method`.
    fn invoked(method: Method) -> Call {
        match method {
            Method::Now
            | Method::Get
            | Method::Scan
            | Method::EventByDelivery
            | Method::PendingSummary
            | Method::PendingByCorrelation
            | Method::OpenWaitsOfTask
            | Method::RecordsWith
            | Method::RecordsDue
            | Method::BlobPut
            | Method::BlobGet
            | Method::Forward => plain(method),
            Method::Commit => commit_call(&task(2)),
            Method::Read | Method::Ack => source_call(method),
            Method::Deliver | Method::Lookup => operation_call(method, &operation(3, b"body")),
        }
    }

    /// The armed failure lets `untouched` detect an earlier read of the intake adapter.
    fn armed_rig() -> Rig {
        let rig = rig();
        rig.adapters.intake().push(&source(), arrival());
        rig.adapters.intake().fail_next_reads(&source(), 1);
        rig
    }

    /// `untouched` compares slot A's adapters with the state `armed_rig` gave them, and consumes the armed read
    /// failure.
    fn untouched(rig: &Rig, why: &str) {
        let raw = rig.adapters.ports();
        assert_eq!(stored(&rig.adapters, &task(2)), None, "{why}: the commit");
        assert_eq!(rig.adapters.record_store().commits(), 0, "{why}");
        let acked = rig.adapters.intake().acked(&source());
        assert_eq!(acked, Position::START, "{why}: the ack");
        let forwards = rig.adapters.model_access().forwards();
        assert_eq!(forwards, [], "{why}: the forward");
        assert_eq!(rig.engine.sends(), [], "{why}: the forward");
        assert_eq!(sent(&rig.adapters), [], "{why}: the deliver");
        let blob = raw.blob_store.get(compartment(), &ContentHash::of(b"x"));
        assert_eq!(blob, Ok(None), "{why}: the blob put");
        let armed = raw.intake.read(&source(), Position::START, 4);
        let unavailable = Some(PortErrorKind::Unavailable);
        assert_eq!(failed(armed), unavailable, "{why}: the source read");
    }

    #[test]
    fn fail_before_ends_every_legal_method_but_deliver_at_before() {
        let mut failed_before = 0;
        for method in METHODS {
            let (_, legal, _) = row(method);
            if !legal || method == Method::Deliver {
                continue;
            }
            let rig = armed_rig();
            rig.engine.grant(A, 0, Grant::FailBefore);
            let unavailable = Some(PortErrorKind::Unavailable);
            assert_eq!(invoke(&rig.a, method), unavailable, "{method:?}");
            let seen = [Seen::Before(A, invoked(method))];
            assert_eq!(rig.engine.seen(), seen, "{method:?}: one `before`");
            assert!(!rig.gate.is_dead(), "{method:?}: the slot stays live");
            assert_eq!(rig.engine.unused(), NONE, "{method:?}");
            untouched(&rig, &format!("fail-before on {method:?}"));
            failed_before += 1;
        }
        assert_eq!(
            failed_before, 13,
            "the thirteen rows of the table's first column"
        );
    }

    #[test]
    fn a_crash_grant_on_any_method_reaches_no_adapter_and_every_later_call_is_dead() {
        for crashed in METHODS {
            let rig = armed_rig();
            rig.engine.grant(A, 0, Grant::Crash);
            let unavailable = Some(PortErrorKind::Unavailable);
            assert_eq!(invoke(&rig.a, crashed), unavailable, "{crashed:?}");
            assert!(rig.gate.is_dead(), "{crashed:?}");
            let seen = [Seen::Before(A, invoked(crashed))];
            assert_eq!(rig.engine.seen(), seen, "{crashed:?}");
            for method in METHODS {
                let dead = invoke(&rig.a, method);
                assert_eq!(dead, unavailable, "{method:?} after {crashed:?}");
            }
            assert_eq!(rig.engine.seen(), seen, "{crashed:?}: the dead calls");
            assert!(!rig.gate_b.is_dead(), "{crashed:?}: the peer slot");
            untouched(&rig, &format!("a crash on {crashed:?}"));
        }
    }

    #[test]
    fn every_grant_that_the_table_rules_out_panics_before_the_adapter() {
        let mut refused = 0;
        for method in METHODS {
            let (_, fail_before, apply_and_fail) = row(method);
            let grants = [
                (Grant::FailBefore, fail_before),
                (Grant::ApplyAndFail, apply_and_fail),
            ];
            for (grant, _) in grants.into_iter().filter(|(_, legal)| !legal) {
                let rig = armed_rig();
                rig.engine.grant(A, 0, grant);
                let call = catch_unwind(AssertUnwindSafe(|| invoke(&rig.a, method)));
                let payload = call.expect_err("the wrapper panics");
                let text = payload.downcast_ref::<String>().map_or("", String::as_str);
                let place = format!("{grant:?} on {method:?}");
                assert!(text.starts_with(ILLEGAL_GRANT), "{place}: {text}");
                let seen = [Seen::Before(A, invoked(method))];
                assert_eq!(rig.engine.seen(), seen, "{place}");
                assert!(!rig.gate.is_dead(), "{place}: the slot stays live");
                untouched(&rig, &place);
                refused += 1;
            }
        }
        assert_eq!(refused, 17, "3 fail-before rows and 14 apply-and-fail rows");
    }

    #[test]
    fn a_commit_reaches_the_store_once() {
        for grant in [Grant::Proceed, Grant::ApplyAndFail] {
            let rig = rig();
            let task = task(2);
            rig.adapters.record_store().kill_after(1);
            rig.engine.grant(A, 0, grant);
            let result = rig.a.record_store.commit(put(&task));
            let expected = match grant {
                Grant::ApplyAndFail => Err(CommitError::Unavailable),
                _ => Ok(()),
            };
            assert_eq!(result, expected, "{grant:?}");
            let row = Some(Record::Task(task.clone()));
            assert_eq!(stored(&rig.adapters, &task), row, "{grant:?}");
            let store = rig.adapters.record_store();
            assert_eq!(store.commits(), 1, "{grant:?}");
            assert!(!store.killed(), "{grant:?}: a second send meets the kill");
        }
    }

    #[test]
    fn a_refused_commit_returns_the_stores_answer_under_either_grant() {
        let (task, absent) = (task(2), task(8).id);
        let token = FencingToken::new(1).expect("a token");
        let second = FencingToken::new(2).expect("a token");
        let row = || Record::Task(task.clone());
        let fenced = || {
            Transaction::new()
                .fence(absent, token)
                .fence(task.id, second)
                .put(row(), Expect::Absent)
        };
        let invalid = || {
            let once = Transaction::new().put(row(), Expect::Absent);
            once.put(row(), Expect::Absent)
        };
        let fence_alone = Transaction::new().fence(absent, token);
        let key = Key::Task(task.id);
        let refusals = [
            (
                fenced(),
                vec![key.clone()],
                vec![(absent, token), (task.id, second)],
                CommitError::Fenced(absent),
            ),
            (
                invalid(),
                vec![key.clone(), key],
                vec![],
                CommitError::Invalid,
            ),
            (
                fence_alone,
                vec![],
                vec![(absent, token)],
                CommitError::Fenced(absent),
            ),
        ];
        for grant in [Grant::Proceed, Grant::ApplyAndFail] {
            for (transaction, puts, fences, refusal) in refusals.clone() {
                let rig = rig();
                rig.engine.grant(A, 0, grant);
                let call = Call {
                    tasks: puts.iter().map(|_| task_put(&task)).collect(),
                    keys: Keys::Puts(puts),
                    fences,
                    ..plain(Method::Commit)
                };
                let result = rig.a.record_store.commit(transaction);
                assert_eq!(result, Err(refusal.clone()), "{grant:?}");
                let seen = before_after(A, &call, Outcome::Refused(refusal));
                assert_eq!(rig.engine.seen(), seen, "{grant:?}");
                assert_eq!(stored(&rig.adapters, &task), None, "{grant:?}");
            }
            let rig = rig();
            rig.adapters.record_store().kill_after(0);
            rig.engine.grant(A, 0, grant);
            let result = rig.a.record_store.commit(put(&task));
            assert_eq!(result, Err(CommitError::Unavailable), "{grant:?}");
            let stopped = Outcome::Refused(CommitError::Unavailable);
            let seen = before_after(A, &commit_call(&task), stopped);
            assert_eq!(rig.engine.seen(), seen, "{grant:?}: the store's own answer");
            assert_eq!(stored(&rig.adapters, &task), None, "{grant:?}");
        }
    }

    #[test]
    fn a_commit_s_call_holds_its_checks_its_wait_puts_with_their_expectations_and_its_completions()
    {
        let (task, guarded) = (task(2), task(4));
        let token = FencingToken::new(1).expect("a token");
        let id = |draw| CorrelationId::mint(at(), draw).expect("a time inside the id range");
        let (completed, timed_out) = (id(6), id(7));
        let wait = |id, state| {
            let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
            let (scope, compartment) = (scope(), compartment());
            let mut wait = Wait::new(id, task.id, trigger, at(), rule, scope, compartment, at());
            wait.state = state;
            Record::Wait(wait)
        };
        let event = |draw, status, correlation, bound| {
            let id = EventId::mint(at(), draw).expect("a time inside the id range");
            let key = DeliveryKey::new(&format!("d{draw}")).expect("a valid delivery key");
            let delivery = DeliveryId::new(source(), key);
            let kind = EventKind::new("build").expect("a valid kind");
            let hash = ContentHash::of(b"e");
            let mut event = Event::new(id, delivery, kind, hash, scope(), compartment(), at());
            (event.status, event.correlation_id, event.task) = (status, correlation, bound);
            Record::Event(event)
        };
        let handled = EventStatus::Handled;
        let transaction = Transaction::new()
            .check(Key::Task(guarded.id), Expect::Version(3))
            .fence(task.id, token)
            .check(Key::Task(task.id), Expect::Absent)
            .put(wait(completed, WaitState::Completed), Expect::Absent)
            .put(
                event(1, handled, Some(completed), Some(task.id)),
                Expect::Version(2),
            )
            .put(
                event(2, EventStatus::Pending, Some(timed_out), Some(task.id)),
                Expect::Absent,
            )
            .put(event(3, handled, None, Some(task.id)), Expect::Absent)
            .put(event(4, handled, Some(timed_out), None), Expect::Absent)
            .put(wait(timed_out, WaitState::TimedOut), Expect::Version(5));
        let call = Call::commit(&transaction);
        let checks = vec![
            (Key::Task(guarded.id), Expect::Version(3)),
            (Key::Task(task.id), Expect::Absent),
        ];
        assert_eq!(call.checks, checks, "each check in the transaction's order");
        assert_eq!(call.fences, vec![(task.id, token)]);
        let proposed = |id, state, expect| WaitPut {
            id,
            task: task.id,
            compartment: compartment(),
            state,
            expect,
        };
        let waits = vec![
            proposed(completed, WaitState::Completed, Expect::Absent),
            proposed(timed_out, WaitState::TimedOut, Expect::Version(5)),
        ];
        assert_eq!(
            call.waits, waits,
            "each wait put in the transaction's order"
        );
        let consumed = Completion {
            event: EventId::mint(at(), 1).expect("a time inside the id range"),
            wait: completed,
            task: task.id,
            compartment: compartment(),
            expect: Expect::Version(2),
        };
        assert_eq!(
            call.completions,
            vec![consumed],
            "a completion is an event put as Handled under a correlation id and a task"
        );
        let plain = Call::commit(&put(&task));
        assert_eq!(
            (plain.checks, plain.waits, plain.completions),
            (Vec::new(), Vec::new(), Vec::new())
        );
    }

    #[test]
    fn a_commit_s_call_holds_each_operation_put_with_its_proposed_task_state_and_destination() {
        let (task, intended, mut sent) = (task(2), operation(3, b"a"), operation(4, b"b"));
        sent.state = OperationState::Dispatched;
        let transaction = Transaction::new()
            .put(Record::Operation(sent.clone()), Expect::Absent)
            .put(Record::Task(task.clone()), Expect::Absent)
            .put(Record::Operation(intended.clone()), Expect::Absent);
        let call = Call::commit(&transaction);
        let keys = vec![
            Key::Operation(sent.id),
            Key::Task(task.id),
            Key::Operation(intended.id),
        ];
        assert_eq!(call.keys, Keys::Puts(keys));
        assert_ne!(sent.task, intended.task, "each put names its own task");
        let proposed = |held: &Operation, state| OperationPut {
            id: held.id,
            task: held.task,
            compartment: compartment(),
            state,
            receipt: false,
            destination: to(),
            expect: Expect::Absent,
        };
        let proposed = vec![
            proposed(&sent, OperationState::Dispatched),
            proposed(&intended, OperationState::Intended),
        ];
        assert_eq!(call.operations, proposed, "in the transaction's order");
        assert_eq!(Call::commit(&put(&task)).operations, Vec::new());
        let rig = rig();
        assert_eq!(rig.a.record_store.commit(transaction), Ok(()));
        let seen = before_after(A, &call, Outcome::Done);
        assert_eq!(rig.engine.seen(), seen, "the wrapper passes the same call");
    }

    #[test]
    fn a_commit_s_call_holds_each_task_put_with_its_proposed_serves_and_compartment() {
        let finding = SubjectId::mint(at(), 6).expect("a time inside the id range");
        let elsewhere = ScopeId::mint(at(), 7).expect("a time inside the id range");
        let (first, mut second, intended) = (task(2), task(3), operation(4, b"a"));
        second.serves = Serves::Finding(finding);
        second.compartment = CompartmentId::of(elsewhere);
        let transaction = Transaction::new()
            .put(Record::Task(second.clone()), Expect::Version(4))
            .put(Record::Operation(intended.clone()), Expect::Absent)
            .put(Record::Task(first.clone()), Expect::Absent);
        let call = Call::commit(&transaction);
        let proposed = vec![
            TaskPut {
                id: second.id,
                serves: Serves::Finding(finding),
                compartment: CompartmentId::of(elsewhere),
            },
            TaskPut {
                id: first.id,
                serves: Serves::Goal,
                compartment: compartment(),
            },
        ];
        assert_eq!(call.tasks, proposed, "in the transaction's order");
        let alone = Transaction::new().put(Record::Operation(intended), Expect::Absent);
        assert_eq!(Call::commit(&alone).tasks, Vec::new());
        let rig = rig();
        let rows = Transaction::new()
            .put(Record::Task(second), Expect::Absent)
            .put(Record::Task(first), Expect::Absent);
        let call = Call::commit(&rows);
        assert_eq!(
            call.tasks, proposed,
            "a put's expectation stands outside the row"
        );
        assert_eq!(rig.a.record_store.commit(rows), Ok(()));
        let seen = before_after(A, &call, Outcome::Done);
        assert_eq!(rig.engine.seen(), seen, "the wrapper passes the same call");
    }

    #[test]
    fn a_commit_s_call_holds_each_proposed_wait_event_and_operation_with_its_own_compartment() {
        let within = |draw| {
            let scope = ScopeId::mint(at(), draw).expect("a time inside the id range");
            CompartmentId::of(scope)
        };
        let (waits, events, operations) = (within(7), within(8), within(9));
        let task = task(2);
        let id = CorrelationId::mint(at(), 6).expect("a time inside the id range");
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let wait = Wait::new(id, task.id, trigger, at(), rule, scope(), waits, at());
        let key = DeliveryKey::new("d1").expect("a valid delivery key");
        let kind = EventKind::new("build").expect("a valid kind");
        let mut event = Event::new(
            EventId::mint(at(), 1).expect("a time inside the id range"),
            DeliveryId::new(source(), key),
            kind,
            ContentHash::of(b"e"),
            scope(),
            events,
            at(),
        );
        event.status = EventStatus::Handled;
        (event.correlation_id, event.task) = (Some(id), Some(task.id));
        let mut intent = operation(3, b"a");
        intent.compartment = operations;
        let transaction = Transaction::new()
            .put(Record::Task(task), Expect::Absent)
            .put(Record::Wait(wait), Expect::Absent)
            .put(Record::Event(event), Expect::Absent)
            .put(Record::Operation(intent), Expect::Absent);
        let call = Call::commit(&transaction);
        let proposed = (
            call.waits.iter().map(|put| put.compartment).collect(),
            call.completions.iter().map(|put| put.compartment).collect(),
            call.operations.iter().map(|put| put.compartment).collect(),
        );
        assert_eq!(proposed, (vec![waits], vec![events], vec![operations]));
        let all = [compartment(), waits, events, operations];
        let distinct: std::collections::BTreeSet<_> = all.iter().collect();
        assert_eq!(distinct.len(), 4, "four compartments");
    }

    #[test]
    fn a_peer_slots_call_of_any_method_nests_inside_before_of_any_method() {
        for outer in METHODS {
            let rig = rig();
            rig.adapters.intake().push(&source(), arrival());
            let b = rig.b.clone();
            rig.engine.nest(A, 0, move || {
                for inner in METHODS {
                    let nested = invoke(&b, inner);
                    assert_eq!(nested, None, "{inner:?} inside {outer:?}");
                }
            });
            let own = task(4);
            let (result, call) = match outer {
                Method::Commit => {
                    let result = rig.a.record_store.commit(put(&own));
                    (
                        result.err().map(|error| error.to_string()),
                        commit_call(&own),
                    )
                }
                _ => {
                    let result = invoke(&rig.a, outer);
                    (result.map(|kind| kind.to_string()), invoked(outer))
                }
            };
            assert_eq!(result, None, "{outer:?} returns behind the nested calls");
            let nested = METHODS.map(|inner| before_after(B, &invoked(inner), Outcome::Done));
            let expected = [
                vec![Seen::Before(A, call.clone())],
                nested.concat(),
                vec![Seen::After(A, call, Outcome::Done)],
            ]
            .concat();
            assert_eq!(rig.engine.seen(), expected, "{outer:?}");
            assert_eq!(rig.engine.unused(), NONE, "{outer:?}");
        }
    }

    #[test]
    fn the_store_wrapper_reports_each_ok_key_and_page_read_once_and_no_failed_read_or_scan() {
        use super::{Asked, Reading};
        #[derive(Default)]
        struct Heard {
            failing: AtomicBool,
            readings: Mutex<Vec<(SlotId, Reading)>>,
        }
        impl Engine for Heard {
            fn before(&self, _: SlotId, _: &Call) -> Grant {
                if self.failing.load(Ordering::Relaxed) {
                    Grant::FailBefore
                } else {
                    Grant::Proceed
                }
            }
            fn after(&self, _: SlotId, _: &Call, _: &Outcome) {}
            fn start(&self, _: SlotId, _: &Verb, _: Option<&Lease>) {}
            fn end(&self, _: SlotId, _: &Verb, _: Option<&Probe>) {}
            fn local(&self, _: SlotId) -> bool {
                true
            }
            fn reading(&self, slot: SlotId, read: &dyn Fn() -> Reading) {
                hold(&self.readings, "readings").push((slot, read()));
            }
        }
        let engine = Arc::new(Heard::default());
        let adapters = Arc::new(InMemoryPorts::new(5));
        let (ports, _gate) = slot_ports(A, Arc::clone(&adapters), engine.clone());
        let (owner, absent) = (task(1), Key::Task(task(2).id));
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let (id, home) = (correlation(), compartment());
        let wait = Wait::new(id, owner.id, trigger, at(), rule, scope(), home, at());
        let rows = put(&owner).put(Record::Wait(wait), Expect::Absent);
        let raw = adapters.record_store();
        raw.commit(rows).expect("the rows are stored");
        let (store, limit) = (&ports.record_store, PageLimit::MAX);
        let (held, waiting) = (Key::Task(owner.id), Key::Wait(id));
        let entry = IndexEntry::WaitTask(owner.id);
        let reads = |answers: bool| {
            let answered = [
                store.get(&held).is_ok(),
                store.get(&absent).is_ok(),
                store.records_with(&entry, None, limit).is_ok(),
                store.open_waits_of_task(owner.id, Some(id), limit).is_ok(),
                store.pending_events_by_correlation(id, None, limit).is_ok(),
                store.scan(RecordKind::Task).is_ok(),
            ];
            assert_eq!(answered, [answers; 6]);
        };
        reads(true);
        engine.failing.store(true, Ordering::Relaxed);
        reads(false);
        let version = |key: &Key| {
            let row = raw.get(key).expect("the adapter answers");
            row.map(|row| row.version())
        };
        assert_eq!([version(&held), version(&absent)], [Some(1), None]);
        let read = |asked, keys: &[&Key]| {
            let rows = keys.iter().map(|&key| (key.clone(), version(key)));
            let rows = rows.collect();
            (A, Reading { asked, rows })
        };
        let expected = vec![
            read(Asked::Row, &[&held]),
            read(Asked::Row, &[&absent]),
            read(Asked::Page(entry.clone(), None), &[&waiting]),
            read(Asked::Open(owner.id, Some(id)), &[]),
            read(Asked::Pending(id, None), &[]),
        ];
        assert_eq!(*hold(&engine.readings, "readings"), expected);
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
