//! Tod's kernel: the verbs over the core's called ports.
//!
//! A verb reads what it needs through the record store, plans a transaction from those reads, and commits it.
//! `intake` commits each chunk separately and records read failures and arrival refusals on the source cursor,
//! `cancel_task` commits the task and then its waits in batches, `read` commits the facts its served record owes
//! the reader's task row before it returns the record, and `dispatch` commits its mark before the destination
//! call and the outcome after it; an error in one phase keeps the commits of the phases before it.
//! `commit_step` and `register_wait` recheck each wait
//! their first commit stored as `Open`. If the recheck read or settling commit fails, the call answers from
//! what the verb's first commit stored.
//! On `Conflict`, or where the rows a verb read changed under it, the verb plans that transaction again from fresh reads.
//! `ATTEMPTS` counts every plan of one transaction.
//! A failure the verb cannot store as an outcome ends it with an error.
//! `dispatch` stores a destination's refusal or unknown outcome and returns the stored state.
//! `docs/decisions/205-the-verbs-write-a-task-s-first-trace-entry-and-an-outcome-s.md` specifies the trace
//! entries of the causal path. `bind` writes the task's first trace entry in the commit that creates the task.
//! The commit that stores an operation's outcome writes the receipt or error trace entry. If the outcome commit
//! settles an open attempt, the same commit also writes the attempt's trace entry.
//! `intake` returns every chunk it knows was committed.
//!
//! `commit_step` and `register_wait` use the verb's lease to fence each recheck's settlement commit.
//! Lease loss aborts that commit.
//! A recheck commit that answers `Unavailable` may still have applied.
//! `next_work` lists a due `Open` wait with the settlement a host can offer to `settle_wait`.
//!
//! `cancel_task` visits the named task and its descendants in parent-first order through `IndexEntry::ChildOf`.

#![forbid(unsafe_code)]

use std::borrow::Borrow;
use std::fmt;

use tod_core::machines;
use tod_core::port_error::PortError;
use tod_core::ports::record_store::{
    CommitError, Expect, Guard, IndexEntry, PageLimit, Record, RecordKind, Transaction, Versioned,
};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Claim, Event, Key, Link, Note, Operation, Scope, SourceCursor, Spend, Task, Timestamp,
    TraceEntry, Wait, WorkerId,
};
use tod_core::trace::TraceError;

mod connectors;
mod context;
mod entries;
mod gate;
mod identity;
mod intake;
mod leases;
mod ledger;
mod model;
mod operator;
mod queue;
#[cfg(feature = "retrieval")]
mod retrieval;
mod router;
mod spend;
mod tasks;
mod tools;
mod trace;
mod worker;

pub use connectors::{Connectors, Consulted, HostRefusal, Kept, Need, Reading, Reuse};
pub use spend::CALL_BOUND_MS;
pub use worker::{
    EndCause, PassKind, RequestKind, RunLimits, TAKE_IN_MS, TakeIn, Turn, Worker, WorkerPass,
};

pub use intake::{FRESH_SHARE, INTAKE_CONNECTION, intake_connection};
pub use operator::{FleetStatus, SourceState, SourceStatus, StandingAlert};
#[cfg(feature = "retrieval")]
pub use retrieval::{
    EvidenceTurn, Gap, GapKind, GatherQuery, Gathered, Item, Reason, Retention, Retriever,
    evidence_turn,
};

/// Each transaction has its own planning budget. Within a plan, each completion lookup has a separate
/// budget of `ATTEMPTS` walks to confirm a later-page match. Exhausting either budget returns `KernelError::Contended`.
const ATTEMPTS: usize = 8;

#[derive(Debug)]
pub struct Kernel {
    ports: Ports,
    worker: WorkerId,
}

impl Kernel {
    #[must_use]
    pub const fn new(ports: Ports, worker: WorkerId) -> Self {
        Self { ports, worker }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum KernelError {
    NotBuilt,
    /// The sandbox refused the call, or would refuse its command.
    Refused,
    Denied(DenialKind),
    /// A finish whose task fails the named check stage.
    Unproven(CheckStage),
    LeaseLost,
    LeaseHeld,
    /// The store's scope row has a `paused_at` value.
    Paused,
    /// `claim` read a task whose `grants_since_step` is at least `RESTART_BOUND`.
    RestartBound,
    TaskCancelled,
    OutcomeUnknown,
    SourceUnreadable,
    /// A port or the record store failed the call. After a commit, the outcome of that commit is unknown. A
    /// compartment or destination mismatch on the path to `owner` also returns it, on each call that reaches
    /// the same check over the same rows. An operation id derives from its destination and its task's
    /// compartment. Planning a replacement of an `Intended` operation, through `request_effect` or a continuing
    /// or parking step, returns it after the `OutOfRange` check where exactly one of the request and the stored
    /// operation names `owner`.
    /// Planning a new or replacement intent to `owner` returns `Unavailable`, after the `OutOfRange` check of the
    /// intent's version room, if the task and its scope row have different compartments.
    Unavailable,
    /// The record a call names is absent from the store. Planning a new or replacement intent to `owner`,
    /// through `request_effect` or a continuing or parking step, also returns `NotFound` after the `OutOfRange`
    /// check of the intent's version room, with the key of the leased
    /// task's own scope where that scope's row is absent; planning an intent to another destination reads no
    /// scope row.
    NotFound(Key),
    /// A timeout asked to settle a wait whose deadline the store's clock has yet to reach.
    NotDue,
    /// The record's state machine rejects the requested transition, a step or a new wait or intent names a task
    /// that is not `Running`, a finish meets an open wait of its task, a step marks a completion handled while
    /// its wait is absent or `Open`, a `Continue` step marks an event handled and names no wait of its task
    /// and no effect, or a park names a new wait whose stored completion the step leaves unlisted.
    IllegalTransition,
    /// An event a step marks handled is not bound to the lease's task, an operation belongs to another task, a
    /// completion and its wait belong to different tasks, or a registration names another task's wait.
    WrongTask,
    /// A completion event lacks the wait's correlation id, or stands in a compartment other than the wait's.
    NotCorrelated,
    /// The blob store reports the payload an operation names as absent, or `payload_stands` reports the
    /// payload of a `Pending` event as absent or as bytes whose hash differs from `event.payload_hash`, or
    /// `get_within` reports a parked task's stored command `report.command` as `BoundedBlob::Absent`.
    PayloadMissing,
    /// A step's planned transaction exceeds `TRANSACTION_BOUND` while each check and put expectation in it, and
    /// each counted row of a finish, holds; a submitted commit exceeds `TRANSACTION_BOUND` or holds a body past
    /// `MAX_BODY_LEN`; or intake refused an arrival too large to store or to bind and stored that refusal on the
    /// source's cursor.
    TooLarge,
    /// The call exhausted its plan attempts. Conflicts, changed reads, and narrowing an intake prefix count.
    Contended,
    /// A time, fencing token, spend total, or required record version exceeds its representable range.
    /// For sends to `owner`, `dispatch` resolves state-only answers and admission before loading the payload,
    /// then checks versions.
    /// A new intent and a payload replacement each need four versions of the operation row within the store's
    /// `max_version`, counted from 0 for a new intent: one for the intent's put and three for a send. With
    /// fewer, `request_effect` and a continuing or parking step return `OutOfRange` before any payload put.
    /// `request_effect` alone returns the stored id when the task, scope, destination, and computed payload
    /// hash match such an `Intended` row; that answer reserves zero versions, and `dispatch` still requires its
    /// three.
    OutOfRange,
    NotLeased,
    Trace(TraceError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DenialKind {
    Read,
    Publish,
    /// A run's request to change a scope or a judge record.
    Oversight,
    Budget,
}

/// The stages a finishing `commit_step` judges from stored records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CheckStage {
    /// Each operation of the task, and the stored operation of each effect the finishing step names, loaded by
    /// its derived id, is `Confirmed` and stands in the task's compartment.
    Evidence,
    /// A task that serves the goal passes. For a task that serves a finding, the scope chain resolves, and each
    /// owner `judges` link to the finding whose compartment every scope of the chain can read holds exactly one
    /// blob.
    ProtectedCheck,
    /// After the visible checks pass, each owner `judges` link outside the task's read set must have a
    /// `Verified` result on its copy. A `Disputed` result on that copy fails this stage.
    UnseenRun,
}

impl fmt::Display for KernelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotBuilt => f.write_str("the verb is not built"),
            Self::Refused => {
                f.write_str("the sandbox refused the call or would refuse its command")
            }
            Self::Denied(DenialKind::Read) => f.write_str("read denied"),
            Self::Denied(DenialKind::Publish) => f.write_str("publish denied"),
            Self::Denied(DenialKind::Oversight) => f.write_str("the change needs the owner"),
            Self::Denied(DenialKind::Budget) => f.write_str("budget denied"),
            Self::Unproven(stage) => write!(f, "the finish fails the {stage:?} stage"),
            Self::LeaseLost => f.write_str("the lease is lost"),
            Self::LeaseHeld => f.write_str("another worker holds the lease"),
            Self::Paused => f.write_str("the store is paused"),
            Self::RestartBound => f.write_str("the task reached its restart bound"),
            Self::TaskCancelled => f.write_str("the task is cancelled"),
            Self::OutcomeUnknown => f.write_str("the outcome of the send is unknown"),
            Self::SourceUnreadable => f.write_str("the source's read failed"),
            Self::Unavailable => f.write_str("a port is unavailable"),
            Self::NotFound(key) => write!(f, "no record at {key:?}"),
            Self::NotDue => f.write_str("the wait's deadline is still ahead"),
            Self::IllegalTransition => f.write_str("the record's state refuses the move"),
            Self::WrongTask => f.write_str("the record is not bound to the call's task"),
            Self::NotCorrelated => f.write_str("the event lacks the wait's correlation id"),
            Self::PayloadMissing => f.write_str("the payload's bytes are missing"),
            Self::TooLarge => f.write_str(
                "the commit exceeds the transaction bound or a record's stored body exceeds its bound",
            ),
            Self::Contended => f.write_str("the records kept changing under the call"),
            Self::OutOfRange => {
                f.write_str("a time, token, spend amount or record version is out of range")
            }
            Self::NotLeased => f.write_str("no claim granted the lease"),
            Self::Trace(error) => write!(f, "the trace refused: {error}"),
        }
    }
}

impl std::error::Error for KernelError {}

/// `Fenced` reaches a verb only from a fenced commit, so it means the lease is lost.
fn commit_error(error: CommitError) -> KernelError {
    match error {
        CommitError::Fenced(_) => KernelError::LeaseLost,
        CommitError::Conflict(_) => KernelError::Contended,
        CommitError::Invalid => KernelError::TooLarge,
        _ => KernelError::Unavailable,
    }
}

impl<S> From<machines::Refused<S>> for KernelError {
    fn from(_: machines::Refused<S>) -> Self {
        Self::IllegalTransition
    }
}

/// A failed store read, blob call, intake acknowledgement, destination lookup or reading of the store's clock
/// returns `Unavailable`.
fn unavailable(_: PortError) -> KernelError {
    KernelError::Unavailable
}

/// `advances` enforces forward progress across page boundaries.
pub(crate) fn advances<T: Ord>(after: Option<&T>, next: &T) -> Result<(), KernelError> {
    match after {
        Some(after) if next <= after => Err(KernelError::Unavailable),
        _ => Ok(()),
    }
}

/// What one attempt of a verb decided: a result that needs no write, a transaction to commit first, or a
/// fresh attempt because the rows it read changed under it or, in `intake`, because the chunk's read narrows to
/// the arrivals ahead of a refused one.
enum Plan<T> {
    Done(T),
    Commit(Transaction, T),
    Retry,
}

/// A record type that the store returns as one variant of `Record`, under keys of `KIND`.
trait Stored: Sized {
    const KIND: RecordKind;
    fn from_record(record: Record) -> Option<Self>;
}

macro_rules! stored {
    ($($name:ident),+) => {$(
        impl Stored for $name {
            const KIND: RecordKind = RecordKind::$name;
            fn from_record(record: Record) -> Option<Self> {
                match record {
                    Record::$name(inner) => Some(inner),
                    _ => None,
                }
            }
        }
    )+};
}

stored!(
    Scope,
    Event,
    Task,
    Wait,
    Operation,
    SourceCursor,
    Link,
    Claim,
    Note,
    Spend,
    TraceEntry
);

/// A row of another variant under a key of `T::KIND` breaks the store's contract and ends the verb with
/// `Unavailable`.
fn unpack<T: Stored>(row: Versioned) -> Result<(T, u64), KernelError> {
    let version = row.version();
    let record = T::from_record(row.into_record()).ok_or(KernelError::Unavailable)?;
    Ok((record, version))
}

impl Kernel {
    fn now(&self) -> Result<Timestamp, KernelError> {
        self.ports.record_store.now().map_err(unavailable)
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, KernelError> {
        self.ports.record_store.get(key).map_err(unavailable)
    }

    /// The record at `key` with its store version, or `None` when `key` is absent. `key` is of `T::KIND`.
    fn load<T: Stored>(&self, key: &Key) -> Result<Option<(T, u64)>, KernelError> {
        debug_assert_eq!(key.kind(), T::KIND, "a load names a key of its type");
        self.get(key)?.map(unpack).transpose()
    }

    fn fetch<T: Stored>(&self, key: Key) -> Result<(T, u64), KernelError> {
        self.load(&key)?.ok_or(KernelError::NotFound(key))
    }

    /// `true` while every key of `rows` still holds the store version read for it, `None` for an absent key.
    /// Store versions only rise, so equal versions show that the rows held those values together at one
    /// instant between the reads and this check.
    fn unchanged(&self, rows: &[(Key, Option<u64>)]) -> Result<bool, KernelError> {
        let expect = |version: Option<u64>| version.map_or(Expect::Absent, Expect::Version);
        self.hold(rows.iter().map(|(key, version)| (key, expect(*version))))
    }

    /// `hold` tests expectations in iteration order, each against the state at that key's own read, and stops
    /// at the first that misses.
    fn hold<K: Borrow<Key>>(
        &self,
        rows: impl IntoIterator<Item = (K, Expect)>,
    ) -> Result<bool, KernelError> {
        for (key, expect) in rows {
            if !expect.holds(self.get(key.borrow())?.map(|row| row.version())) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Reads again, by key, each row that `transaction` checks and then each row it puts, and answers `Ok(true)`
    /// when each row meets its entry's expectation, a version or absence, at the time of its own read. The step's
    /// task put carries the version read with the lease's token, so a moved token fails that put's expectation.
    fn stands(&self, transaction: &Transaction) -> Result<bool, KernelError> {
        let checks = transaction.guards().iter().filter_map(|guard| match guard {
            Guard::Check(key, expect) => Some((key.clone(), *expect)),
            Guard::Fence(..) => None,
        });
        let puts = transaction
            .puts()
            .iter()
            .map(|put| (put.key(), put.expect()));
        self.hold(checks.chain(puts))
    }

    /// `visit_holding` hands every record that holds `entry` to `visit` in key order with its store version, as
    /// the page that holds it is read through `records_with`, until a page comes back shorter than
    /// `PageLimit::MAX`. `entry` holds records of `T::KIND`. Each page reflects the store's committed state at the
    /// time of its own read. A record that enters `entry` at or behind the cursor falls outside later pages, and a
    /// record that leaves `entry` after its page was read is still visited. `visit_holding` returns `Unavailable`
    /// if a key sorts at or before the preceding key.
    pub(crate) fn visit_holding<T: Stored>(
        &self,
        entry: &IndexEntry,
        mut visit: impl FnMut(T, u64),
    ) -> Result<(), KernelError> {
        debug_assert_eq!(entry.kind(), T::KIND, "an entry names records of its type");
        self.visit_rows(entry, |row| {
            let (record, version) = unpack(row)?;
            visit(record, version);
            Ok(())
        })
    }

    /// `project` of each record that `visit_holding` visits under `entry`, in the order of the visit.
    pub(crate) fn holding_as<T: Stored, U>(
        &self,
        entry: &IndexEntry,
        mut project: impl FnMut((T, u64)) -> U,
    ) -> Result<Vec<U>, KernelError> {
        let mut rows = Vec::new();
        self.visit_holding(entry, |record, version| {
            rows.push(project((record, version)))
        })?;
        Ok(rows)
    }

    /// Each value that `select` keeps from the rows under `entry`, in key order. `select_indexed` pages through
    /// `visit_rows`, the loop under `visit_holding`, and the first error of `select` ends the read.
    fn select_indexed<T>(
        &self,
        entry: &IndexEntry,
        mut select: impl FnMut(Versioned) -> Result<Option<T>, KernelError>,
    ) -> Result<Vec<T>, KernelError> {
        let mut rows = Vec::new();
        self.visit_rows(entry, |row| {
            rows.extend(select(row)?);
            Ok(())
        })?;
        Ok(rows)
    }

    /// The kernel's one paging loop over an index entry: hands each row under `entry` to `visit` in key order, as
    /// the page that holds it is read through `records_with`, until a page comes back shorter than
    /// `PageLimit::MAX`. The first error of `visit` ends the loop. `visit_rows` returns `Unavailable` if a key
    /// sorts at or before the preceding key.
    fn visit_rows(
        &self,
        entry: &IndexEntry,
        mut visit: impl FnMut(Versioned) -> Result<(), KernelError>,
    ) -> Result<(), KernelError> {
        let mut after = None::<Key>;
        loop {
            let page = self
                .ports
                .record_store
                .records_with(entry, after.as_ref(), PageLimit::MAX)
                .map_err(unavailable)?;
            let last = page.len() < PageLimit::MAX.get();
            for row in page {
                let key = row.record().key();
                advances(after.as_ref(), &key)?;
                after = Some(key);
                visit(row)?;
            }
            if last {
                return Ok(());
            }
        }
    }

    /// An id minted from this worker's clock and one entropy draw.
    fn mint<T>(&self, mint: fn(Timestamp, u128) -> Option<T>) -> Result<T, KernelError> {
        let draw = self.ports.entropy.next_u128();
        mint(self.ports.clock.now(), draw).ok_or(KernelError::OutOfRange)
    }

    /// Runs `plan` until its transaction commits or it decides without a write. A `Conflict` starts the next
    /// attempt from fresh reads; each other commit failure ends the call.
    fn attempt<T>(
        &self,
        plan: impl FnMut() -> Result<Plan<T>, KernelError>,
    ) -> Result<T, KernelError> {
        self.attempt_with_conflict(plan, |_| KernelError::Contended)
    }

    fn attempt_with_conflict<T>(
        &self,
        mut plan: impl FnMut() -> Result<Plan<T>, KernelError>,
        last_conflict: impl FnOnce(Key) -> KernelError,
    ) -> Result<T, KernelError> {
        for attempt in 1..=ATTEMPTS {
            match plan()? {
                Plan::Done(value) => return Ok(value),
                Plan::Retry => {}
                Plan::Commit(transaction, value) => {
                    match self.ports.record_store.commit(transaction) {
                        Ok(()) => return Ok(value),
                        Err(CommitError::Conflict(key)) if attempt == ATTEMPTS => {
                            return Err(last_conflict(key));
                        }
                        Err(CommitError::Conflict(_)) => {}
                        Err(error) => return Err(commit_error(error)),
                    }
                }
            }
        }
        Err(KernelError::Contended)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::intake::{Batch, Intake};
    use tod_core::ports::record_store::{
        Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
    };
    use tod_core::ports::wiring::{InMemoryPorts, Ports};
    use tod_core::records::{
        CompartmentId, ContentHash, FencingToken, IntakeFailure, Key, Position, ScopeId, Serves,
        SourceCursor, SourceId, Task, TaskId, Timestamp, WorkerId,
    };
    use tod_core::verbs::{ChangeRequest, Lease};

    use super::{DenialKind, Kernel, KernelError};

    struct Armed {
        error: PortError,
        acks: AtomicUsize,
    }

    impl Intake for Armed {
        fn read(&self, _: &SourceId, _: Position, _: usize) -> Result<Batch, PortError> {
            Err(self.error.clone())
        }

        fn ack(&self, _: &SourceId, _: Position) -> Result<(), PortError> {
            self.acks.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn last(&self, _: &SourceId) -> Result<Position, PortError> {
            Err(self.error.clone())
        }
    }

    fn assert_store_empty(ports: &InMemoryPorts) {
        let store = ports.record_store();
        for kind in RecordKind::ALL {
            assert_eq!(store.scan(kind), Ok(vec![]), "the store holds no {kind:?}");
        }
        assert_eq!(store.commits(), 0);
    }

    /// A crate outside the core builds `Ports` from nine trait objects through its public fields.
    fn kernel_over(ports: &InMemoryPorts, at: Timestamp) -> Kernel {
        let held = ports.ports();
        let wired = Ports {
            record_store: held.record_store,
            blob_store: held.blob_store,
            clock: held.clock,
            entropy: held.entropy,
            intake: held.intake,
            destination: held.destination,
            sandbox: held.sandbox,
            compute: held.compute,
            model_access: held.model_access,
        };
        Kernel::new(
            wired,
            WorkerId::mint(at, 1).expect("a time inside the 48-bit range"),
        )
    }

    #[test]
    fn a_failed_read_stores_the_kind_and_the_detail_the_port_returned() {
        let kinds = [
            PortErrorKind::Unavailable,
            PortErrorKind::Refused,
            PortErrorKind::OutcomeUnknown,
        ];
        let long = "the read timed out; ".repeat(PortError::MAX_DETAIL_LEN);
        let details = ["the read timed out", &long[..PortError::MAX_DETAIL_LEN]];
        for (kind, detail) in kinds
            .into_iter()
            .flat_map(|kind| details.map(|detail| (kind, detail)))
        {
            let ports = InMemoryPorts::new(0);
            let created = Timestamp::from_millis(5_000);
            ports.record_store().set(created);
            let source = SourceId::new("ci").unwrap();
            let scope = ScopeId::mint(created, 3).expect("a time inside the 48-bit range");
            let compartment = CompartmentId::of(scope);
            let cursor = SourceCursor::new(source.clone(), 1_000, scope, compartment, created);
            let put = Transaction::new().put(Record::SourceCursor(cursor.clone()), Expect::Absent);
            assert_eq!(ports.record_store().commit(put), Ok(()));
            ports.record_store().advance(7);
            let at = Timestamp::from_millis(5_007);
            let error = PortError::new(kind, detail);
            assert_eq!(error.detail(), detail, "the port's detail fits whole");
            let mut wired = ports.ports();
            let armed = Arc::new(Armed {
                error: error.clone(),
                acks: AtomicUsize::new(0),
            });
            wired.intake = armed.clone();
            let kernel = Kernel::new(wired, WorkerId::mint(at, 1).unwrap());
            assert_eq!(
                kernel.intake(&source, 8),
                Err(KernelError::SourceUnreadable)
            );
            let acks = armed.acks.load(Ordering::SeqCst);
            assert_eq!(acks, 0, "{kind:?}: a failed read acknowledges nothing");
            let row = ports
                .record_store()
                .get(&Key::SourceCursor(source))
                .unwrap();
            let version = row.as_ref().map(Versioned::version);
            assert_eq!(version, Some(2), "{kind:?}: one put behind the fixture's");
            let Some(Record::SourceCursor(stored)) = row.map(Versioned::into_record) else {
                panic!("the cursor stands");
            };
            let mut failed = cursor;
            failed.last_failure = Some(IntakeFailure::new(at, error.clone()));
            assert_eq!(stored, failed, "{kind:?}: the stored failure alone changes");
            let failure = stored.last_failure.expect("a stored failure");
            assert_eq!(
                (failure.reason().kind(), failure.reason().detail()),
                (error.kind(), error.detail()),
                "{kind:?}"
            );
            assert_eq!(failure.at(), at, "{kind:?}: the store's time of the read");
        }
    }

    #[test]
    fn a_change_proposal_refuses_and_writes_nothing() {
        let ports = InMemoryPorts::new(0);
        let at = Timestamp::from_millis(1);
        let kernel = kernel_over(&ports, at);
        let task = TaskId::mint(at, 2).expect("a time inside the 48-bit range");
        let lease = Lease::new(task, FencingToken::INITIAL, at);
        let scope = ScopeId::mint(at, 3).expect("a time inside the 48-bit range");
        let target = Key::Scope(scope);
        let request = ChangeRequest::new(target.clone(), b"widen the scope".to_vec());
        assert_eq!(
            (&request.target, &request.payload[..]),
            (&target, &b"widen the scope"[..])
        );
        assert_eq!(
            kernel.propose_change(&lease, request),
            Err(KernelError::NotFound(Key::Task(task)))
        );
        assert_store_empty(&ports);

        let home = CompartmentId::of(scope);
        let stored = Task::new(task, Serves::Goal, scope, home, at);
        let store = ports.record_store();
        let put = Transaction::new().put(Record::Task(stored), Expect::Absent);
        assert_eq!(store.commit(put), Ok(()));
        let lease = kernel.claim(task).expect("a stored pending task");
        assert!(
            store.now().is_ok_and(|now| now <= lease.expires_at),
            "the claim's lease is live"
        );
        let held = || {
            (
                RecordKind::ALL.map(|kind| store.scan(kind)),
                store.commits(),
            )
        };
        let before = held();
        let request = ChangeRequest::new(target, b"widen the scope".to_vec());
        assert_eq!(
            kernel.propose_change(&lease, request),
            Err(KernelError::Denied(DenialKind::Oversight)),
            "a stored task under a live lease meets the proposal's refusal"
        );
        assert_eq!(
            held(),
            before,
            "the refusal leaves each row at its version and commits nothing"
        );
        let payload = ContentHash::of(b"widen the scope");
        assert_eq!(
            ports.ports().blob_store.get(home, &payload),
            Ok(None),
            "the refused payload is absent from the task's compartment"
        );
    }

    #[test]
    fn an_audit_reads_the_finding_and_writes_nothing() {
        use tod_core::records::{
            Claim, ClaimId, ClaimState, CommitId, EvidenceRef, Link, LinkId, LinkKind, Origin,
            RunId, Statement, SubjectId, TaskState,
        };
        use tod_core::verbs::AuditOutcome::{Caught, Due, Upheld};

        let ports = InMemoryPorts::new(0);
        let at = Timestamp::from_millis(1);
        let kernel = kernel_over(&ports, at);
        let task = TaskId::mint(at, 2).expect("a time inside the 48-bit range");
        assert_eq!(
            kernel.audit(task),
            Err(KernelError::NotFound(Key::Task(task)))
        );
        assert_store_empty(&ports);

        let scope = ScopeId::mint(at, 3).unwrap();
        let home = CompartmentId::of(scope);
        let finding = SubjectId::mint(at, 4).unwrap();
        let store = ports.record_store();
        let put = |record, expect| {
            assert_eq!(store.commit(Transaction::new().put(record, expect)), Ok(()));
        };
        let check = |expected| {
            let before = store.commits();
            assert_eq!(kernel.audit(task), expected);
            assert_eq!(store.commits(), before);
        };
        let mut stored = Task::new(task, Serves::Finding(finding), scope, home, at);
        put(Record::Task(stored.clone()), Expect::Absent);
        check(Err(KernelError::IllegalTransition));
        stored.state = TaskState::Done;
        put(Record::Task(stored), Expect::Version(1));
        check(Ok(Due));

        let copy = EvidenceRef::Blob(ContentHash::of(b"audit copy"));
        let from = SubjectId::mint(at, 5).unwrap();
        let kind = LinkKind::new("audits").unwrap();
        let id = LinkId::mint(at, 6).unwrap();
        let mut link = Link::new(id, from, finding, kind, Origin::Owner, scope, home, at);
        link.checked_commit = Some(CommitId::new("protected-base").unwrap());
        link.evidence.push(copy);
        put(Record::Link(link.clone()), Expect::Absent);
        let id = ClaimId::mint(at, 7).unwrap();
        let run = RunId::mint(at, 8).unwrap();
        let text = Statement::new("audit result").unwrap();
        let mut claim = Claim::new(id, finding, text, run, false, scope, home, at);
        claim.state = ClaimState::Verified;
        claim.evidence = vec![EvidenceRef::Blob(ContentHash::of(b"another copy")), copy];
        put(Record::Claim(claim.clone()), Expect::Absent);
        check(Ok(Due));
        claim.evidence = vec![copy];
        put(Record::Claim(claim.clone()), Expect::Version(1));
        check(Ok(Upheld));
        claim.id = ClaimId::mint(at, 9).unwrap();
        claim.state = ClaimState::Disputed;
        put(Record::Claim(claim), Expect::Absent);
        check(Ok(Caught));
        link.id = LinkId::mint(at, 10).unwrap();
        put(Record::Link(link), Expect::Absent);
        check(Ok(Due));
    }

    #[test]
    fn each_source_state_has_its_word() {
        use crate::SourceState::{Busy, Paused, Quiet, Stale, Unreadable};
        for state in [Quiet, Busy, Stale, Unreadable, Paused] {
            let word = match state {
                Quiet => "quiet",
                Busy => "busy",
                Stale => "stale",
                Unreadable => "unreadable",
                Paused => "paused",
            };
            assert_eq!(state.as_str(), word);
        }
    }
}
