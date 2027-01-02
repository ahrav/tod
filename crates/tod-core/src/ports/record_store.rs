//! The kernel reads and commits every record through `RecordStore`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Bound;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{
    Alias, AliasSet, Authority, Budget, CancelRule, Cause, Claim, ClaimId, ClaimState, CommitId,
    CompartmentId, Component, ComponentName, ComponentVersion, Connection, ConnectionId,
    ConnectionState, ConnectorName, ConnectorVersion, ContentHash, CorrelationId, Cost,
    CredentialRef, DeliveredBy, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event, EventId,
    EventKind, EventStatus, EvidenceRef, FaultClass, FaultCode, FencingToken, FormError,
    GoalVersion, Hold, InstructionVersion, IntakeFailure, Key, Link, LinkId, LinkKind, Locator,
    MAX_BODY_LEN, ModelVersion, Note, NoteId, Operation, OperationId, OperationState, Origin,
    Outcome, PayloadRef, Position, Purpose, Receipt, RunId, SchemaVersion, Scope, ScopeId,
    ScopeName, ScopeState, Serves, SourceCursor, SourceId, Spend, Statement, Subject, SubjectId,
    SubjectKind, Task, TaskId, TaskState, TextError, Timestamp, TraceEntry, TraceId, TraceKind,
    Trigger, Wait, WaitState, WorkerId, encode,
};

/// The most guards and puts that one transaction holds, counted together.
pub const TRANSACTION_BOUND: usize = 64;

/// The most records one page of a paged read returns.
pub const PAGE_BOUND: usize = TRANSACTION_BOUND;

/// A commit that returns `Ok(())` on one handle is visible to every later read and commit on every handle of the
/// same store. Readings of `now` on one handle form a nondecreasing sequence. Once a commit applies, every `now`
/// call that starts later, on any handle, returns at least every reading the committing handle took before the
/// commit; the result [`CommitError::Unavailable`] alone leaves open whether the commit applied.
/// A store that outlives its process makes a commit visible to any read or later commit judgment, and returns
/// `Ok(())` for it, only once the whole commit survives a restart of that store.
///
/// [`index_entries`] decides which records each indexed read matches: exactly the records of its kind whose
/// entries hold the wanted entry. A read's answer comes from
/// one committed state that holds every commit completed, on any handle, before the read was called. The store
/// checks a later transaction's guards against the state at commit time.
/// [`RecordStore::pending_events_by_correlation`], [`RecordStore::open_waits_of_task`] and
/// [`RecordStore::records_with`] return at most `limit` matching records in key order, starting strictly after
/// the supplied key. For these three reads `after` of `None` starts at the least matching key, a supplied `after`
/// is an exclusive bound compared by key, so it may name a record that has left the read or a key that was never
/// stored, and a caller asks for the next page by passing the last key it got as `after`.
/// [`RecordStore::records_due`] uses the `(time, key)` pair for ordering and pagination. For
/// all four reads a page shorter than its limit is the last one.
pub trait RecordStore: Send + Sync {
    /// The layout guarantees it can represent record versions from 1 through this inclusive bound. A wrapper
    /// can forward the underlying store's bound or guarantee a smaller range. Zero denotes an empty range.
    /// An adapter must report its exact maximum version.
    fn max_version(&self) -> u64;

    /// Readings of `now` on one handle form a nondecreasing sequence.
    fn now(&self) -> Result<Timestamp, PortError>;

    /// `get` returns the versioned record at `key`, or `None` if `key` is absent. An `Err` from a read says
    /// the read failed and nothing about the key.
    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError>;

    /// The records of `kind` with their store versions, in key order, read from one committed state.
    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError>;

    /// `event_by_delivery` returns the least-key event whose `delivery_id` matches both the source and the key of
    /// `delivery`, regardless of event status.
    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError>;

    /// The count of `Pending` events whose delivery id names `source`, and the least `created_at` among them,
    /// both from one committed state. A source with no pending event gives a count of 0 and no time.
    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError>;

    /// The `Pending` events whose `correlation_id` is `correlation` ([`IndexEntry::PendingCorrelation`]) and
    /// whose id is greater than `after`, in key order, at most `limit` of them.
    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError>;

    /// The `Open` waits of `task` ([`IndexEntry::OpenWaitTask`]) whose key, the wait's correlation id, is greater
    /// than `after`, in key order, at most `limit` of them.
    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError>;

    /// The records of [`IndexEntry::kind`] whose [`index_entries`] hold `entry` and whose key is greater than
    /// `after`, in key order, at most `limit` of them. The read answers every entry; for a time entry it returns
    /// the records at exactly that time. A cursor key of an earlier kind than the entry's starts at the first
    /// match, and one of a later kind returns no record.
    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError>;

    fn pending_of(
        &self,
        source: &SourceId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<PendingEvent>, PortError> {
        let entry = IndexEntry::PendingSource(source.clone());
        let after = after.map(Key::Event);
        let rows = self.records_with(&entry, after.as_ref(), limit)?;
        rows.iter()
            .map(|row| match row.record() {
                Record::Event(event) if index_entries(row.record()).contains(&entry) => {
                    Ok(PendingEvent::of(event))
                }
                _ => Err(PortError::new(
                    PortErrorKind::OutcomeUnknown,
                    "a row of a source's pending events lies outside the source's entry",
                )),
            })
            .collect()
    }

    /// The records of [`DueIndex::kind`] whose time under `index` ([`DueIndex::time_of`]) is at or before
    /// `through` and whose pair of that time and their key is greater than `after`, in that order, at most
    /// `limit` of them. The store reads no clock for the answer: `through` alone bounds the times. `after` is an
    /// exclusive bound that may name a pair that was never stored, and a page shorter than its limit is the last.
    /// A caller asks for the next page with the pair of the last record's [`DueIndex::time_of`] and its key. The
    /// key's kind breaks ties only at the cursor's time. When the cursor key's kind sorts before the index's kind,
    /// every matching row at the cursor's time sorts after the cursor, so the page starts at the first of them.
    /// When it sorts after the index's kind, the page starts at the first row of the next time.
    /// A record whose time moves between two pages of a walk may be returned twice or not at all.
    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError>;

    /// `takes` returns whether a commit of this handle stores a put of `kind`. An adapter that opens a store of an earlier
    /// form overrides the provided `true`.
    fn takes(&self, _kind: RecordKind) -> bool {
        true
    }

    /// `task_row` returns the stored row of `task`, or `None` if `task` has no row. The provided method reads through
    /// [`RecordStore::get`]. An adapter that decodes stored bodies overrides it for [`TaskRow::Undecoded`].
    fn task_row(&self, task: TaskId) -> Result<Option<TaskRow>, PortError> {
        Ok(self.get(&Key::Task(task))?.map(TaskRow::Sound))
    }

    /// `due_tasks` pairs each row of a [`RecordStore::records_due`] page with its time under `index`, in the order of that
    /// page, and refuses an index by [`DueIndex::holds_tasks`] ahead of any read. An adapter overrides it as `task_row`.
    fn due_tasks(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<(Timestamp, TaskRow)>, PortError> {
        index.holds_tasks()?;
        let stray = || PortError::new(PortErrorKind::OutcomeUnknown, "a row outside the index");
        let rows = self.records_due(index, through, after, limit)?;
        let rows = rows.into_iter().map(|row| {
            let at = index.time_of(row.record()).ok_or_else(stray)?;
            Ok((at, TaskRow::Sound(row)))
        });
        rows.collect()
    }

    /// `commit` judges the transaction and applies its puts in one atomic step against every other commit, so each
    /// guard and put expectation still holds when the puts land. An available store returns
    /// [`CommitError::Invalid`] when [`Transaction::is_valid`] returns `false` or when a put's record holds a
    /// `schema_version` that differs from its [`RecordKind::level`], or a
    /// stored body longer than [`MAX_BODY_LEN`], both of which [`encode`] refuses, then judges
    /// the guards in list order, then each put's expectation in list order, against the state before the commit,
    /// and returns the first failure. Each put stores the version [`Expect::next`] gives, so a put under `Version(u64::MAX)`
    /// conflicts even when its key holds that version. An adapter whose layout cannot store a successor answers
    /// [`CommitError::Conflict`] for that put. [`CommitError::Unavailable`] takes precedence over
    /// every judged result.
    fn commit(&self, transaction: Transaction) -> Result<(), CommitError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    Scope(Scope),
    Event(Event),
    Task(Task),
    Wait(Wait),
    Operation(Operation),
    TraceEntry(TraceEntry),
    Subject(Subject),
    Link(Link),
    Claim(Claim),
    SourceCursor(SourceCursor),
    Note(Note),
    Spend(Spend),
    Connection(Connection),
}

/// The kind of a record, in the order of [`Key`]'s variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RecordKind {
    Scope,
    Event,
    Task,
    Wait,
    Operation,
    TraceEntry,
    Subject,
    Link,
    Claim,
    SourceCursor,
    Note,
    Spend,
    Connection,
}

impl RecordKind {
    /// `ALL` holds every kind in [`Key`] order.
    pub const ALL: [Self; 13] = [
        Self::Scope,
        Self::Event,
        Self::Task,
        Self::Wait,
        Self::Operation,
        Self::TraceEntry,
        Self::Subject,
        Self::Link,
        Self::Claim,
        Self::SourceCursor,
        Self::Note,
        Self::Spend,
        Self::Connection,
    ];
}

impl Record {
    #[must_use]
    pub fn key(&self) -> Key {
        match self {
            Self::Scope(record) => Key::Scope(record.id),
            Self::Event(record) => Key::Event(record.id),
            Self::Task(record) => Key::Task(record.id),
            Self::Wait(record) => Key::Wait(record.correlation_id),
            Self::Operation(record) => Key::Operation(record.id),
            Self::TraceEntry(record) => Key::TraceEntry(record.id),
            Self::Subject(record) => Key::Subject(record.id),
            Self::Link(record) => Key::Link(record.id),
            Self::Claim(record) => Key::Claim(record.id),
            Self::SourceCursor(record) => Key::SourceCursor(record.source.clone()),
            Self::Note(record) => Key::Note(record.id),
            Self::Spend(record) => Key::Spend(record.scope),
            Self::Connection(record) => Key::Connection(record.id.clone()),
        }
    }

    #[must_use]
    pub fn kind(&self) -> RecordKind {
        self.key().kind()
    }
}

impl Key {
    #[must_use]
    pub const fn kind(&self) -> RecordKind {
        match self {
            Self::Scope(_) => RecordKind::Scope,
            Self::Event(_) => RecordKind::Event,
            Self::Task(_) => RecordKind::Task,
            Self::Wait(_) => RecordKind::Wait,
            Self::Operation(_) => RecordKind::Operation,
            Self::TraceEntry(_) => RecordKind::TraceEntry,
            Self::Subject(_) => RecordKind::Subject,
            Self::Link(_) => RecordKind::Link,
            Self::Claim(_) => RecordKind::Claim,
            Self::SourceCursor(_) => RecordKind::SourceCursor,
            Self::Note(_) => RecordKind::Note,
            Self::Spend(_) => RecordKind::Spend,
            Self::Connection(_) => RecordKind::Connection,
        }
    }
}

/// A record with the store version its key holds. A key's first put sets its version to 1, and each later put
/// adds 1, up to `u64::MAX`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versioned {
    record: Record,
    version: u64,
}

impl Versioned {
    #[must_use]
    pub const fn new(record: Record, version: u64) -> Self {
        Self { record, version }
    }

    #[must_use]
    pub const fn record(&self) -> &Record {
        &self.record
    }

    #[must_use]
    pub const fn version(&self) -> u64 {
        self.version
    }

    #[must_use]
    pub fn into_record(self) -> Record {
        self.record
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "a box would allocate once for each task read"
)]
pub enum TaskRow {
    Sound(Versioned),
    /// A stored row whose body `decode` refuses beside sound cells: a key that reads as a task's, a version of 1 or more and
    /// each index time that the row holds. A row with a bad cell fails the read, whatever its body holds.
    Undecoded {
        id: TaskId,
        version: u64,
    },
}

impl TaskRow {
    #[must_use]
    pub fn key(&self) -> Key {
        match self {
            Self::Sound(row) => row.record().key(),
            Self::Undecoded { id, .. } => Key::Task(*id),
        }
    }

    /// `sound` returns `PortErrorKind::Refused` for [`TaskRow::Undecoded`], and a [`TaskRow::Sound`] as its row.
    pub fn sound(row: Option<Self>) -> Result<Option<Versioned>, PortError> {
        let refusal = "the task's stored body does not decode";
        match row {
            Some(Self::Sound(row)) => Ok(Some(row)),
            Some(Self::Undecoded { .. }) => Err(PortError::new(PortErrorKind::Refused, refusal)),
            None => Ok(None),
        }
    }
}

/// The state a guard or a put requires of its key before the commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Expect {
    Absent,
    Version(u64),
    /// A check of a task's key holds where the commit reads [`TaskRow::Undecoded`] at this version. Every put conflicts.
    Undecoded(u64),
}

impl Expect {
    /// `version` is the key's stored version, or `None` when the key is absent. `Undecoded` holds for neither.
    #[must_use]
    pub const fn holds(self, version: Option<u64>) -> bool {
        match (self, version) {
            (Self::Absent, None) => true,
            (Self::Version(expected), Some(held)) => expected == held,
            _ => false,
        }
    }

    /// A put under `Absent` stores version 1. Under `Version(n)` with `n < u64::MAX`, it stores `n + 1`. At
    /// `Version(u64::MAX)` and at `Undecoded`, `next` returns `None`.
    #[must_use]
    pub const fn next(self) -> Option<u64> {
        match self {
            Self::Absent => Some(1),
            Self::Version(version) => version.checked_add(1),
            Self::Undecoded(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Guard {
    /// `Check` makes the key's expected state a precondition for commit.
    Check(Key, Expect),
    /// `Fence` makes the task's current fencing token a precondition for commit.
    Fence(TaskId, FencingToken),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Put {
    record: Record,
    expect: Expect,
}

impl Put {
    #[must_use]
    pub const fn record(&self) -> &Record {
        &self.record
    }

    #[must_use]
    pub const fn expect(&self) -> Expect {
        self.expect
    }

    #[must_use]
    pub fn key(&self) -> Key {
        self.record.key()
    }
}

/// Guards are preconditions for committing the transaction's puts together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transaction {
    guards: Vec<Guard>,
    puts: Vec<Put>,
}

impl Transaction {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// [`Transaction::is_valid`] refuses a check on a key the transaction puts.
    #[must_use]
    pub fn check(mut self, key: Key, expect: Expect) -> Self {
        self.guards.push(Guard::Check(key, expect));
        self
    }

    #[must_use]
    pub fn fence(mut self, task: TaskId, token: FencingToken) -> Self {
        self.guards.push(Guard::Fence(task, token));
        self
    }

    /// The put's key comes from [`Record::key`]. [`Transaction::is_valid`] refuses a second put on one key.
    #[must_use]
    pub fn put(mut self, record: Record, expect: Expect) -> Self {
        self.puts.push(Put { record, expect });
        self
    }

    #[must_use]
    pub fn guards(&self) -> &[Guard] {
        &self.guards
    }

    #[must_use]
    pub fn puts(&self) -> &[Put] {
        &self.puts
    }

    /// Each guard and each put counts toward [`TRANSACTION_BOUND`].
    #[must_use]
    pub fn len(&self) -> usize {
        self.guards.len() + self.puts.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// A valid transaction holds at most [`TRANSACTION_BOUND`] guards and puts, puts each key at most once,
    /// and keeps check keys disjoint from put keys.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        if self.len() > TRANSACTION_BOUND {
            return false;
        }
        let mut put_keys = BTreeSet::new();
        if !self.puts.iter().all(|put| put_keys.insert(put.key())) {
            return false;
        }
        self.guards
            .iter()
            .all(|guard| !matches!(guard, Guard::Check(key, _) if put_keys.contains(key)))
    }
}

/// `Conflict`, `Fenced` and `Invalid` leave every record unchanged.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitError {
    /// A check or put found an unexpected key state, or the put needs a successor above [`RecordStore::max_version`].
    Conflict(Key),
    /// The fenced task is absent or holds a different fencing token.
    Fenced(TaskId),
    /// [`Transaction::is_valid`] returned `false`, or a put's record holds a `schema_version` that differs from
    /// its [`RecordKind::level`], or a stored body longer than [`MAX_BODY_LEN`].
    Invalid,
    /// The store could not take the commit, or lost the answer to a commit that may have applied, so the
    /// outcome can be unknown. A later read shows the current state and names no attempt that wrote it, and a
    /// read that lacks the puts does not prove they never land. [`InMemoryRecordStore`] leaves every record
    /// unchanged when it returns `Unavailable`.
    Unavailable,
}

impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict(key) => write!(f, "conflict on {key:?}"),
            Self::Fenced(task) => write!(f, "fenced on {task:?}"),
            Self::Invalid => f.write_str("invalid transaction"),
            Self::Unavailable => f.write_str("record store unavailable"),
        }
    }
}

impl std::error::Error for CommitError {}

/// The limit of a paged read, from 1 to [`PAGE_BOUND`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PageLimit(usize);

impl PageLimit {
    pub const MAX: Self = Self(PAGE_BOUND);

    #[must_use]
    pub const fn new(limit: usize) -> Option<Self> {
        if limit >= 1 && limit <= PAGE_BOUND {
            Some(Self(limit))
        } else {
            None
        }
    }

    #[must_use]
    pub const fn get(self) -> usize {
        self.0
    }
}

/// [`RecordStore::pending_of`] returns one `PendingEvent` per listed event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PendingEvent {
    pub id: EventId,
    pub task: Option<TaskId>,
    pub correlation_id: Option<CorrelationId>,
    pub compartment: CompartmentId,
}

impl PendingEvent {
    #[must_use]
    pub const fn of(event: &Event) -> Self {
        Self {
            id: event.id,
            task: event.task,
            correlation_id: event.correlation_id,
            compartment: event.compartment,
        }
    }
}

/// The pending events of one source: their count and the least `created_at` among them. A count of 0 comes with
/// no time, and a positive count with one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingSummary {
    count: usize,
    oldest: Option<Timestamp>,
}

impl PendingSummary {
    #[must_use]
    pub const fn new(count: usize, oldest: Option<Timestamp>) -> Option<Self> {
        if (count == 0) == oldest.is_none() {
            Some(Self { count, oldest })
        } else {
            None
        }
    }

    #[must_use]
    pub const fn count(self) -> usize {
        self.count
    }

    #[must_use]
    pub const fn oldest(self) -> Option<Timestamp> {
        self.oldest
    }
}

/// One value an indexed read matches on. [`index_entries`] gives the entries of a record.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum IndexEntry {
    /// Every event holds its delivery entry; `Handled` events retain theirs.
    Delivery(DeliveryId),
    /// Only a `Pending` event holds a source entry.
    PendingSource(SourceId),
    /// Only a `Pending` event that carries a correlation id holds a correlation entry.
    PendingCorrelation(CorrelationId),
    /// Only an `Open` wait holds an open-wait task entry; every wait holds [`IndexEntry::WaitTask`].
    OpenWaitTask(TaskId),
    /// Every operation holds the entry of its task.
    OperationTask(TaskId),
    /// A link whose origin is `Owner` holds the entry of its `to` subject.
    OwnerLinkTo(SubjectId),
    /// A `Verified` or `Disputed` claim holds the entry of its subject.
    ResultOf(SubjectId),
    /// A task with a parent holds the entry of its parent.
    ChildOf(TaskId),
    /// A `Pending` event bound to a task holds the entry of that task.
    PendingEventTask(TaskId),
    /// Every wait holds the entry of its task.
    WaitTask(TaskId),
    /// A `Pending` or `Running` task holds the time from which the work queue lists it for another worker's
    /// claim: its `created_at` with no stored expiry, else one millisecond past the expiry. A task whose expiry
    /// is the largest time holds none. The entry guides discovery; `claim` decides admission.
    ClaimableFrom(Timestamp),
    /// An `Open` wait holds the entry of its deadline.
    OpenWaitDeadline(Timestamp),
    /// A task with an [`IndexEntry::ClaimableFrom`] time and `grants_since_step` at or above
    /// [`crate::verbs::RESTART_BOUND`] holds the entry at that time.
    AtRestartBound(Timestamp),
    /// Every source cursor holds the `Source` index entry.
    Source,
}

impl IndexEntry {
    /// The record kind whose records can hold the entry.
    #[must_use]
    pub const fn kind(&self) -> RecordKind {
        match self {
            Self::Delivery(_)
            | Self::PendingSource(_)
            | Self::PendingCorrelation(_)
            | Self::PendingEventTask(_) => RecordKind::Event,
            Self::OpenWaitTask(_) | Self::WaitTask(_) | Self::OpenWaitDeadline(_) => {
                RecordKind::Wait
            }
            Self::OperationTask(_) => RecordKind::Operation,
            Self::OwnerLinkTo(_) => RecordKind::Link,
            Self::ResultOf(_) => RecordKind::Claim,
            Self::ChildOf(_) | Self::ClaimableFrom(_) | Self::AtRestartBound(_) => RecordKind::Task,
            Self::Source => RecordKind::SourceCursor,
        }
    }

    /// `rows` returns the record kind that can hold the entry. The second value is that kind's least key where
    /// the kind's id is minted and `mint` succeeds, or the one-byte name `\0`, the least source name, for the
    /// cursor kind, otherwise `None`.
    fn rows(&self) -> (RecordKind, Option<Key>) {
        let first = Timestamp::from_millis(0);
        let kind = self.kind();
        let least = match kind {
            RecordKind::Event => EventId::mint(first, 0).map(Key::Event),
            RecordKind::Wait => CorrelationId::mint(first, 0).map(Key::Wait),
            RecordKind::Task => TaskId::mint(first, 0).map(Key::Task),
            RecordKind::Link => LinkId::mint(first, 0).map(Key::Link),
            RecordKind::Claim => ClaimId::mint(first, 0).map(Key::Claim),
            RecordKind::SourceCursor => SourceId::new("\0").ok().map(Key::SourceCursor),
            _ => None,
        };
        (kind, least)
    }
}

/// A time-ordered index that [`RecordStore::records_due`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DueIndex {
    /// The tasks by [`IndexEntry::ClaimableFrom`].
    ClaimableFrom,
    /// The waits by [`IndexEntry::OpenWaitDeadline`].
    OpenWaitDeadline,
    /// The index orders tasks with `grants_since_step >= RESTART_BOUND` by their [`IndexEntry::ClaimableFrom`] time.
    AtRestartBound,
}

impl DueIndex {
    /// The record kind the index holds.
    #[must_use]
    pub const fn kind(self) -> RecordKind {
        match self {
            Self::ClaimableFrom | Self::AtRestartBound => RecordKind::Task,
            Self::OpenWaitDeadline => RecordKind::Wait,
        }
    }

    /// `holds_tasks` returns `PortErrorKind::Refused` where `kind` returns another kind than `RecordKind::Task`.
    pub fn holds_tasks(self) -> Result<(), PortError> {
        let refusal = || PortError::new(PortErrorKind::Refused, "the index holds no task");
        let held = self.kind() == RecordKind::Task;
        held.then_some(()).ok_or_else(refusal)
    }

    /// The record's time under the index, read out of [`index_entries`], or `None` where the record holds no
    /// entry of the index.
    #[must_use]
    pub fn time_of(self, record: &Record) -> Option<Timestamp> {
        index_entries(record)
            .into_iter()
            .find_map(|entry| match (self, entry) {
                (Self::ClaimableFrom, IndexEntry::ClaimableFrom(at))
                | (Self::OpenWaitDeadline, IndexEntry::OpenWaitDeadline(at))
                | (Self::AtRestartBound, IndexEntry::AtRestartBound(at)) => Some(at),
                _ => None,
            })
    }
}

/// The one definition of which records each indexed read matches.
#[must_use]
pub fn index_entries(record: &Record) -> Vec<IndexEntry> {
    match record {
        Record::Event(event) => {
            let mut entries = vec![IndexEntry::Delivery(event.delivery_id.clone())];
            match event.status {
                EventStatus::Pending => {
                    let source = event.delivery_id.source().clone();
                    entries.push(IndexEntry::PendingSource(source));
                    entries.extend(event.correlation_id.map(IndexEntry::PendingCorrelation));
                    entries.extend(event.task.map(IndexEntry::PendingEventTask));
                }
                EventStatus::Handled => {}
            }
            entries
        }
        Record::Wait(wait) => match wait.state {
            WaitState::Open => vec![
                IndexEntry::OpenWaitTask(wait.task),
                IndexEntry::WaitTask(wait.task),
                IndexEntry::OpenWaitDeadline(wait.deadline),
            ],
            WaitState::Completed | WaitState::TimedOut | WaitState::Cancelled => {
                vec![IndexEntry::WaitTask(wait.task)]
            }
        },
        Record::Task(task) => {
            let mut entries: Vec<IndexEntry> = task
                .parent_task
                .map(IndexEntry::ChildOf)
                .into_iter()
                .collect();
            let claimable = claimable_from(task);
            entries.extend(claimable.map(IndexEntry::ClaimableFrom));
            if task.grants_since_step >= crate::verbs::RESTART_BOUND {
                entries.extend(claimable.map(IndexEntry::AtRestartBound));
            }
            entries
        }
        Record::Operation(operation) => vec![IndexEntry::OperationTask(operation.task)],
        Record::Link(link) => match link.origin {
            Origin::Owner => vec![IndexEntry::OwnerLinkTo(link.to)],
            Origin::Extractor | Origin::Agent => Vec::new(),
        },
        Record::Claim(claim) => match claim.state {
            ClaimState::Verified | ClaimState::Disputed => {
                vec![IndexEntry::ResultOf(claim.subject)]
            }
            ClaimState::Claimed => Vec::new(),
        },
        Record::SourceCursor(_) => vec![IndexEntry::Source],
        Record::Scope(_)
        | Record::TraceEntry(_)
        | Record::Subject(_)
        | Record::Note(_)
        | Record::Spend(_)
        | Record::Connection(_) => Vec::new(),
    }
}

/// The timestamp of `task`'s [`IndexEntry::ClaimableFrom`] entry, if it holds one. A task at or above the restart
/// bound with a [`IndexEntry::ClaimableFrom`] entry also holds an [`IndexEntry::AtRestartBound`] entry at that
/// timestamp.
fn claimable_from(task: &Task) -> Option<Timestamp> {
    match task.state {
        TaskState::Pending | TaskState::Running => match task.lease_expires_at {
            None => Some(task.created_at),
            Some(expiry) => expiry
                .as_millis()
                .checked_add(1)
                .map(Timestamp::from_millis),
        },
        TaskState::Waiting | TaskState::Done | TaskState::Cancelled => None,
    }
}

/// One lock protects the ordered rows and the store clock. Only [`InMemoryRecordStore::advance`] and
/// [`InMemoryRecordStore::set`] change the clock.
pub struct InMemoryRecordStore {
    state: Arc<Mutex<State>>,
    handle: usize,
}

impl fmt::Debug for InMemoryRecordStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemoryRecordStore")
            .field("handle", &self.handle)
            .finish_non_exhaustive()
    }
}

struct State {
    rows: BTreeMap<Key, Versioned>,
    deliveries: BTreeSet<(DeliveryId, EventId)>,
    clock: Timestamp,
    handles: Vec<Handle>,
}

#[derive(Default)]
struct Handle {
    commits: u64,
    kill: Kill,
}

#[derive(Default)]
enum Kill {
    #[default]
    Unarmed,
    After(u64),
    Fired,
}

impl Default for InMemoryRecordStore {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryRecordStore {
    /// An empty store whose clock reads 0.
    #[must_use]
    pub fn new() -> Self {
        let state = State {
            rows: BTreeMap::new(),
            deliveries: BTreeSet::new(),
            clock: Timestamp::from_millis(0),
            handles: vec![Handle::default()],
        };
        Self {
            state: Arc::new(Mutex::new(state)),
            handle: 0,
        }
    }

    /// A further handle over the same rows and clock, with its own commit counter and kill control.
    #[must_use]
    pub fn worker(&self) -> Self {
        let mut state = self.lock();
        state.handles.push(Handle::default());
        Self {
            state: Arc::clone(&self.state),
            handle: state.handles.len() - 1,
        }
    }

    /// Once this handle has applied `commits` commits since it was made, it refuses each later commit with
    /// [`CommitError::Unavailable`] and leaves the rows unchanged. A later call replaces the limit until the
    /// kill refuses a commit; from then on the handle refuses every commit. Reads and other handles keep
    /// working. The kill models a process crash at a commit boundary.
    pub fn kill_after(&self, commits: u64) {
        let mut state = self.lock();
        let handle = &mut state.handles[self.handle];
        if !matches!(handle.kill, Kill::Fired) {
            handle.kill = Kill::After(commits);
        }
    }

    /// This handle counts only commits that return `Ok(())`.
    #[must_use]
    pub fn commits(&self) -> u64 {
        self.lock().handles[self.handle].commits
    }

    /// `true` once the kill has refused a commit of this handle.
    #[must_use]
    pub fn killed(&self) -> bool {
        matches!(self.lock().handles[self.handle].kill, Kill::Fired)
    }

    /// Moves the store clock forward by `millis`, saturating at the largest timestamp.
    pub fn advance(&self, millis: u64) {
        let mut state = self.lock();
        state.clock = Timestamp::from_millis(state.clock.as_millis().saturating_add(millis));
    }

    /// Sets the store clock to `at` when `at` is later than the current reading.
    pub fn set(&self, at: Timestamp) {
        let mut state = self.lock();
        state.clock = state.clock.max(at);
    }

    /// `set_version` sets the version of the row at `key` to `version` and returns `true` when the row exists and
    /// `version` is at or above the row's version; otherwise it changes nothing and returns `false`.
    #[cfg(feature = "fixtures")]
    pub fn set_version(&self, key: &Key, version: u64) -> bool {
        let mut state = self.lock();
        let row = state.rows.get_mut(key).filter(|row| row.version <= version);
        row.map(|row| row.version = version).is_some()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One lock covers the whole read, so all returned rows reflect one state.
    fn indexed(&self, entry: &IndexEntry, after: Option<Key>, limit: usize) -> Vec<Versioned> {
        let state = self.lock();
        let rows = state.matching(entry, after);
        rows.take(limit).cloned().collect()
    }
}

impl State {
    /// The rows that hold `entry`, in key order, past `after`. The walk starts past `after` when it is of the
    /// entry's kind or later, at the least key of the entry's kind for no cursor or one of an earlier kind where
    /// that key is known, and past `after` or at the first key otherwise; it ends at the first key of a later
    /// kind.
    fn matching<'a>(
        &'a self,
        entry: &'a IndexEntry,
        after: Option<Key>,
    ) -> impl Iterator<Item = &'a Versioned> + 'a {
        let (kind, least) = entry.rows();
        let start = match (after, least) {
            (Some(after), Some(least)) if after.kind() < kind => Bound::Included(least),
            (Some(after), _) => Bound::Excluded(after),
            (None, least) => least.map_or(Bound::Unbounded, Bound::Included),
        };
        let rows = self.rows.range((start, Bound::Unbounded));
        let rows = rows.skip_while(move |(key, _)| key.kind() < kind);
        let rows = rows.take_while(move |(key, _)| key.kind() == kind);
        rows.map(|(_, row)| row)
            .filter(move |row| index_entries(row.record()).contains(entry))
    }
}

impl RecordStore for InMemoryRecordStore {
    fn max_version(&self) -> u64 {
        u64::MAX
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        Ok(self.lock().clock)
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        Ok(self.lock().rows.get(key).cloned())
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        let state = self.lock();
        let rows = state.rows.iter().filter(|(key, _)| key.kind() == kind);
        Ok(rows.map(|(_, row)| row.clone()).collect())
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        let state = self.lock();
        let first = (delivery.clone(), EventId::from_bytes([0; 16]));
        let row = state
            .deliveries
            .range(first..)
            .next()
            .filter(|(held, _)| held == delivery)
            .map(|(_, id)| state.rows[&Key::Event(*id)].clone());
        Ok(row)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        let entry = IndexEntry::PendingSource(source.clone());
        let state = self.lock();
        let times = state.matching(&entry, None).map(|row| match row.record() {
            Record::Event(event) => event.created_at,
            other => unreachable!("a row of the event kind holds a {:?}", other.kind()),
        });
        let (count, oldest) = times.fold((0, None), |(count, oldest), at| {
            (
                count + 1,
                Some(oldest.map_or(at, |oldest: Timestamp| oldest.min(at))),
            )
        });
        Ok(PendingSummary { count, oldest })
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let entry = IndexEntry::PendingCorrelation(correlation);
        let after = after.map(Key::Event);
        Ok(self.indexed(&entry, after, limit.get()))
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let entry = IndexEntry::OpenWaitTask(task);
        let after = after.map(Key::Wait);
        Ok(self.indexed(&entry, after, limit.get()))
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        Ok(self.indexed(entry, after.cloned(), limit.get()))
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let state = self.lock();
        let kind = index.kind();
        let mut due: Vec<(Timestamp, &Versioned)> = state
            .rows
            .iter()
            .filter(|(key, _)| key.kind() == kind)
            .filter_map(|(key, row)| {
                let at = index.time_of(row.record())?;
                let past = after.is_none_or(|(time, last)| (at, key) > (*time, last));
                (at <= through && past).then_some((at, row))
            })
            .collect();
        // The rows arrive in key order, and the stable sort keeps it within one time.
        due.sort_by_key(|(at, _)| *at);
        Ok(due
            .into_iter()
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let valid = transaction.is_valid()
            && transaction
                .puts
                .iter()
                .all(|put| put.record.validate_body().is_ok());
        let mut state = self.lock();
        let handle = &mut state.handles[self.handle];
        let fires = match handle.kill {
            Kill::Unarmed => false,
            Kill::After(limit) => handle.commits >= limit,
            Kill::Fired => true,
        };
        if fires {
            handle.kill = Kill::Fired;
            return Err(CommitError::Unavailable);
        }
        if !valid {
            return Err(CommitError::Invalid);
        }
        for (key, row) in judge(&state.rows, transaction)? {
            if let Record::Event(event) = row.record() {
                let old = state.rows.get(&key).and_then(|row| match row.record() {
                    Record::Event(old) => Some(&old.delivery_id),
                    _ => None,
                });
                if old != Some(&event.delivery_id) {
                    if let Some(old) = old {
                        let prior = (old.clone(), event.id);
                        state.deliveries.remove(&prior);
                    }
                    state
                        .deliveries
                        .insert((event.delivery_id.clone(), event.id));
                }
            }
            state.rows.insert(key, row);
        }
        state.handles[self.handle].commits += 1;
        Ok(())
    }
}

/// The caller applies the returned rows as a batch, so a conflict on a later put leaves earlier rows unchanged.
fn judge(
    rows: &BTreeMap<Key, Versioned>,
    transaction: Transaction,
) -> Result<Vec<(Key, Versioned)>, CommitError> {
    let version = |key: &Key| rows.get(key).map(Versioned::version);
    for guard in &transaction.guards {
        match guard {
            Guard::Check(key, expect) => {
                if !expect.holds(version(key)) {
                    return Err(CommitError::Conflict(key.clone()));
                }
            }
            Guard::Fence(task, token) => {
                let stored_token = match rows.get(&Key::Task(*task)).map(Versioned::record) {
                    Some(Record::Task(row)) => Some(row.fencing_token),
                    _ => None,
                };
                if !token.passes(stored_token) {
                    return Err(CommitError::Fenced(*task));
                }
            }
        }
    }
    let mut stored = Vec::with_capacity(transaction.puts.len());
    for put in transaction.puts {
        let key = put.key();
        match put.expect.next() {
            Some(next) if put.expect.holds(version(&key)) => {
                stored.push((key, Versioned::new(put.record, next)));
            }
            _ => return Err(CommitError::Conflict(key)),
        }
    }
    Ok(stored)
}

/// `other` is a second handle over the same records as `store`. The suite panics at the first broken rule. It
/// writes only under keys it mints from `store`'s clock and `run` and leaves its rows in the store, so a caller
/// passes a fresh `run` for each call and keeps other writers clear of those keys. It runs on one thread.
/// Every key it mints is unused when the call starts. Its lapsed-lease case tests a deadline in the past on a
/// store clock above 0. It asserts every rule twice, the second time with the two handles exchanged. Each of
/// the two passes stores more than 1,000 subjects and reads them back through one scan. Each reading of `now` it
/// takes, the one its keys are minted from included, is compared with the reading before it, so a clock that
/// goes back at any point between two of them fails the suite. It runs on every store clock: past the last
/// millisecond an id holds, its ids carry that millisecond and its records keep the store's reading.
pub fn conformance(store: &dyn RecordStore, other: &dyn RecordStore, run: u64) {
    let mut mint = Mint::new(store.now().expect("now answers"), run);
    let mut last = mint.at;
    for (store, other) in [(store, other), (other, store)] {
        let opening = (
            store.now().expect("now answers"),
            other.now().expect("now answers"),
        );
        assert!(
            last <= opening.0,
            "now never goes back between the suite's passes"
        );
        let probed = empty_reads(store, &mut mint);
        put_under_absent(store, probed);
        put_under_version(store, &mut mint);
        check_guards_a_key_it_does_not_write(store, &mut mint);
        failed_guard_applies_nothing(store, &mut mint);
        mixed_kinds_land_together(store, &mut mint);
        same_state_puts_keep_task_facts(store, &mut mint);
        fence_passes_the_current_token_only(store, other, &mut mint);
        unfenced_put_ignores_the_token(store, &mut mint);
        scan_returns_one_kind_in_key_order(store, &mut mint);
        two_handles_share_records(store, other, &mut mint);
        invalid_transaction_is_refused(store, &mut mint);
        last = now_never_goes_back(store, other, opening);
    }
}

/// The last millisecond a minted id holds.
const LAST_ID_MILLI: u64 = (1 << 48) - 1;

/// `at` is the store's reading, which every fixture stores as its time. `ids` is the time the fixture ids carry:
/// `at`, or the last millisecond an id holds when `at` lies past it, so the suite runs on every store clock.
struct Mint {
    at: Timestamp,
    ids: Timestamp,
    run: u64,
    draws: u16,
    scope: ScopeId,
    compartment: CompartmentId,
}

impl Mint {
    fn new(at: Timestamp, run: u64) -> Self {
        let ids = at.min(Timestamp::from_millis(LAST_ID_MILLI));
        let scope =
            ScopeId::mint(ids, u128::from(run) << 16).expect("an id time inside the id range");
        Self {
            at,
            ids,
            run,
            draws: 0,
            scope,
            compartment: CompartmentId::of(scope),
        }
    }

    fn draw(&mut self) -> u128 {
        self.draws += 1;
        (u128::from(self.run) << 16) | u128::from(self.draws)
    }

    fn text(&mut self) -> String {
        format!(
            "Conformance \u{c9}-{:x}-{:x}",
            self.at.as_millis(),
            self.draw()
        )
    }

    fn ascii(&mut self) -> String {
        self.text().replace('\u{c9}', "E")
    }

    fn label<T>(text: &str, make: impl FnOnce(&str) -> Result<T, TextError>) -> T {
        make(text).expect("a valid text")
    }

    fn long<T>(head: &str, len: usize, make: impl FnOnce(&str) -> Result<T, TextError>) -> T {
        let tail = head
            .chars()
            .last()
            .expect("a head of one character or more");
        let fill = "x".repeat(len - head.len() - tail.len_utf8());
        Self::label(&format!("{head}{fill}{tail}"), make)
    }

    fn evidence(&mut self) -> Vec<EvidenceRef> {
        let (event, trace) = (
            EventId::mint(self.ids, self.draw()).expect("an id time inside the id range"),
            TraceId::mint(self.ids, self.draw()).expect("an id time inside the id range"),
        );
        vec![
            EvidenceRef::Trace(trace),
            EvidenceRef::Event(event),
            EvidenceRef::Blob(ContentHash::of(b"evidence")),
            EvidenceRef::Event(event),
        ]
    }

    /// The `full` fixture uses non-default values so round-trip checks can detect fields that revert to
    /// constructor defaults. Its scope differs from the plain fixture's, and its compartment belongs to a
    /// third scope. Values at `u64::MAX` expose truncation to 32 bits and clamping to `i64::MAX`.
    /// Lists that repeat an entry out of sorted order expose a dropped entry, a changed order and a set; a
    /// scope's alias set holds each alias once, given out of order. Texts at their length bound expose a cut
    /// text: those of 256 bytes hold ASCII alone, so they also hold 256 characters, except the scope's purpose,
    /// whose 256 bytes hold one `É`. Upper case and `É` expose case folding and a narrower character set. A
    /// space at each end, a line break and, in the statement, a NUL expose trimming and a text cut at a control
    /// character; the purpose, one line, holds a space at each end.
    fn record(&mut self, kind: RecordKind, full: bool) -> Record {
        let (at, ids) = (self.at, self.ids);
        let (scope, compartment) = if full {
            let (own, other) = (self.fresh_scope().id, self.fresh_scope().id);
            (own, CompartmentId::of(other))
        } else {
            (self.scope, self.compartment)
        };
        let largest = Cost::from_billionths(u64::MAX);
        match kind {
            RecordKind::Scope => {
                let mut record = self.fresh_scope();
                if full {
                    record.compartment = compartment;
                    record.parent = Some(scope);
                    record.goal_version = GoalVersion::new(u64::MAX).expect("a valid version");
                    let destination = Self::long(
                        " Scope Destination\n ",
                        DestinationId::MAX_LEN,
                        DestinationId::new,
                    );
                    let authority = Authority::empty().with_read(compartment);
                    record.authority = authority.with_publish(destination);
                    record.budget = Budget::capped_at(largest);
                    record.name = Self::long("conformance-", ScopeName::MAX_LEN, ScopeName::new);
                    let short = Self::label(" Alias \u{c9}\n ", Alias::new);
                    let long = Self::long(" Alias\n ", Alias::MAX_LEN, Alias::new);
                    record.aliases = AliasSet::new([short, long]).expect("two aliases");
                    let purpose = Self::long(" Purpose \u{c9} ", Purpose::MAX_LEN, Purpose::new);
                    record.purpose = Some(purpose);
                    record.state = ScopeState::Archived;
                    record.paused_at = Some(Timestamp::from_millis(u64::MAX - 2));
                }
                Record::Scope(record)
            }
            RecordKind::Event => {
                let mut event = self.event();
                if full {
                    (event.scope, event.compartment) = (scope, compartment);
                    let (first, second) = (self.subject().id, self.subject().id);
                    event.subjects = vec![second, first, second];
                    event.kind = Self::long("conformance-", EventKind::MAX_LEN, EventKind::new);
                    let source = Self::long(" Source\n ", SourceId::MAX_LEN, SourceId::new);
                    let key = Self::long(&self.ascii(), DeliveryKey::MAX_LEN, DeliveryKey::new);
                    event.delivery_id = DeliveryId::new(source, key);
                    event.status = EventStatus::Handled;
                    event.task = Some(self.task().id);
                    event.correlation_id = Some(
                        CorrelationId::mint(ids, self.draw())
                            .expect("an id time inside the id range"),
                    );
                    let connection =
                        Self::long("intake-", ConnectionId::MAX_LEN, ConnectionId::new);
                    event.delivered_by = DeliveredBy::Connection(connection);
                }
                Record::Event(event)
            }
            RecordKind::Task => {
                let mut task = self.task();
                if full {
                    (task.scope, task.compartment) = (scope, compartment);
                    task.serves = Serves::Finding(self.subject().id);
                    task.parent_task = Some(self.task().id);
                    task.lease_holder = Some(
                        WorkerId::mint(ids, self.draw()).expect("an id time inside the id range"),
                    );
                    let deadline = Timestamp::from_millis(at.as_millis().saturating_add(9));
                    task.lease_expires_at = Some(deadline);
                    task.state = TaskState::Running;
                    task.fencing_token = token(u64::MAX);
                    (task.exposed, task.read_private) = (true, true);
                    task.woken = true;
                }
                Record::Task(task)
            }
            RecordKind::Wait => {
                let id =
                    CorrelationId::mint(ids, self.draw()).expect("an id time inside the id range");
                let (trigger, cancel) = (Trigger::CompletionEvent, CancelRule::WithTask);
                let task = self.task().id;
                let mut wait = Wait::new(id, task, trigger, at, cancel, scope, compartment, at);
                if full {
                    wait.state = WaitState::Completed;
                    wait.deadline = Timestamp::from_millis(u64::MAX);
                }
                Record::Wait(wait)
            }
            RecordKind::Operation => {
                let serves = Serves::Finding(self.subject().id);
                let effect = Self::label("conformance", EffectKind::new);
                let destination = if full {
                    let head = " Destination\n ";
                    Self::long(head, DestinationId::MAX_LEN, DestinationId::new)
                } else {
                    Self::label("conformance", DestinationId::new)
                };
                let task = self.task().id;
                let id = OperationId::derive(compartment, task, serves, &effect, &destination);
                let hash = ContentHash::of(b"conformance");
                let mut operation =
                    Operation::new(id, task, hash, destination, scope, compartment, at);
                if full {
                    let receipt = Self::long(" Receipt \u{c9}\n ", Receipt::MAX_LEN, Receipt::new);
                    operation.receipt = Some(receipt);
                    operation.state = OperationState::Confirmed;
                }
                Record::Operation(operation)
            }
            RecordKind::TraceEntry => {
                let (id, run) = (
                    TraceId::mint(ids, self.draw()).expect("an id time inside the id range"),
                    RunId::mint(ids, self.draw()).expect("an id time inside the id range"),
                );
                let trace_kind = Self::label("conformance", TraceKind::new);
                let payload = PayloadRef::Stored(ContentHash::of(b"conformance"));
                let cost = Cost::from_billionths(7);
                let task = self.task().id;
                let mut entry = TraceEntry::new(
                    id,
                    task,
                    run,
                    trace_kind,
                    payload,
                    cost,
                    scope,
                    compartment,
                    at,
                );
                if full {
                    entry.kind = Self::long("conformance-", TraceKind::MAX_LEN, TraceKind::new);
                    let model = Self::long(" Model\n ", ModelVersion::MAX_LEN, ModelVersion::new);
                    entry.model_version = Some(model);
                    let instructions = Self::long(
                        " Instructions\n ",
                        InstructionVersion::MAX_LEN,
                        InstructionVersion::new,
                    );
                    entry.instruction_version = Some(instructions);
                    entry.cost = largest;
                    entry.payload_ref = PayloadRef::Fetchable {
                        locator: Self::long(" Locator \u{c9}\n ", Locator::MAX_LEN, Locator::new),
                        hash: ContentHash::of(b"fetchable"),
                    };
                    let trace = |mint: &mut Self| {
                        TraceId::mint(ids, mint.draw()).expect("an id time inside the id range")
                    };
                    let (first, cause, joined) = (trace(self), trace(self), trace(self));
                    let event =
                        EventId::mint(ids, self.draw()).expect("an id time inside the id range");
                    entry.trace = Some(first);
                    entry.cause = Cause::By(Key::TraceEntry(cause));
                    entry.inputs = vec![Key::TraceEntry(joined), Key::Event(event)];
                    entry.started_at = Some(Timestamp::from_millis(u64::MAX - 1));
                    entry.ended_at = Some(Timestamp::from_millis(u64::MAX));
                    entry.component = Some(Component::new(
                        Self::long("name-", ComponentName::MAX_LEN, ComponentName::new),
                        Self::long("version-", ComponentVersion::MAX_LEN, ComponentVersion::new),
                    ));
                    entry.outcome = Some(Outcome::failed(
                        FaultClass::InternalFault,
                        Self::long("code-", FaultCode::MAX_LEN, FaultCode::new),
                    ));
                }
                Record::TraceEntry(entry)
            }
            RecordKind::Subject => {
                let mut subject = self.subject();
                if full {
                    (subject.scope, subject.compartment) = (scope, compartment);
                    subject.kind = Self::long("finding-", SubjectKind::MAX_LEN, SubjectKind::new);
                    let short = Self::label(" Alias \u{c9}\n ", Alias::new);
                    let long = Self::long(" Alias\n ", Alias::MAX_LEN, Alias::new);
                    subject.aliases = vec![short.clone(), long, short];
                }
                Record::Subject(subject)
            }
            RecordKind::Link => {
                let (from, to) = (self.subject().id, self.subject().id);
                let link_kind = Self::label("conformance", LinkKind::new);
                let id = LinkId::mint(ids, self.draw()).expect("an id time inside the id range");
                let origin = Origin::Extractor;
                let mut link = Link::new(id, from, to, link_kind, origin, scope, compartment, at);
                if full {
                    link.origin = Origin::Owner;
                    link.kind = Self::long("conformance-", LinkKind::MAX_LEN, LinkKind::new);
                    link.evidence = self.evidence();
                    let commit = Self::long(" Commit\n ", CommitId::MAX_LEN, CommitId::new);
                    link.checked_commit = Some(commit);
                }
                Record::Link(link)
            }
            RecordKind::Claim => {
                let (id, subject) = (
                    ClaimId::mint(ids, self.draw()).expect("an id time inside the id range"),
                    self.subject().id,
                );
                let statement = if full {
                    Self::long(" Statement \u{c9}\n\0 ", Statement::MAX_LEN, Statement::new)
                } else {
                    Self::label("conformance", Statement::new)
                };
                let run = RunId::mint(ids, self.draw()).expect("an id time inside the id range");
                let mut claim =
                    Claim::new(id, subject, statement, run, full, scope, compartment, at);
                if full {
                    claim.evidence = self.evidence();
                    claim.state = ClaimState::Verified;
                }
                Record::Claim(claim)
            }
            RecordKind::SourceCursor => {
                let source = if full {
                    Self::long(&self.ascii(), SourceId::MAX_LEN, SourceId::new)
                } else {
                    Self::label(&self.text(), SourceId::new)
                };
                let mut cursor = SourceCursor::new(source, 1, scope, compartment, at);
                if full {
                    cursor.position = Position::new(u64::MAX).expect("a valid position");
                    cursor.checked_at = Some(Timestamp::from_millis(u64::MAX));
                    let failure = PortError::new(PortErrorKind::Refused, "conformance");
                    let failed_at = Timestamp::from_millis(u64::MAX - 1);
                    cursor.last_failure = Some(IntakeFailure::new(failed_at, failure));
                    cursor.stale_after_ms = u64::MAX;
                    cursor.pending_after_ms = u64::MAX - 3;
                    cursor.pending_alert_at = Some(Timestamp::from_millis(u64::MAX - 4));
                }
                Record::SourceCursor(cursor)
            }
            RecordKind::Note => {
                let id = NoteId::mint(ids, self.draw()).expect("an id time inside the id range");
                let mut note =
                    Note::new(id, ContentHash::of(b"conformance"), scope, compartment, at);
                if full {
                    let (first, second) = (self.subject().id, self.subject().id);
                    note.subjects = vec![second, first, second];
                    let mut sources = RecordKind::ALL.map(|kind| self.record(kind, false).key());
                    sources.reverse();
                    note.sources = sources.to_vec();
                    note.sources.push(sources[0].clone());
                }
                Record::Note(note)
            }
            RecordKind::Spend => {
                let key = ScopeId::mint(ids, self.draw()).expect("an id time inside the id range");
                let mut spend = Spend::new(key, compartment, at);
                if full {
                    let (first, second) = (correlation_id(self), correlation_id(self));
                    let last = Timestamp::from_millis(u64::MAX);
                    spend.settled = Cost::from_billionths(u64::MAX - 1);
                    spend.holds = vec![
                        Hold::new(second, largest, last),
                        Hold::new(first, Cost::from_billionths(3), at),
                    ];
                }
                Record::Spend(spend)
            }
            RecordKind::Connection => {
                let manifest = ContentHash::of(b"conformance");
                let (id, connector, version) = if full {
                    let head = format!("conformance-{:x}-{:x}-", at.as_millis(), self.draw());
                    (
                        Self::long(&head, ConnectionId::MAX_LEN, ConnectionId::new),
                        Self::long("connector-", ConnectorName::MAX_LEN, ConnectorName::new),
                        Self::long("version-", ConnectorVersion::MAX_LEN, ConnectorVersion::new),
                    )
                } else {
                    let id = format!("conformance-{:x}-{:x}", at.as_millis(), self.draw());
                    (
                        Self::label(&id, ConnectionId::new),
                        Self::label("conformance", ConnectorName::new),
                        Self::label("1", ConnectorVersion::new),
                    )
                };
                let mut connection =
                    Connection::new(id, connector, version, manifest, scope, compartment, at);
                if full {
                    let (first, second) = (
                        Self::long("credential-a-", CredentialRef::MAX_LEN, CredentialRef::new),
                        Self::long("credential-b-", CredentialRef::MAX_LEN, CredentialRef::new),
                    );
                    connection.definition = Some(ContentHash::of(b"definition"));
                    connection.credentials = vec![second.clone(), first, second];
                    connection.state = ConnectionState::Admitted;
                }
                Record::Connection(connection)
            }
        }
    }

    fn fresh_scope(&mut self) -> Scope {
        let id = ScopeId::mint(self.ids, self.draw()).expect("an id time inside the id range");
        let budget = Budget::capped_at(Cost::from_billionths(0));
        let own = CompartmentId::of(id);
        Scope::new(id, Authority::empty(), budget, own, self.at)
    }

    fn task(&mut self) -> Task {
        let id = TaskId::mint(self.ids, self.draw()).expect("an id time inside the id range");
        Task::new(id, Serves::Goal, self.scope, self.compartment, self.at)
    }

    fn subject(&mut self) -> Subject {
        let id = SubjectId::mint(self.ids, self.draw()).expect("an id time inside the id range");
        let kind = SubjectKind::new("finding").expect("a valid label");
        Subject::new(id, kind, self.scope, self.compartment, self.at)
    }

    fn event(&mut self) -> Event {
        let id = EventId::mint(self.ids, self.draw()).expect("an id time inside the id range");
        let source = Self::label("conformance", SourceId::new);
        let key = DeliveryKey::new(&self.text()).expect("a valid key");
        let kind = Self::label("conformance", EventKind::new);
        let payload = ContentHash::of(b"conformance");
        let delivery = DeliveryId::new(source, key);
        let (scope, compartment) = (self.scope, self.compartment);
        Event::new(id, delivery, kind, payload, scope, compartment, self.at)
    }

    fn twins(&mut self) -> (Task, Subject) {
        let (mut task, mut subject) = (self.task(), self.subject());
        let draw = self.draw();
        task.id = TaskId::mint(self.ids, draw).expect("an id time inside the id range");
        subject.id = SubjectId::mint(self.ids, draw).expect("an id time inside the id range");
        (task, subject)
    }

    fn siblings(&mut self) -> Vec<Record> {
        let (ids, draw) = (self.ids, self.draw());
        let text = format!("sibling-{:x}-{draw:x}", ids.as_millis());
        let kinds = RecordKind::ALL.into_iter();
        kinds
            .filter_map(|kind| {
                let mut record = self.record(kind, false);
                match &mut record {
                    Record::Scope(record) => record.id = ScopeId::mint(ids, draw)?,
                    Record::Event(record) => record.id = EventId::mint(ids, draw)?,
                    Record::Task(record) => record.id = TaskId::mint(ids, draw)?,
                    Record::Wait(record) => {
                        record.correlation_id = CorrelationId::mint(ids, draw)?;
                    }
                    Record::TraceEntry(record) => record.id = TraceId::mint(ids, draw)?,
                    Record::Subject(record) => record.id = SubjectId::mint(ids, draw)?,
                    Record::Link(record) => record.id = LinkId::mint(ids, draw)?,
                    Record::Claim(record) => record.id = ClaimId::mint(ids, draw)?,
                    Record::Note(record) => record.id = NoteId::mint(ids, draw)?,
                    Record::Spend(record) => record.scope = ScopeId::mint(ids, draw)?,
                    Record::SourceCursor(record) => record.source = SourceId::new(&text).ok()?,
                    Record::Connection(record) => record.id = ConnectionId::new(&text).ok()?,
                    Record::Operation(_) => return None,
                }
                Some(record)
            })
            .collect()
    }

    fn text_pair(&mut self) -> (Record, Record) {
        let text = format!("pair-{:x}-{:x}", self.ids.as_millis(), self.draw());
        let (mut cursor, mut connection) = (
            self.record(RecordKind::SourceCursor, false),
            self.record(RecordKind::Connection, false),
        );
        if let Record::SourceCursor(record) = &mut cursor {
            record.source = SourceId::new(&text).expect("a source");
        }
        if let Record::Connection(record) = &mut connection {
            record.id = ConnectionId::new(&text).expect("a label");
        }
        (cursor, connection)
    }
}

/// `touched` produces a changed record with the same key.
fn touched(record: &Record) -> Record {
    let mut record = record.clone();
    if let Record::Scope(scope) = &mut record {
        scope.name = Mint::label("touched", ScopeName::new);
        scope.aliases = AliasSet::new([Mint::label("Touched", Alias::new)]).expect("one alias");
        scope.purpose = match scope.purpose {
            Some(_) => None,
            None => Some(Mint::long("Touched", Purpose::MAX_LEN, Purpose::new)),
        };
        scope.state = match scope.state {
            ScopeState::Active => ScopeState::Archived,
            ScopeState::Archived => ScopeState::Active,
        };
        scope.paused_at = match scope.paused_at {
            Some(_) => None,
            None => Some(scope.created_at),
        };
    }
    if let Record::SourceCursor(cursor) = &mut record {
        cursor.pending_after_ms = cursor.pending_after_ms.wrapping_add(1);
        cursor.pending_alert_at = match cursor.pending_alert_at {
            Some(_) => None,
            None => Some(cursor.created_at),
        };
    }
    let created_at = match &mut record {
        Record::Scope(record) => &mut record.created_at,
        Record::Event(record) => &mut record.created_at,
        Record::Task(record) => &mut record.created_at,
        Record::Wait(record) => &mut record.created_at,
        Record::Operation(record) => &mut record.created_at,
        Record::TraceEntry(record) => &mut record.created_at,
        Record::Subject(record) => &mut record.created_at,
        Record::Link(record) => &mut record.created_at,
        Record::Claim(record) => &mut record.created_at,
        Record::SourceCursor(record) => &mut record.created_at,
        Record::Note(record) => &mut record.created_at,
        Record::Spend(record) => &mut record.created_at,
        Record::Connection(record) => &mut record.created_at,
    };
    *created_at = Timestamp::from_millis(created_at.as_millis().wrapping_add(1));
    record
}

fn states_the_fixtures_leave_out(record: &Record) -> Vec<Record> {
    match record.clone() {
        Record::Task(task) => [
            (TaskState::Waiting, (true, false, !task.woken)),
            (TaskState::Done, (false, true, task.woken)),
            (
                TaskState::Cancelled,
                (task.exposed, task.read_private, task.woken),
            ),
        ]
        .map(|(state, (exposed, read_private, woken))| {
            Record::Task(Task {
                state,
                exposed,
                read_private,
                woken,
                ..task.clone()
            })
        })
        .to_vec(),
        Record::Wait(wait) => [WaitState::TimedOut, WaitState::Cancelled]
            .map(|state| {
                Record::Wait(Wait {
                    state,
                    ..wait.clone()
                })
            })
            .to_vec(),
        Record::Operation(operation) => {
            let states = [
                OperationState::Dispatched,
                OperationState::Failed,
                OperationState::Unknown,
            ];
            states
                .map(|state| {
                    Record::Operation(Operation {
                        state,
                        ..operation.clone()
                    })
                })
                .to_vec()
        }
        Record::Claim(claim) => vec![Record::Claim(Claim {
            state: ClaimState::Disputed,
            ..claim
        })],
        Record::Link(link) => vec![Record::Link(Link {
            origin: Origin::Agent,
            ..link
        })],
        Record::Event(event) => vec![Record::Event(Event {
            delivered_by: DeliveredBy::Internal,
            ..event
        })],
        Record::TraceEntry(entry) => vec![
            Record::TraceEntry(TraceEntry {
                cause: Cause::Legacy,
                ..entry.clone()
            }),
            Record::TraceEntry(TraceEntry {
                outcome: Some(Outcome::Completed),
                ..entry
            }),
        ],
        Record::Connection(connection) => [ConnectionState::Suspended, ConnectionState::Revoked]
            .map(|state| {
                Record::Connection(Connection {
                    state,
                    ..connection.clone()
                })
            })
            .to_vec(),
        _ => Vec::new(),
    }
}

fn with_alias(subject: &Subject, alias: &str) -> Record {
    let mut subject = subject.clone();
    subject
        .aliases
        .push(Alias::new(alias).expect("a valid alias"));
    Record::Subject(subject)
}

#[track_caller]
fn get(store: &dyn RecordStore, key: &Key) -> Option<Versioned> {
    store.get(key).expect("get answers")
}

#[track_caller]
fn scan(store: &dyn RecordStore, kind: RecordKind) -> Vec<Versioned> {
    let rows = store.scan(kind).expect("scan answers");
    assert!(
        rows.iter().all(|row| row.record().kind() == kind),
        "a scan of {kind:?} returns its kind only"
    );
    assert!(
        rows.windows(2)
            .all(|pair| pair[0].record().key() < pair[1].record().key()),
        "a scan of {kind:?} returns each key once, in key order"
    );
    rows
}

#[track_caller]
fn holds(store: &dyn RecordStore, record: &Record, version: u64, rule: &str) {
    let row = Versioned::new(record.clone(), version);
    assert_eq!(get(store, &record.key()), Some(row), "{rule}");
}

#[track_caller]
fn absent(store: &dyn RecordStore, record: &Record, rule: &str) {
    assert_eq!(get(store, &record.key()), None, "{rule}");
}

#[track_caller]
fn scans(store: &dyn RecordStore, record: &Record, version: u64, rule: &str) {
    let row = Versioned::new(record.clone(), version);
    assert!(scan(store, record.kind()).contains(&row), "{rule}");
}

#[track_caller]
fn scans_none(store: &dyn RecordStore, record: &Record, rule: &str) {
    let key = record.key();
    let rows = scan(store, record.kind());
    assert!(rows.iter().all(|row| row.record().key() != key), "{rule}");
}

#[track_caller]
fn lands(store: &dyn RecordStore, transaction: Transaction, rule: &str) {
    assert_eq!(store.commit(transaction), Ok(()), "{rule}");
}

#[track_caller]
fn refused(store: &dyn RecordStore, transaction: Transaction, failure: CommitError, rule: &str) {
    assert_eq!(store.commit(transaction), Err(failure), "{rule}");
}

fn put_each<'a>(records: impl IntoIterator<Item = &'a Record>, expect: Expect) -> Transaction {
    records
        .into_iter()
        .fold(Transaction::new(), |transaction, record| {
            transaction.put(record.clone(), expect)
        })
}

fn put_all<'a>(records: impl IntoIterator<Item = &'a Record>) -> Transaction {
    put_each(records, Expect::Absent)
}

fn put(record: &Record, expect: Expect) -> Transaction {
    Transaction::new().put(record.clone(), expect)
}

#[track_caller]
fn put_new(store: &dyn RecordStore, record: &Record) {
    lands(
        store,
        put(record, Expect::Absent),
        "a put under Absent lands",
    );
}

fn token(value: u64) -> FencingToken {
    FencingToken::new(value).expect("a valid token")
}

fn with_token(task: &Task, value: u64) -> Record {
    let mut task = task.clone();
    task.fencing_token = token(value);
    Record::Task(task)
}

fn empty_reads(store: &dyn RecordStore, mint: &mut Mint) -> Task {
    let task = mint.task();
    let record = Record::Task(task.clone());
    let rule = "empty reads: a minted key holds nothing; a reused run or another writer took it";
    absent(store, &record, rule);
    for kind in RecordKind::ALL {
        let rows = scan(store, kind);
        assert!(
            rows.iter().all(|row| row.record().key() != record.key()),
            "empty reads: no scan returns a minted key"
        );
    }
    task
}

fn put_under_absent(store: &dyn RecordStore, first: Task) {
    let task = Record::Task(first.clone());
    put_new(store, &task);
    holds(store, &task, 1, "Absent stores version 1");
    let conflict = CommitError::Conflict(task.key());
    let transaction = put(&with_token(&first, 4), Expect::Absent);
    refused(
        store,
        transaction,
        conflict,
        "Absent conflicts on a held key",
    );
    holds(store, &task, 1, "a conflict changes nothing");
    let fence = Transaction::new().fence(first.id, token(4));
    let rule = "the fence refuses a wrong token on the first task the suite stores";
    refused(store, fence, CommitError::Fenced(first.id), rule);
}

fn put_under_version(store: &dyn RecordStore, mint: &mut Mint) {
    let first = mint.task();
    let held = Record::Task(first.clone());
    let conflict = CommitError::Conflict(held.key());
    put_new(store, &held);
    let second = with_token(&first, 1);
    let rule = "Version(1) lands on version 1";
    lands(store, put(&second, Expect::Version(1)), rule);
    holds(store, &second, 2, "Version(n) stores n + 1");
    let wide = Expect::Version(2 | 1 << 32);
    for stale in [Expect::Version(1), Expect::Version(3), wide, Expect::Absent] {
        let rule = format!("{stale:?} conflicts on version 2");
        refused(store, put(&held, stale), conflict.clone(), &rule);
    }
    holds(store, &second, 2, "a conflict changes nothing");
    let third = with_token(&first, 2);
    let rule = "Version(2) lands on version 2";
    lands(store, put(&third, Expect::Version(2)), rule);
    holds(store, &third, 3, "Version(n) stores n + 1 past version 2");
    let rule = "a replayed Version(2) conflicts on version 3";
    refused(store, put(&second, Expect::Version(2)), conflict, rule);
    holds(store, &third, 3, "a conflict changes nothing");
    let rule = "a put of the record the key holds lands";
    lands(store, put(&third, Expect::Version(3)), rule);
    holds(
        store,
        &third,
        4,
        "a put of the record the key holds stores n + 1",
    );
    for expect in [0, 1, u64::MAX].map(Expect::Version) {
        let probe = Record::Task(mint.task());
        let transaction = put(&probe, expect).put(held.clone(), Expect::Absent);
        let rule = format!("{expect:?} conflicts on an absent key");
        refused(
            store,
            transaction,
            CommitError::Conflict(probe.key()),
            &rule,
        );
        absent(store, &probe, "a conflict writes nothing");
    }
    holds(store, &third, 4, "a conflict changes nothing");
}

fn check_guards_a_key_it_does_not_write(store: &dyn RecordStore, mint: &mut Mint) {
    let subject = mint.subject();
    let checked = Record::Subject(subject.clone());
    put_new(store, &checked);
    let written = Record::Task(mint.task());
    let transaction = put(&written, Expect::Absent)
        .check(checked.key(), Expect::Version(1))
        .check(Record::Task(mint.task()).key(), Expect::Absent);
    lands(store, transaction, "passing checks let the put land");
    holds(store, &written, 1, "the put landed");
    holds(store, &checked, 1, "a check writes nothing");
    lands(store, Transaction::new(), "an empty transaction commits");
    let transaction = Transaction::new()
        .check(checked.key(), Expect::Version(1))
        .check(written.key(), Expect::Version(1));
    lands(
        store,
        transaction,
        "a transaction of passing guards commits",
    );
    holds(store, &checked, 1, "a guard-only commit writes nothing");
    holds(store, &written, 1, "a guard-only commit writes nothing");
    let wide = Expect::Version(1 | 1 << 32);
    for failing in [Expect::Version(2), Expect::Version(0), wide, Expect::Absent] {
        let refusal = Record::Task(mint.task());
        let transaction = put(&refusal, Expect::Absent).check(checked.key(), failing);
        let rule = format!("a check under {failing:?} fails on version 1");
        refused(
            store,
            transaction,
            CommitError::Conflict(checked.key()),
            &rule,
        );
        absent(store, &refusal, "a failed check stops the put");
        let alone = Transaction::new().check(checked.key(), failing);
        let rule = format!("a check alone under {failing:?} fails on version 1");
        refused(store, alone, CommitError::Conflict(checked.key()), &rule);
        let passing = Expect::Version(1);
        for (first, second) in [(passing, failing), (failing, passing)] {
            let refusal = Record::Task(mint.task());
            let transaction = put(&refusal, Expect::Absent)
                .check(checked.key(), first)
                .check(checked.key(), second);
            let rule = format!("two checks on one key are both judged: {first:?}, {second:?}");
            refused(
                store,
                transaction,
                CommitError::Conflict(checked.key()),
                &rule,
            );
            absent(store, &refusal, "a failed check stops the put");
        }
    }
    let (missing, refusal) = (Record::Task(mint.task()), Record::Task(mint.task()));
    for expect in [0, 1, u64::MAX].map(Expect::Version) {
        let transaction = put(&refusal, Expect::Absent).check(missing.key(), expect);
        let rule = format!("a check under {expect:?} fails on an absent key");
        refused(
            store,
            transaction,
            CommitError::Conflict(missing.key()),
            &rule,
        );
        absent(store, &refusal, "a failed check stops the put");
    }
    let renamed = with_alias(&subject, "renamed");
    lands(
        store,
        put(&renamed, Expect::Version(1)),
        "the checked key moves on",
    );
    let refusal = Record::Task(mint.task());
    let transaction = put(&refusal, Expect::Absent).check(checked.key(), Expect::Version(1));
    let rule = "a check under Version(1) fails on version 2";
    refused(
        store,
        transaction,
        CommitError::Conflict(checked.key()),
        rule,
    );
    absent(store, &refusal, "a failed check stops the put");
    holds(store, &renamed, 2, "a failed check changes nothing");
}

fn failed_guard_applies_nothing(store: &dyn RecordStore, mint: &mut Mint) {
    let held_task = mint.task();
    let held = Record::Task(held_task.clone());
    let other_held = Record::Subject(mint.subject());
    put_new(store, &held);
    put_new(store, &other_held);
    let (missing, later_missing) = (mint.task().id, mint.task().id);
    let changed = with_token(&held_task, 7);
    let fresh = [Record::Subject(mint.subject()), Record::Task(mint.task())];
    let (held_key, other_key) = (held.key(), other_held.key());
    let initial = FencingToken::INITIAL;
    let cases = [
        (
            "a failing check",
            put_all(&fresh).check(held_key.clone(), Expect::Version(2)),
            CommitError::Conflict(held_key.clone()),
        ),
        (
            "a failing put",
            put_all(&fresh).put(held.clone(), Expect::Version(2)),
            CommitError::Conflict(held_key.clone()),
        ),
        (
            "a failing fence before a failing check",
            put_all(&fresh)
                .fence(missing, initial)
                .check(held_key.clone(), Expect::Absent),
            CommitError::Fenced(missing),
        ),
        (
            "a failing check before a failing fence",
            put_all(&fresh)
                .check(held_key.clone(), Expect::Absent)
                .fence(missing, initial),
            CommitError::Conflict(held_key.clone()),
        ),
        (
            "two failing puts in list order",
            put_all(&fresh)
                .put(other_held.clone(), Expect::Version(9))
                .put(held.clone(), Expect::Version(9)),
            CommitError::Conflict(other_key.clone()),
        ),
        (
            "a failing put under Absent before a failing put under Version",
            put_all(&fresh)
                .put(held.clone(), Expect::Absent)
                .put(other_held.clone(), Expect::Version(9)),
            CommitError::Conflict(held_key.clone()),
        ),
        (
            "a failing fence before a failing check under Version",
            put_all(&fresh)
                .fence(missing, initial)
                .check(held_key.clone(), Expect::Version(2)),
            CommitError::Fenced(missing),
        ),
        (
            "a failing check under Absent before a failing check under Version",
            put_all(&fresh)
                .check(held_key.clone(), Expect::Absent)
                .check(other_key.clone(), Expect::Version(9)),
            CommitError::Conflict(held_key.clone()),
        ),
        (
            "a failing check before a failing put listed first",
            put(&held, Expect::Version(5)).check(fresh[0].key(), Expect::Version(1)),
            CommitError::Conflict(fresh[0].key()),
        ),
        (
            "a passing check before a failing check",
            put_all(&fresh)
                .check(held_key.clone(), Expect::Version(1))
                .check(other_key.clone(), Expect::Absent),
            CommitError::Conflict(other_key.clone()),
        ),
        (
            "a passing fence before a failing check",
            put_all(&fresh)
                .fence(held_task.id, initial)
                .check(held_key.clone(), Expect::Version(2)),
            CommitError::Conflict(held_key.clone()),
        ),
        (
            "a passing check before a failing fence",
            put_all(&fresh)
                .check(held_key.clone(), Expect::Version(1))
                .fence(missing, initial),
            CommitError::Fenced(missing),
        ),
        (
            "a passing fence before a failing fence",
            put_all(&fresh)
                .fence(held_task.id, initial)
                .fence(missing, initial),
            CommitError::Fenced(missing),
        ),
        (
            "two failing checks listed against key order",
            put_all(&fresh)
                .check(other_key.clone(), Expect::Absent)
                .check(held_key.clone(), Expect::Absent),
            CommitError::Conflict(other_key.clone()),
        ),
        (
            "two failing fences listed against id order",
            put_all(&fresh)
                .fence(later_missing, initial)
                .fence(missing, initial),
            CommitError::Fenced(later_missing),
        ),
        (
            "a stale fence beside a stale put of its task",
            put_all(&fresh)
                .fence(held_task.id, token(5))
                .put(changed.clone(), Expect::Version(2)),
            CommitError::Fenced(held_task.id),
        ),
        (
            "a passing check and a passing fence before a failing put",
            put_all(&fresh)
                .check(other_key.clone(), Expect::Version(1))
                .fence(held_task.id, initial)
                .put(held.clone(), Expect::Version(9)),
            CommitError::Conflict(held_key.clone()),
        ),
        (
            "a passing update before a failing put",
            put_all(&fresh)
                .put(changed.clone(), Expect::Version(1))
                .put(other_held.clone(), Expect::Version(9)),
            CommitError::Conflict(other_key.clone()),
        ),
        (
            "a passing update beside a failing check",
            put_all(&fresh)
                .put(changed, Expect::Version(1))
                .check(other_key, Expect::Absent),
            CommitError::Conflict(other_held.key()),
        ),
    ];
    let filled = || {
        (fresh.len()..TRANSACTION_BOUND - 1).fold(put_all(&fresh), |transaction, _| {
            transaction.check(held_key.clone(), Expect::Version(1))
        })
    };
    let last = [
        (
            "a failing check as the last entry of a transaction at the bound",
            filled().check(other_held.key(), Expect::Absent),
            CommitError::Conflict(other_held.key()),
        ),
        (
            "a failing fence as the last entry of a transaction at the bound",
            filled().fence(missing, initial),
            CommitError::Fenced(missing),
        ),
    ];
    for (label, transaction, failure) in cases.into_iter().chain(last) {
        let rule =
            format!("{label}: the first failure in guard order, then put order, is the result");
        refused(store, transaction, failure, &rule);
        let rule = format!("{label}: a failed commit applies nothing");
        for record in &fresh {
            absent(store, record, &rule);
            scans_none(store, record, &rule);
        }
        for record in [&held, &other_held] {
            holds(store, record, 1, &rule);
            scans(store, record, 1, &rule);
        }
    }
    let batch: Vec<Record> = (1..TRANSACTION_BOUND)
        .map(|_| Record::Subject(mint.subject()))
        .collect();
    let transaction = put_all(&batch).put(held.clone(), Expect::Version(9));
    let rule = "a failing put as the last entry of a transaction of puts at the bound";
    refused(store, transaction, CommitError::Conflict(held.key()), rule);
    for record in &batch {
        absent(store, record, rule);
    }
}

fn mixed_kinds_land_together(store: &dyn RecordStore, mint: &mut Mint) {
    let mut pairs: Vec<(RecordKind, Record, Record)> = Vec::new();
    for kind in RecordKind::ALL {
        let (plain, full) = (mint.record(kind, false), mint.record(kind, true));
        let (higher, lower) = if plain.key() > full.key() {
            (plain, full)
        } else {
            (full, plain)
        };
        assert!(
            higher.key() > lower.key(),
            "the first commit of a {kind:?} holds the higher key of its pair"
        );
        pairs.push((kind, higher, lower));
    }
    pairs.sort_by_key(|(_, higher, _)| Reverse(higher.key()));
    let missing = mint.task().id;
    let every = || put_all(pairs.iter().map(|(_, higher, _)| higher));
    let refusals = [
        (
            every().fence(missing, FencingToken::INITIAL),
            CommitError::Fenced(missing),
        ),
        (
            every().check(Key::Task(missing), Expect::Version(1)),
            CommitError::Conflict(Key::Task(missing)),
        ),
        (
            every().check(pairs[0].1.key(), Expect::Absent),
            CommitError::Invalid,
        ),
    ];
    for (transaction, failure) in refusals {
        let rule = format!("{failure:?} stops the puts of every kind");
        refused(store, transaction, failure, &rule);
        for (_, higher, _) in &pairs {
            absent(store, higher, &rule);
            scans_none(store, higher, &rule);
        }
    }
    let transaction = every();
    lands(
        store,
        transaction,
        "the first puts of every kind land together",
    );
    let mut lower: Vec<&Record> = pairs.iter().map(|(_, _, lower)| lower).collect();
    lower.sort_by_key(|record| Reverse(record.key()));
    lands(
        store,
        put_all(lower),
        "the later puts of every kind land together",
    );
    for (kind, higher, lower) in &pairs {
        let rows = scan(store, *kind);
        for record in [higher, lower] {
            assert_eq!(record.kind(), *kind, "a record reports its own kind");
            holds(store, record, 1, &format!("each {kind:?} landed"));
            let row = Versioned::new(record.clone(), 1);
            let rule = format!("one scan of {kind:?} returns the rows of both commits");
            assert!(rows.contains(&row), "{rule}");
        }
    }
    let records: Vec<&Record> = pairs
        .iter()
        .flat_map(|(_, higher, lower)| [higher, lower])
        .collect();
    let touched_rows: Vec<Record> = records.iter().map(|record| touched(record)).collect();
    let rule = "a changed put under Version(1) lands on every kind";
    lands(store, put_each(&touched_rows, Expect::Version(1)), rule);
    for (kind, _, _) in &pairs {
        let rows = scan(store, *kind);
        for record in touched_rows.iter().filter(|record| record.kind() == *kind) {
            holds(
                store,
                record,
                2,
                &format!("{kind:?} stores the changed record at version 2"),
            );
            let row = Versioned::new(record.clone(), 2);
            let rule = format!("one scan of {kind:?} reports both changed records at version 2");
            assert!(rows.contains(&row), "{rule}");
        }
    }
    for (record, now) in records.iter().zip(&touched_rows) {
        let kind = record.kind();
        let conflict = CommitError::Conflict(record.key());
        let versions = [0, 1, 3, u64::MAX].map(Expect::Version);
        for stale in versions.into_iter().chain([Expect::Absent]) {
            let rule = format!("{stale:?} conflicts on a {kind:?} at version 2");
            refused(store, put(record, stale), conflict.clone(), &rule);
            let check = Transaction::new().check(record.key(), stale);
            let rule = format!("a check under {stale:?} fails on a {kind:?} at version 2");
            refused(store, check, conflict.clone(), &rule);
        }
        let current = Expect::Version(2);
        let check = Transaction::new().check(record.key(), current);
        let rule = format!("a check under Version(2) passes on a {kind:?} at version 2");
        lands(store, check, &rule);
        let invalid = [
            put(now, current).put((*record).clone(), current),
            put(now, current).check(record.key(), current),
        ];
        for transaction in invalid {
            let rule = format!("two puts, or a check and a put, on one {kind:?} key are invalid");
            refused(store, transaction, CommitError::Invalid, &rule);
        }
        holds(
            store,
            now,
            2,
            &format!("a refused commit leaves the {kind:?} unchanged"),
        );
    }
    for now in &touched_rows {
        let (kind, mut version) = (now.kind(), 2);
        for state in states_the_fixtures_leave_out(now) {
            let rule = format!("a {kind:?} lands in a state its fixtures leave out");
            lands(store, put(&state, Expect::Version(version)), &rule);
            version += 1;
            let rule = format!("a {kind:?} keeps the state it was put in");
            holds(store, &state, version, &rule);
            scans(store, &state, version, &rule);
            if let Record::Task(task) = &state {
                let fence = Transaction::new().fence(task.id, task.fencing_token);
                lands(store, fence, "the fence passes on a task in any state");
                let near = task.fencing_token.get().checked_sub(1).unwrap_or(1);
                let fence = Transaction::new().fence(task.id, token(near));
                let rule = "the fence refuses a token beside the task's in any state";
                refused(store, fence, CommitError::Fenced(task.id), rule);
            }
            for stale in [Expect::Absent, Expect::Version(version - 1)] {
                let rule = format!("{stale:?} conflicts on a {kind:?} in any state");
                let conflict = CommitError::Conflict(now.key());
                refused(store, put(now, stale), conflict.clone(), &rule);
                let check = Transaction::new().check(now.key(), stale);
                refused(store, check, conflict, &rule);
            }
            holds(store, &state, version, "a conflict changes nothing");
        }
        if let Some(Record::Task(last)) = states_the_fixtures_leave_out(now).pop() {
            let flips = [
                Task {
                    exposed: !last.exposed,
                    ..last.clone()
                },
                Task {
                    exposed: !last.exposed,
                    read_private: !last.read_private,
                    ..last.clone()
                },
                Task {
                    exposed: !last.exposed,
                    read_private: !last.read_private,
                    woken: !last.woken,
                    ..last.clone()
                },
                Task {
                    exposed: !last.exposed,
                    read_private: !last.read_private,
                    ..last.clone()
                },
            ];
            let rule = "the first flip is the last state with exposed negated alone";
            assert_eq!(
                flips[0],
                Task {
                    exposed: !last.exposed,
                    ..last.clone()
                },
                "{rule}"
            );
            for flipped in flips.map(Record::Task) {
                let rule = "a Task keeps the facts of a put that leaves its state";
                lands(store, put(&flipped, Expect::Version(version)), rule);
                version += 1;
                holds(store, &flipped, version, rule);
                scans(store, &flipped, version, rule);
            }
        }
    }
    let (task, subject) = mint.twins();
    assert_eq!(
        task.id.to_bytes(),
        subject.id.to_bytes(),
        "the twins share id bits"
    );
    let (task, subject) = (Record::Task(task), Record::Subject(subject));
    put_new(store, &task);
    let rule = "a subject key is empty beside a task of the same id bits";
    absent(store, &subject, rule);
    scans_none(store, &subject, rule);
    let transaction = put(&subject, Expect::Absent).check(task.key(), Expect::Version(1));
    let rule = "a subject lands beside a check on the task of the same id bits";
    lands(store, transaction, rule);
    holds(
        store,
        &task,
        1,
        "a task keeps its row beside a subject of the same id bits",
    );
    holds(
        store,
        &subject,
        1,
        "a subject keeps its row beside a task of the same id bits",
    );
    scans(
        store,
        &task,
        1,
        "a task scan holds the task of shared id bits",
    );
    scans(
        store,
        &subject,
        1,
        "a subject scan holds the subject of shared id bits",
    );
    let (task, subject) = mint.twins();
    let (task, subject) = (Record::Task(task), Record::Subject(subject));
    let rule = "a task and a subject of the same id bits land in one commit";
    lands(store, put_all([&task, &subject]), rule);
    holds(store, &task, 1, rule);
    holds(store, &subject, 1, rule);
    let (first, mut second) = (mint.event(), mint.event());
    second.delivery_id = first.delivery_id.clone();
    let events = [Record::Event(first), Record::Event(second)];
    for event in &events {
        put_new(store, event);
    }
    for event in &events {
        let rule = "two events of one delivery id keep their own rows";
        holds(store, event, 1, rule);
    }
    for reversed in [false, true] {
        let mut siblings = mint.siblings();
        let rule = "ten kinds are keyed by an id, and two share one text";
        assert_eq!(siblings.len(), 12, "{rule}");
        let texts: Vec<Vec<u8>> = siblings
            .iter()
            .filter(|record| matches!(record, Record::SourceCursor(_) | Record::Connection(_)))
            .map(|record| record.key().to_bytes())
            .collect();
        assert_eq!(texts.len(), 2, "{rule}");
        assert_eq!(texts[0], texts[1], "{rule}");
        if reversed {
            siblings.reverse();
        }
        for (index, record) in siblings.iter().enumerate() {
            for later in &siblings[index..] {
                let rule =
                    "a key is empty beside rows of other kinds with the same id bits or text";
                absent(store, later, rule);
                scans_none(store, later, rule);
            }
            put_new(store, record);
        }
        for record in &siblings {
            let rule =
                "a row keeps its record beside rows of other kinds with the same id bits or text";
            holds(store, record, 1, rule);
            scans(store, record, 1, rule);
        }
        let mut text_rows = siblings
            .iter()
            .filter(|record| matches!(record, Record::SourceCursor(_) | Record::Connection(_)));
        let (Some(first), Some(peer)) = (text_rows.next(), text_rows.next()) else {
            unreachable!("the siblings hold two text rows")
        };
        let rule =
            "a versioned put of one text row leaves the row of the other kind and the same text";
        let changed = touched(first);
        lands(store, put(&changed, Expect::Version(1)), rule);
        holds(store, &changed, 2, rule);
        scans(store, &changed, 2, rule);
        holds(store, peer, 1, rule);
        scans(store, peer, 1, rule);
        let checks = Transaction::new()
            .check(peer.key(), Expect::Version(1))
            .check(changed.key(), Expect::Version(2));
        lands(store, checks, rule);
        let stale = Transaction::new().check(peer.key(), Expect::Version(2));
        refused(store, stale, CommitError::Conflict(peer.key()), rule);
        let stale = put(&touched(peer), Expect::Version(2));
        refused(store, stale, CommitError::Conflict(peer.key()), rule);
        holds(store, peer, 1, rule);
        holds(store, &changed, 2, rule);
    }
    let (cursor, connection) = mint.text_pair();
    let rule = "a source cursor and a connection of one text land in one commit";
    assert_eq!(
        cursor.key().to_bytes(),
        connection.key().to_bytes(),
        "{rule}"
    );
    lands(store, put_all([&cursor, &connection]), rule);
    holds(store, &cursor, 1, rule);
    holds(store, &connection, 1, rule);
    let (cursor, connection) = mint.text_pair();
    let rule = "a check on a source cursor lands beside a put of the connection of its text";
    put_new(store, &cursor);
    let mixed = Transaction::new()
        .check(cursor.key(), Expect::Version(1))
        .put(connection.clone(), Expect::Absent);
    lands(store, mixed, rule);
    holds(store, &cursor, 1, rule);
    scans(store, &cursor, 1, rule);
    holds(store, &connection, 1, rule);
    scans(store, &connection, 1, rule);
}

fn same_state_puts_keep_task_facts(store: &dyn RecordStore, mint: &mut Mint) {
    for full in [false, true] {
        let Record::Task(mut task) = mint.record(RecordKind::Task, full) else {
            unreachable!("the builder builds a task")
        };
        task.state = TaskState::Cancelled;
        put_new(store, &Record::Task(task.clone()));
        for version in [1, 2] {
            let before = (task.exposed, task.read_private);
            if version == 1 {
                task.exposed = !task.exposed;
            } else {
                task.read_private = !task.read_private;
            }
            let rule = "the put at version 1 flips exposed alone and the put at version 2 read_private alone";
            assert_eq!(
                (task.exposed != before.0, task.read_private != before.1),
                (version == 1, version == 2),
                "{rule}"
            );
            let flipped = Record::Task(task.clone());
            let rule = "a Task keeps the facts of a put that leaves its state";
            lands(store, put(&flipped, Expect::Version(version)), rule);
            holds(store, &flipped, version + 1, rule);
            scans(store, &flipped, version + 1, rule);
        }
    }
}

fn fence_passes_the_current_token_only(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    mint: &mut Mint,
) {
    let mut task = mint.task();
    task.lease_holder =
        Some(WorkerId::mint(mint.ids, mint.draw()).expect("an id time inside the id range"));
    task.lease_expires_at = Some(Timestamp::from_millis(0));
    task.state = TaskState::Running;
    let id = task.id;
    let base = with_token(&task, 2);
    put_new(store, &base);
    let raised = with_token(&task, 3);
    let far = [token(2 | 1 << 32), token(u64::MAX)];
    for stale in [FencingToken::INITIAL, token(1), token(3), far[0], far[1]] {
        let refusal = Record::Subject(mint.subject());
        let transaction = put(&refusal, Expect::Absent).fence(id, stale);
        let rule = format!("the fence refuses token {stale:?} against token 2");
        refused(store, transaction, CommitError::Fenced(id), &rule);
        absent(store, &refusal, "a failed fence applies nothing");
        for (first, second) in [(token(2), stale), (stale, token(2))] {
            let transaction = put(&refusal, Expect::Absent)
                .fence(id, first)
                .fence(id, second);
            let rule = format!("two fences on one task are both judged: {first:?}, {second:?}");
            refused(store, transaction, CommitError::Fenced(id), &rule);
            absent(store, &refusal, "a failed fence applies nothing");
        }
    }
    let transaction = put(&raised, Expect::Version(1)).fence(id, token(3));
    let rule = "the fence judges the stored token, not the token the commit puts";
    refused(store, transaction, CommitError::Fenced(id), rule);
    let transaction = put(&raised, Expect::Version(1)).fence(id, token(1));
    let rule = "a retired token is refused beside a task put at its current version";
    refused(store, transaction, CommitError::Fenced(id), rule);
    let transaction = put(&raised, Expect::Version(2)).fence(id, token(2));
    let rule = "a passing fence beside a stale task put conflicts on the task";
    refused(store, transaction, CommitError::Conflict(base.key()), rule);
    holds(store, &base, 1, "a failed commit leaves the task unchanged");
    let newcomer = mint.task();
    let incoming = Record::Task(newcomer.clone());
    let transaction = put(&incoming, Expect::Absent).fence(newcomer.id, FencingToken::INITIAL);
    let rule = "the fence refuses a task the same commit inserts";
    refused(store, transaction, CommitError::Fenced(newcomer.id), rule);
    absent(store, &incoming, "a failed fence applies nothing");
    let missing = mint.task().id;
    let transaction = Transaction::new().fence(missing, FencingToken::INITIAL);
    let rule = "the fence refuses an absent task";
    refused(store, transaction, CommitError::Fenced(missing), rule);
    let transaction = Transaction::new().fence(id, token(2));
    lands(
        store,
        transaction,
        "a fence alone on the current token commits",
    );
    let transaction = Transaction::new()
        .fence(id, token(2))
        .check(base.key(), Expect::Version(1));
    lands(store, transaction, "a fence and a check alone commit");
    holds(
        store,
        &base,
        1,
        "a fence-only commit leaves the task unchanged",
    );
    let beside = Record::Subject(mint.subject());
    let transaction = put(&beside, Expect::Absent).fence(id, token(2));
    let rule = "another handle's fence passes the current token of a lease at or past its deadline";
    lands(other, transaction, rule);
    holds(store, &beside, 1, "the fenced put landed");
    holds(store, &base, 1, "a passing fence leaves the task unchanged");
    let written = Record::Subject(mint.subject());
    let transaction = put(&written, Expect::Absent)
        .put(raised.clone(), Expect::Version(1))
        .fence(id, token(2));
    lands(store, transaction, "the fence passes the current token");
    holds(store, &written, 1, "the fenced put landed");
    holds(store, &raised, 2, "the token rose");
    let transaction = Transaction::new().fence(id, token(2));
    let rule = "the fence judges the token stored before the commit";
    refused(store, transaction, CommitError::Fenced(id), rule);
    let late = Record::Subject(mint.subject());
    let transaction = put(&late, Expect::Absent).fence(id, token(2));
    let rule = "a handle whose fence passed token 2 sees the raised token";
    refused(other, transaction, CommitError::Fenced(id), rule);
    absent(store, &late, "a failed fence applies nothing");
    let through = Record::Subject(mint.subject());
    let transaction = put(&through, Expect::Absent).fence(id, token(3));
    lands(
        other,
        transaction,
        "another handle's fence passes the raised token",
    );
    holds(store, &through, 1, "the fenced put landed");
}

fn unfenced_put_ignores_the_token(store: &dyn RecordStore, mint: &mut Mint) {
    for deadline in [u64::MAX, 0] {
        unfenced_put_replaces_a_lease(store, mint, deadline);
    }
    let task = mint.task();
    let initial = with_token(&task, 6);
    put_new(store, &initial);
    holds(store, &initial, 1, "the unleased task starts at token 6");
    let lowered = with_token(&task, 1);
    let beside = Record::Subject(mint.subject());
    let transaction = put(&lowered, Expect::Version(1)).put(beside.clone(), Expect::Absent);
    lands(store, transaction, "an unfenced put ignores the token");
    holds(store, &lowered, 2, "the put landed");
    holds(store, &beside, 1, "the put landed");
}

fn unfenced_put_replaces_a_lease(store: &dyn RecordStore, mint: &mut Mint, deadline: u64) {
    let mut task = mint.task();
    task.lease_holder =
        Some(WorkerId::mint(mint.ids, mint.draw()).expect("an id time inside the id range"));
    task.lease_expires_at = Some(Timestamp::from_millis(deadline));
    task.state = TaskState::Running;
    put_new(store, &with_token(&task, 6));
    let mut taken = task.clone();
    taken.lease_holder =
        Some(WorkerId::mint(mint.ids, mint.draw()).expect("an id time inside the id range"));
    taken.lease_expires_at = Some(Timestamp::from_millis(deadline ^ 1));
    let lowered = with_token(&taken, 1);
    let beside = Record::Subject(mint.subject());
    let transaction = put(&lowered, Expect::Version(1)).put(beside.clone(), Expect::Absent);
    let rule = format!(
        "an unfenced put replaces the token, holder and deadline of a lease until {deadline}"
    );
    lands(store, transaction, &rule);
    holds(store, &lowered, 2, "the put landed");
    holds(store, &beside, 1, "the put landed");
    let refusal = Record::Subject(mint.subject());
    let transaction = put(&refusal, Expect::Absent).fence(task.id, token(6));
    let rule = "after an unfenced put the replaced token is refused";
    refused(store, transaction, CommitError::Fenced(task.id), rule);
    absent(store, &refusal, "a failed fence applies nothing");
    let after = Record::Subject(mint.subject());
    let transaction = put(&after, Expect::Absent).fence(task.id, token(1));
    lands(
        store,
        transaction,
        "after an unfenced put its token passes the fence",
    );
    holds(store, &after, 1, "the fenced put landed");
    let raised = with_token(&task, 9);
    let rule = "a single unfenced put raises the token and replaces the lease again";
    lands(store, put(&raised, Expect::Version(2)), rule);
    holds(store, &raised, 3, "the raised token is stored");
    let refusal = Record::Subject(mint.subject());
    let transaction = put(&refusal, Expect::Absent).fence(task.id, token(1));
    let rule = "after an unfenced raise the previous token is refused";
    refused(store, transaction, CommitError::Fenced(task.id), rule);
    absent(store, &refusal, "a failed fence applies nothing");
    let after = Record::Subject(mint.subject());
    let transaction = put(&after, Expect::Absent).fence(task.id, token(9));
    lands(
        store,
        transaction,
        "after an unfenced raise the raised token passes the fence",
    );
    holds(store, &after, 1, "the fenced put landed");
}

fn scan_returns_one_kind_in_key_order(store: &dyn RecordStore, mint: &mut Mint) {
    let mut subjects: Vec<Record> = (0..4).map(|_| Record::Subject(mint.subject())).collect();
    subjects.sort_by_key(Record::key);
    let task = Record::Task(mint.task());
    let transaction = put_all([&subjects[3], &subjects[2]]);
    lands(store, transaction, "the scan's first records land");
    let transaction = put_all([&subjects[1], &subjects[0], &task]);
    lands(store, transaction, "the scan's later records land");
    let rows = scan(store, RecordKind::Subject);
    for record in &subjects {
        assert!(
            rows.contains(&Versioned::new(record.clone(), 1)),
            "a scan returns the rows of every earlier commit"
        );
    }
    scans(store, &task, 1, "the task scan holds the task");
    let stem = mint.text();
    let mut cursors: Vec<Record> = ["B", "a", "a ", "aa", "b"]
        .into_iter()
        .map(|suffix| {
            let source = SourceId::new(&format!("{stem}{suffix}")).expect("a valid source");
            let (scope, compartment) = (mint.scope, mint.compartment);
            Record::SourceCursor(SourceCursor::new(source, 1, scope, compartment, mint.at))
        })
        .collect();
    cursors.sort_by_key(|record| Reverse(record.key()));
    let rule = "cursors that differ by case, by length and by a space at the end land";
    lands(store, put_all(&cursors), rule);
    for record in &cursors {
        holds(store, record, 1, "a cursor key keeps its case");
        scans(store, record, 1, "a cursor scan orders keys by their bytes");
    }
    let source = SourceId::new(&stem).expect("a valid source");
    let opening = SourceCursor::new(source, 1, mint.scope, mint.compartment, mint.at);
    let opening = Record::SourceCursor(opening);
    let rule = "a cursor key that opens the stored keys holds nothing";
    absent(store, &opening, rule);
    scans_none(store, &opening, rule);
}

fn two_handles_share_records(store: &dyn RecordStore, other: &dyn RecordStore, mint: &mut Mint) {
    let first_task = mint.task();
    let first = Record::Task(first_task.clone());
    put_new(store, &first);
    scans(
        other,
        &first,
        1,
        "the other handle scans the first handle's write",
    );
    holds(other, &first, 1, "the other handle reads it");
    let second_subject = mint.subject();
    let second = Record::Subject(second_subject.clone());
    put_new(other, &second);
    scans(
        store,
        &second,
        1,
        "the first handle scans the other handle's write",
    );
    holds(store, &second, 1, "the first handle reads it");
    let rule = "the other handle conflicts on the first handle's write";
    refused(
        other,
        put(&first, Expect::Absent),
        CommitError::Conflict(first.key()),
        rule,
    );
    holds(store, &first, 1, "the first handle reads its own write");
    let moved = with_token(&first_task, 5);
    let rule = "the other handle writes under the version";
    lands(other, put(&moved, Expect::Version(1)), rule);
    let conflict = CommitError::Conflict(first.key());
    let stale = put(&with_token(&first_task, 6), Expect::Version(1));
    let rule = "a handle that read version 1 conflicts after the peer's update";
    refused(store, stale, conflict.clone(), rule);
    let side = Record::Subject(mint.subject());
    let stale = put(&side, Expect::Absent).check(first.key(), Expect::Version(1));
    let rule = "a stale check from a handle that read version 1 conflicts";
    refused(store, stale, conflict, rule);
    absent(other, &side, "a failed check applies nothing");
    holds(
        store,
        &moved,
        2,
        "the first handle reads the other handle's update",
    );
    scans(
        store,
        &moved,
        2,
        "a scan reports the stored record and version",
    );
    let renamed = with_alias(&second_subject, "renamed");
    let rule = "the other handle updates a row the first handle read";
    lands(other, put(&renamed, Expect::Version(1)), rule);
    let rule = "the first handle scans the update of a row it read before";
    scans(store, &renamed, 2, rule);
    let rule = "the first handle reads the update of a row it read before";
    holds(store, &renamed, 2, rule);
    scans(other, &moved, 2, "the other handle scans its own update");
    holds(other, &moved, 2, "the other handle reads its own update");
    let again = with_token(&first_task, 8);
    let rule = "the first handle updates a row the other handle read";
    lands(store, put(&again, Expect::Version(2)), rule);
    holds(
        other,
        &again,
        3,
        "the other handle reads the first handle's update",
    );
    scans(
        other,
        &again,
        3,
        "the other handle scans the first handle's update",
    );
    let late = Record::Subject(mint.subject());
    absent(store, &late, "the first handle reads a key as absent");
    put_new(other, &late);
    let rule = "a handle that read a key as absent reads the peer's insert";
    holds(store, &late, 1, rule);
}

fn now_never_goes_back(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    opening: (Timestamp, Timestamp),
) -> Timestamp {
    let first = store.now().expect("now answers");
    let second = store.now().expect("now answers");
    let third = other.now().expect("now answers");
    let fourth = store.now().expect("now answers");
    assert!(opening.0 <= opening.1, "now never goes back across handles");
    assert!(
        opening.1 <= first,
        "now never goes back across the suite's commits"
    );
    assert!(first <= second, "now never goes back");
    assert!(second <= third, "now never goes back across handles");
    assert!(third <= fourth, "now never goes back across handles");
    fourth
}

fn invalid_transaction_is_refused(store: &dyn RecordStore, mint: &mut Mint) {
    let held_subject = mint.subject();
    let held = Record::Subject(held_subject.clone());
    put_new(store, &held);
    let held_again = with_alias(&held_subject, "again");
    let fenced = mint.task();
    put_new(store, &Record::Task(fenced.clone()));
    let missing = mint.task().id;
    let duplicate_task = mint.task();
    let duplicate = Record::Task(duplicate_task.clone());
    let twin = with_token(&duplicate_task, 4);
    let check_on_put = Record::Subject(mint.subject());
    let mut subjects = |count: usize| -> Vec<Record> {
        (0..count)
            .map(|_| Record::Subject(mint.subject()))
            .collect()
    };
    let checks = |transaction: Transaction, count: usize| {
        (0..count).fold(transaction, |transaction, _| {
            transaction.check(held.key(), Expect::Version(1))
        })
    };
    let fence = |records: &[Record]| put_all(records).fence(fenced.id, FencingToken::INITIAL);
    let puts_only = subjects(TRANSACTION_BOUND + 1);
    let mixed = subjects(TRANSACTION_BOUND / 2);
    let failing = subjects(TRANSACTION_BOUND - 1);
    let unfenced = subjects(TRANSACTION_BOUND / 2);
    let over = [
        (put_all(&puts_only), &puts_only),
        (
            checks(Transaction::new(), TRANSACTION_BOUND + 1),
            &Vec::new(),
        ),
        (
            checks(put_all(&unfenced), TRANSACTION_BOUND / 2 + 1),
            &unfenced,
        ),
        (checks(fence(&mixed), TRANSACTION_BOUND / 2), &mixed),
        (fence(&failing).check(held.key(), Expect::Absent), &failing),
    ];
    for (transaction, records) in over {
        assert_eq!(
            transaction.len(),
            TRANSACTION_BOUND + 1,
            "one entry past the bound"
        );
        let rule = "more than the bound of guards and puts is invalid, before any guard";
        refused(store, transaction, CommitError::Invalid, rule);
        for record in records {
            absent(store, record, "an invalid transaction applies nothing");
        }
    }
    let invalid = [
        put_all([&duplicate, &duplicate]),
        put_all([&duplicate, &twin]),
        put_all([&check_on_put]).check(check_on_put.key(), Expect::Absent),
        put_all([&check_on_put]).check(check_on_put.key(), Expect::Version(3)),
        put_all([&duplicate, &twin]).check(held.key(), Expect::Absent),
        put_all([&duplicate, &twin]).fence(missing, FencingToken::INITIAL),
        put_all([&duplicate, &twin]).put(held.clone(), Expect::Version(9)),
        put_all([&check_on_put])
            .check(held.key(), Expect::Absent)
            .check(check_on_put.key(), Expect::Absent),
        put_all([&check_on_put])
            .check(check_on_put.key(), Expect::Absent)
            .check(held.key(), Expect::Version(1)),
        fence(std::slice::from_ref(&check_on_put)).check(check_on_put.key(), Expect::Absent),
        put_all(mixed.iter().chain([&duplicate, &check_on_put, &twin])),
        put_each([&held, &held_again], Expect::Version(1)),
        put(&held, Expect::Version(1)).put(held_again.clone(), Expect::Absent),
        put(&held_again, Expect::Version(1)).check(held.key(), Expect::Version(1)),
    ];
    for transaction in invalid {
        let rule = "two puts on one key, or a check on a put key, are invalid before any guard";
        refused(store, transaction, CommitError::Invalid, rule);
        absent(store, &duplicate, "an invalid transaction applies nothing");
        absent(
            store,
            &check_on_put,
            "an invalid transaction applies nothing",
        );
        holds(store, &held, 1, "an invalid transaction applies nothing");
    }
    let full = subjects(TRANSACTION_BOUND - 3);
    let transaction = checks(fence(&full), 2);
    assert_eq!(transaction.len(), TRANSACTION_BOUND, "exactly the bound");
    let rule = "exactly the bound of guards and puts lands, a fence and a repeated check included";
    lands(store, transaction, rule);
    let rule = "exactly the bound of guards alone lands";
    lands(store, checks(Transaction::new(), TRANSACTION_BOUND), rule);
    const LARGEST_PAGE: usize = 1_000;
    let mut many = full;
    while many.len() <= LARGEST_PAGE {
        let batch = subjects(TRANSACTION_BOUND);
        lands(store, put_all(&batch), "the bound of puts alone lands");
        many.extend(batch);
    }
    let rows = scan(store, RecordKind::Subject);
    for record in &many {
        holds(store, record, 1, "the bound's puts landed");
        let rule = "a scan returns every row of its kind, past a page of 1,000 rows";
        assert!(rows.contains(&Versioned::new(record.clone(), 1)), "{rule}");
    }
}

/// The caller supplies three distinct handles over the same records: `store`, `other`, and `stopped`. `stopped`
/// refuses every commit. The suite mints every key, source, delivery key, correlation id and task id it reads by
/// from `store`'s clock and `run`, as [`conformance`] does. Callers use a unique `run` for each call across both
/// suites on the same store. The store may contain rows whose keys and indexed values differ from those the suite
/// mints, and only the suite commits to the store during the call. `conformance_indexed` writes only under the
/// minted keys, leaves its rows in the store, and runs on one thread.
///
/// # Panics
///
/// The suite panics if two of the three references share a data address or when a rule first fails.
pub fn conformance_indexed(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    stopped: &dyn RecordStore,
    run: u64,
) {
    let [store_at, other_at, stopped_at] = [store, other, stopped].map(std::ptr::from_ref);
    let distinct = !std::ptr::addr_eq(store_at, other_at)
        && !std::ptr::addr_eq(store_at, stopped_at)
        && !std::ptr::addr_eq(other_at, stopped_at);
    let rule = "the store, the other handle and the stopped handle have three data addresses";
    assert!(distinct, "{rule}");
    let mut mint = Mint::new(store.now().expect("now answers"), run);
    event_found_by_delivery(store, other, &mut mint);
    least_key_wins_one_delivery(store, &mut mint);
    pending_summary_counts_one_source(store, &mut mint);
    let events = correlation_fixture(store, &mut mint);
    let waits = task_fixture(store, &mut mint);
    pending_events_come_in_key_order(store, &events);
    open_waits_come_in_key_order(store, &waits);
    settled_records_leave_their_reads(store, other, &mut mint);
    pages_hold_each_record_once(store, other, &[&events, &waits]);
    entries_hold_their_records(store, other, &mut mint, [&events, &waits]);
    unknown_schema_version_is_invalid(store, &mut mint);
    body_at_the_bound_lands(store, &mut mint);
    scan_orders_ids_of_two_times(store, &mut mint);
    now_after_a_commit_on_another_handle(store, other, &mut mint);
    source_holds_its_rules(store, other, stopped, &mut mint);
    pending_of_holds_its_rules(store, other, stopped, &mut mint, &events);
}

fn delivery(source: &str, key: &str) -> DeliveryId {
    DeliveryId::new(
        source_id(source),
        DeliveryKey::new(key).expect("a valid key"),
    )
}

fn source_id(text: &str) -> SourceId {
    SourceId::new(text).expect("a valid source")
}

#[track_caller]
fn by_delivery(store: &dyn RecordStore, delivery: &DeliveryId) -> Option<Versioned> {
    store
        .event_by_delivery(delivery)
        .expect("the delivery read answers")
}

#[track_caller]
fn summary(store: &dyn RecordStore, source: &SourceId) -> PendingSummary {
    store
        .pending_event_summary(source)
        .expect("the summary answers")
}

fn summary_of(count: usize, oldest: Option<u64>) -> PendingSummary {
    PendingSummary::new(count, oldest.map(Timestamp::from_millis)).expect("a valid summary")
}

fn with_schema(record: &Record, version: SchemaVersion) -> Record {
    let mut record = record.clone();
    let schema_version = match &mut record {
        Record::Scope(record) => &mut record.schema_version,
        Record::Event(record) => &mut record.schema_version,
        Record::Task(record) => &mut record.schema_version,
        Record::Wait(record) => &mut record.schema_version,
        Record::Operation(record) => &mut record.schema_version,
        Record::TraceEntry(record) => &mut record.schema_version,
        Record::Subject(record) => &mut record.schema_version,
        Record::Link(record) => &mut record.schema_version,
        Record::Claim(record) => &mut record.schema_version,
        Record::SourceCursor(record) => &mut record.schema_version,
        Record::Note(record) => &mut record.schema_version,
        Record::Spend(record) => &mut record.schema_version,
        Record::Connection(record) => &mut record.schema_version,
    };
    *schema_version = version;
    record
}

fn correlation_id(mint: &mut Mint) -> CorrelationId {
    CorrelationId::mint(mint.ids, mint.draw()).expect("an id time inside the id range")
}

fn wait_of(mint: &mut Mint, task: TaskId, state: WaitState) -> Wait {
    let id = correlation_id(mint);
    let (trigger, cancel) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let (scope, compartment, at) = (mint.scope, mint.compartment, mint.at);
    let mut wait = Wait::new(id, task, trigger, at, cancel, scope, compartment, at);
    wait.state = state;
    wait
}

fn two_times(mint: &Mint) -> (Timestamp, Timestamp) {
    let later = mint.ids.as_millis().max(1);
    (
        Timestamp::from_millis(later - 1),
        Timestamp::from_millis(later),
    )
}

/// `id_parts` returns the id's 48-bit timestamp in milliseconds, and a `u128` whose high 80 bits hold the id's
/// random bits and whose low 48 bits are zero.
fn id_parts(key: &Key) -> (u64, u128) {
    let bytes = key.to_bytes().try_into().expect("a key of a 16-byte id");
    let id = u128::from_be_bytes(bytes);
    (
        u64::try_from(id >> 80).expect("48 bits of milliseconds"),
        id << 48,
    )
}

fn seam(paged: &Paged) -> ([u64; 2], std::cmp::Ordering) {
    let [(last_ms, last_draw), (next_ms, next_draw)] =
        [PAGE_BOUND - 1, PAGE_BOUND].map(|place| id_parts(&paged.rows[place].record().key()));
    ([last_ms, next_ms], next_draw.cmp(&last_draw))
}

struct Deliveries {
    stem: String,
    tail: String,
    shared: String,
    events: Vec<Event>,
}

/// The ids `("ab", "c")` and `("a", "bc")` join to one text, and the last two events share one delivery key
/// under the sources ending in `"ab"` and `"a"`. Each source includes the minted stem. The first two keys include
/// the minted tail, and the shared key is a minted text of its own.
///
/// The fixture covers delivery reads for task-bound `Pending` and `Handled` events.
fn delivery_fixture(mint: &mut Mint) -> Deliveries {
    let (stem, tail, shared) = (mint.text(), mint.text(), mint.text());
    let ids = [
        ("ab", format!("c{tail}")),
        ("a", format!("bc{tail}")),
        ("ab", shared.clone()),
        ("a", shared.clone()),
    ];
    let events = ids.map(|(source, key)| {
        let mut event = mint.event();
        event.delivery_id = delivery(&format!("{stem}{source}"), &key);
        event
    });
    let [first, second, third, mut fourth] = events;
    fourth.status = EventStatus::Handled;
    let events = vec![first, claimed(mint, second), third, claimed(mint, fourth)];
    Deliveries {
        stem,
        tail,
        shared,
        events,
    }
}

/// [`index_entries`] produces the same delivery, source and correlation entries for `event` before and after
/// `claimed` changes its `subjects`, `task`, `scope`, and `compartment`; a `Pending` event also gains the
/// [`IndexEntry::PendingEventTask`] entry of the task it binds.
fn claimed(mint: &mut Mint, mut event: Event) -> Event {
    let (own, other) = (mint.fresh_scope().id, mint.fresh_scope().id);
    (event.scope, event.compartment) = (own, CompartmentId::of(other));
    let subject = mint.subject().id;
    event.subjects = vec![subject, subject];
    event.task = Some(mint.task().id);
    event
}

/// `longest_text` pads the result to `SourceId::MAX_LEN` bytes, including the UTF-8 bytes of `last`.
fn longest_text(head: &str, last: char) -> String {
    let fill = "x".repeat(SourceId::MAX_LEN - head.len() - 1 - last.len_utf8());
    format!("{head}\0{fill}{last}")
}

/// `unknown` pairs each variant of a stored delivery id with its lookup assertion message.
struct Neighbors {
    stored: Vec<Event>,
    unknown: Vec<(DeliveryId, &'static str)>,
}

fn neighbor_fixture(mint: &mut Mint) -> Neighbors {
    let rule = "a source and a delivery key share one length bound";
    assert_eq!(SourceId::MAX_LEN, DeliveryKey::MAX_LEN, "{rule}");
    let (source, key) = (mint.text(), mint.text());
    let mut long = mint.event();
    long.delivery_id = delivery(&longest_text(&source, 'z'), &longest_text(&key, 'z'));
    let split_source = format!("{}\0:/|,;=\t\n.#&+_~@", mint.text());
    let split_key = mint.text();
    let mut split = mint.event();
    split.delivery_id = delivery(&split_source, &split_key);
    let last_byte = "a delivery id that differs from a stored one in the last byte of a text";
    let joined = "a delivery id that joins to a stored id's text around one character";
    let shorter = "a delivery id that lacks the last character of a stored text";
    let mut unknown = vec![
        (
            delivery(&longest_text(&source, 'y'), &longest_text(&key, 'z')),
            last_byte,
        ),
        (
            delivery(&longest_text(&source, 'z'), &longest_text(&key, 'y')),
            last_byte,
        ),
        (
            delivery(&split_source[..split_source.len() - 1], &split_key),
            shorter,
        ),
        (
            delivery(&split_source, &split_key[..split_key.len() - 1]),
            shorter,
        ),
    ];
    for (at, mark) in split_source.char_indices().skip(1) {
        let (head, rest) = (&split_source[..at], &split_source[at + mark.len_utf8()..]);
        let moved = delivery(head, &format!("{rest}{mark}{split_key}"));
        unknown.push((moved, joined));
    }
    Neighbors {
        stored: vec![long, split],
        unknown,
    }
}

fn event_found_by_delivery(store: &dyn RecordStore, other: &dyn RecordStore, mint: &mut Mint) {
    let Deliveries {
        stem,
        tail,
        shared,
        mut events,
    } = delivery_fixture(mint);
    let neighbors = neighbor_fixture(mint);
    let correlation = correlation_id(mint);
    events[0].correlation_id = Some(correlation);
    let source = events[0].delivery_id.source().clone();
    let task = mint.task().id;
    let wait = Record::Wait(wait_of(mint, task, WaitState::Open));
    let (by_correlation, of_task) = (PagedRead::Correlation(correlation), PagedRead::Task(task));
    let limit = PageLimit::MAX;
    let rule = "the other handle reads each selector as a miss before the commit";
    for event in &events {
        assert_eq!(by_delivery(other, &event.delivery_id), None, "{rule}");
    }
    assert_eq!(summary(other, &source), summary_of(0, None), "{rule}");
    assert!(by_correlation.page(other, None, limit).is_empty(), "{rule}");
    assert!(of_task.page(other, None, limit).is_empty(), "{rule}");
    let mut records: Vec<Record> = events.iter().cloned().map(Record::Event).collect();
    records.push(wait.clone());
    records.extend(neighbors.stored.iter().cloned().map(Record::Event));
    let conflicting = Record::Task(mint.task());
    let failing = put_all(&records).put(conflicting.clone(), Expect::Version(1));
    let rule = "the delivery read's records beside a put that conflicts are refused";
    refused(
        store,
        failing,
        CommitError::Conflict(conflicting.key()),
        rule,
    );
    let rule = "a refused commit adds no record to an indexed read";
    for event in &events {
        assert_eq!(by_delivery(store, &event.delivery_id), None, "{rule}");
    }
    assert_eq!(summary(store, &source), summary_of(0, None), "{rule}");
    assert!(by_correlation.page(store, None, limit).is_empty(), "{rule}");
    assert!(of_task.page(store, None, limit).is_empty(), "{rule}");
    lands(store, put_all(&records), "the delivery read's events land");
    let rule = "the other handle reads each match after a commit through the first";
    let open = vec![Versioned::new(wait, 1)];
    assert_eq!(of_task.page(other, None, limit), open, "{rule}");
    let first = vec![Versioned::new(records[0].clone(), 1)];
    assert_eq!(by_correlation.page(other, None, limit), first, "{rule}");
    let two = summary_of(2, Some(mint.at.as_millis()));
    assert_eq!(summary(other, &source), two, "{rule}");
    for (event, record) in events.iter().zip(&records).rev() {
        let row = Versioned::new(record.clone(), 1);
        let rule = "an event is found by its delivery id through the other handle after a commit";
        assert_eq!(by_delivery(other, &event.delivery_id), Some(row), "{rule}");
    }
    let unknown = [
        delivery(&format!("{stem}abc"), &tail),
        delivery(&stem, &format!("abc{tail}")),
        delivery(&format!("{stem}a"), &format!("c{tail}")),
        delivery(&format!("{stem}ab"), &format!("bc{tail}")),
        delivery(&stem, &shared),
        delivery(
            &format!("{stem}ab").to_ascii_uppercase(),
            &format!("c{tail}"),
        ),
        delivery(
            &format!("{stem}ab"),
            &format!("c{tail}").to_ascii_uppercase(),
        ),
        delivery(&format!("{stem}ab "), &format!("c{tail}")),
        delivery(&format!("{stem}ab"), &format!("c{tail} ")),
        delivery(&format!(" {stem}ab"), &format!("c{tail}")),
        delivery(&format!("{stem}ab"), &format!(" c{tail}")),
        delivery(&format!("{stem}ab\0"), &format!("c{tail}")),
        delivery(&format!("{stem}ab"), &format!("c{tail}\0")),
        delivery(&format!("c{tail}"), &format!("{stem}ab")),
        delivery(&decomposed(&format!("{stem}ab")), &format!("c{tail}")),
        delivery(&format!("{stem}ab"), &decomposed(&format!("c{tail}"))),
        delivery(&mint.text(), &mint.text()),
    ];
    for delivery in &unknown {
        let rule = "an unknown delivery id finds no event";
        assert_eq!(by_delivery(other, delivery), None, "{rule}");
    }
    for event in &neighbors.stored {
        let row = Versioned::new(Record::Event(event.clone()), 1);
        let rule =
            "an event whose delivery id holds texts at the length bound or separators is found";
        assert_eq!(by_delivery(other, &event.delivery_id), Some(row), "{rule}");
    }
    for (delivery, what) in &neighbors.unknown {
        let found = by_delivery(other, delivery);
        assert_eq!(found, None, "{what} finds no event");
    }
}

fn decomposed(text: &str) -> String {
    let rule = "the minted text holds the accented letter";
    assert!(text.contains('\u{c9}'), "{rule}");
    text.replace('\u{c9}', "E\u{301}")
}

/// The greatest key takes the later id time and the smallest draw, and the two lesser keys share the earlier id
/// time, the greater of them put first, so draw order and put order differ from key order. The least key's
/// `created_at` lies between the other two, so once all three are stored neither the oldest nor the newest event
/// holds the least key. A fourth event of the earlier id time is inserted after the least key with a greater key
/// than both of that millisecond, so the latest insert of the delivery id holds a key above the least.
fn least_key_wins_one_delivery(store: &dyn RecordStore, mint: &mut Mint) {
    let shared = delivery(&mint.text(), &mint.text());
    let (earlier, later) = two_times(mint);
    let plan = [(later, 2_000), (earlier, 5_000), (earlier, 9_000)];
    let [mut high, mut low, middle] = plan.map(|(at, created)| Event {
        id: EventId::mint(at, mint.draw()).expect("an id time inside the id range"),
        delivery_id: shared.clone(),
        created_at: Timestamp::from_millis(created),
        ..mint.event()
    });
    let rule = "the fixture's keys rise from the least to the highest";
    assert!(low.id < middle.id && middle.id < high.id, "{rule}");
    let row = |event: &Event, version| Some(Versioned::new(Record::Event(event.clone()), version));
    put_new(store, &Record::Event(high.clone()));
    let rule = "the one event of a delivery id is found";
    assert_eq!(by_delivery(store, &shared), row(&high, 1), "{rule}");
    let rule = "the commit that stores a second event of one delivery id applies";
    let second = Record::Event(middle.clone());
    lands(store, put(&second, Expect::Absent), rule);
    holds(store, &second, 1, rule);
    let rule = "the first event of the delivery id keeps its row";
    holds(store, &Record::Event(high.clone()), 1, rule);
    let rule = "of two events with one delivery id the least key is returned";
    assert_eq!(by_delivery(store, &shared), row(&middle, 1), "{rule}");
    let high_id = high.id;
    high.status = EventStatus::Handled;
    let rule = "the greater key is put again";
    lands(store, put(&Record::Event(high), Expect::Version(1)), rule);
    let rule = "after a put of the greater key the least key is returned";
    assert_eq!(by_delivery(store, &shared), row(&middle, 1), "{rule}");
    put_new(store, &Record::Event(low.clone()));
    let rule = "after a third event of the delivery id, in the millisecond of the second, the least key is returned";
    assert_eq!(by_delivery(store, &shared), row(&low, 1), "{rule}");
    let newer = Event {
        id: EventId::mint(earlier, mint.draw()).expect("an id time inside the id range"),
        delivery_id: shared.clone(),
        created_at: Timestamp::from_millis(7_000),
        ..mint.event()
    };
    let rule = "the later insert's key lies between the least key's and the greatest";
    assert!(middle.id < newer.id && newer.id < high_id, "{rule}");
    let rule = "the later insert's time lies between the least key's and the next key's";
    assert!(
        low.created_at < newer.created_at && newer.created_at < middle.created_at,
        "{rule}"
    );
    put_new(store, &Record::Event(newer));
    let rule = "after a later insert of a greater key the least key is returned";
    assert_eq!(by_delivery(store, &shared), row(&low, 1), "{rule}");
    low.status = EventStatus::Handled;
    let rule = "the least key is marked Handled";
    lands(
        store,
        put(&Record::Event(low.clone()), Expect::Version(1)),
        rule,
    );
    let rule = "a handled least key is returned over a pending greater key of its delivery id";
    assert_eq!(by_delivery(store, &shared), row(&low, 2), "{rule}");
    let taken = delivery(&mint.text(), &mint.text());
    low.delivery_id = taken.clone();
    let rule = "the least key takes another delivery id";
    lands(
        store,
        put(&Record::Event(low.clone()), Expect::Version(2)),
        rule,
    );
    let rule = "once the least key leaves a delivery id the next key of that id is returned";
    assert_eq!(by_delivery(store, &shared), row(&middle, 1), "{rule}");
    let rule = "an event that leaves a shared delivery id is found by the id it takes";
    assert_eq!(by_delivery(store, &taken), row(&low, 3), "{rule}");
}

/// The first source's least-key pending event is newer than its oldest pending event, and its handled event is
/// older than both, which checks that the summary takes the minimum `created_at` among pending events of the
/// requested source. The second source's name starts with the first one's, which checks exact source matching.
/// Times stand on both sides of 2^63, so a signed or clamped comparison gives another minimum.
///
/// The first source's second `Pending` event is task-bound and has a distinct scope to verify that the summary
/// counts by source and status alone.
fn summary_fixture(mint: &mut Mint) -> (SourceId, SourceId, Vec<Event>) {
    let source = mint.text();
    let extended = format!("{source}a");
    let plan = [
        (&source, EventStatus::Pending, u64::MAX),
        (&source, EventStatus::Pending, HIGH_TIME + 3_000),
        (&source, EventStatus::Handled, 1_000),
        (&extended, EventStatus::Pending, 500),
        (&extended, EventStatus::Pending, u64::MAX),
    ];
    let mut events: Vec<Event> = plan.iter().map(|_| mint.event()).collect();
    events.sort_by_key(|event| event.id);
    events[1] = claimed(mint, events[1].clone());
    let events = events
        .into_iter()
        .zip(plan)
        .map(|(mut event, (row_source, status, millis))| {
            event.delivery_id = delivery(row_source, &mint.text());
            event.status = status;
            event.created_at = Timestamp::from_millis(millis);
            event
        })
        .collect();
    (source_id(&source), source_id(&extended), events)
}

const HIGH_TIME: u64 = 1 << 63;
/// A paged fixture mints the id of the candidate at this index at timestamp 0, to test reads of old ids.
const ANCIENT_CANDIDATE: usize = 4;

/// The shared delivery id tests counting by event. The least key carries the later `created_at`, and the earlier
/// one is 0, which tests that the summary takes the minimum `created_at` across event ids and keeps a time of 0.
/// The second source differs from the events' source in its last byte, at the length bound.
fn bounded_source_fixture(mint: &mut Mint) -> (SourceId, SourceId, Vec<Event>) {
    let head = mint.text();
    let shared = delivery(&longest_text(&head, 'z'), &mint.text());
    let mut events: Vec<Event> = (0..2).map(|_| mint.event()).collect();
    events.sort_by_key(|event| event.id);
    for (event, millis) in events.iter_mut().zip([9, 0]) {
        event.delivery_id = shared.clone();
        event.created_at = Timestamp::from_millis(millis);
    }
    let near = source_id(&longest_text(&head, 'y'));
    (shared.source().clone(), near, events)
}

fn pending_summary_counts_one_source(store: &dyn RecordStore, mint: &mut Mint) {
    let (source, extended, events) = summary_fixture(mint);
    let (long, near, bounded) = bounded_source_fixture(mint);
    let twins = [
        source_id(&extended.as_str().to_ascii_uppercase()),
        source_id(&format!("{} ", extended.as_str())),
        source_id(&format!(" {}", extended.as_str())),
        source_id(&format!("{}\0", extended.as_str())),
        source_id(events[3].delivery_id.key().as_str()),
        source_id(&decomposed(extended.as_str())),
        near,
    ];
    let quiet = source_id(&mint.text());
    let rule = "a source with no event has a count of 0 and no time";
    assert_eq!(summary(store, &source), summary_of(0, None), "{rule}");
    let records: Vec<Record> = events
        .iter()
        .chain(&bounded)
        .cloned()
        .map(Record::Event)
        .collect();
    lands(store, put_all(&records), "the summary's events land");
    let rule = "the summary counts one source's pending events with their least created_at";
    let first = summary_of(2, Some(HIGH_TIME + 3_000));
    assert_eq!(summary(store, &source), first, "{rule}");
    let rule = "the summary of a source that extends another's name leaves the other's events out";
    assert_eq!(
        summary(store, &extended),
        summary_of(2, Some(500)),
        "{rule}"
    );
    let rule = "a source with no pending event has a count of 0 and no time";
    assert_eq!(summary(store, &quiet), summary_of(0, None), "{rule}");
    let rule =
        "the summary counts two pending events of one delivery id with a least created_at of 0";
    assert_eq!(summary(store, &long), summary_of(2, Some(0)), "{rule}");
    for twin in &twins {
        let rule = "a source that differs from a stored one in letter case, a space at either end, a NUL at \
                    its end, the bytes of an accent or its last byte, or that is a stored delivery key, has a \
                    count of 0";
        assert_eq!(summary(store, twin), summary_of(0, None), "{rule}");
    }
    let mut oldest = events[1].clone();
    let conflicting = Record::Task(mint.task());
    let lowered = Record::Event(Event {
        created_at: Timestamp::from_millis(HIGH_TIME + 1_000),
        ..oldest.clone()
    });
    let rule = "the refused lowering puts the oldest event at a created_at above 2^63";
    assert!(
        matches!(&lowered, Record::Event(event) if event.created_at > Timestamp::from_millis(HIGH_TIME)),
        "{rule}"
    );
    let rule =
        "the refused lowering puts the oldest event at a created_at below the summary's least time";
    assert!(
        matches!((&lowered, first.oldest()), (Record::Event(event), Some(least)) if event.created_at < least),
        "{rule}"
    );
    let failing = put(&lowered, Expect::Version(1)).put(conflicting.clone(), Expect::Version(1));
    let rule = "a lowered created_at beside a put that conflicts is refused";
    refused(
        store,
        failing,
        CommitError::Conflict(conflicting.key()),
        rule,
    );
    let rule = "a refused put leaves the summary's count and time as they were";
    assert_eq!(summary(store, &source), first, "{rule}");
    let steps = [
        (
            EventStatus::Pending,
            HIGH_TIME + 2_000,
            summary_of(2, Some(HIGH_TIME + 2_000)),
        ),
        (
            EventStatus::Pending,
            HIGH_TIME + 4_000,
            summary_of(2, Some(HIGH_TIME + 4_000)),
        ),
        (
            EventStatus::Handled,
            HIGH_TIME + 4_000,
            summary_of(1, Some(u64::MAX)),
        ),
        (
            EventStatus::Pending,
            HIGH_TIME + 4_000,
            summary_of(2, Some(HIGH_TIME + 4_000)),
        ),
    ];
    let rule = "the third step marks the oldest event Handled at the second step's time";
    assert_eq!(steps[2].1, steps[1].1, "{rule}");
    for (version, (status, millis, expected)) in (1..).zip(steps) {
        oldest.status = status;
        oldest.created_at = Timestamp::from_millis(millis);
        let rule = format!("the oldest pending event is put as {status:?} at {millis}");
        let changed = put(&Record::Event(oldest.clone()), Expect::Version(version));
        lands(store, changed, &rule);
        let rule = format!("the summary follows the oldest event put as {status:?} at {millis}");
        assert_eq!(summary(store, &source), expected, "{rule}");
    }
    let rule = "the summary of another source keeps its count and time";
    assert_eq!(
        summary(store, &extended),
        summary_of(2, Some(500)),
        "{rule}"
    );
    let (crowded, crowd) = crowded_source_fixture(mint);
    for batch in crowd.chunks(TRANSACTION_BOUND) {
        lands(store, put_all(batch), "the crowded source's events land");
    }
    let rule = "the summary counts past 1,000 pending events and takes the least created_at of the last key";
    let all = summary_of(CROWD, Some(CROWD_LEAST_TIME));
    assert_eq!(summary(store, &crowded), all, "{rule}");
}

const CROWD: usize = 1_001;
const CROWD_LEAST_TIME: u64 = 4_000;

/// A summary over the first 1,000 events in ascending key order returns a smaller count and a later time for
/// this source: the greatest of its `CROWD` keys alone carries `CROWD_LEAST_TIME`.
fn crowded_source_fixture(mint: &mut Mint) -> (SourceId, Vec<Record>) {
    let source = mint.text();
    let mut events: Vec<Event> = (0..CROWD).map(|_| mint.event()).collect();
    events.sort_by_key(|event| event.id);
    for (place, event) in events.iter_mut().enumerate() {
        let later = u64::from(place + 1 < CROWD);
        event.delivery_id = delivery(&source, &mint.text());
        event.created_at = Timestamp::from_millis(CROWD_LEAST_TIME + later);
    }
    let records = events.into_iter().map(Record::Event).collect();
    (source_id(&source), records)
}

enum PagedRead {
    Correlation(CorrelationId),
    Task(TaskId),
    /// A walk of [`RecordStore::records_with`] over one entry.
    With(IndexEntry),
}

impl PagedRead {
    fn kind(&self) -> RecordKind {
        self.entry().kind()
    }

    fn entry(&self) -> IndexEntry {
        match self {
            Self::Correlation(id) => IndexEntry::PendingCorrelation(*id),
            Self::Task(task) => IndexEntry::OpenWaitTask(*task),
            Self::With(entry) => entry.clone(),
        }
    }

    #[track_caller]
    fn page(
        &self,
        store: &dyn RecordStore,
        after: Option<Key>,
        limit: PageLimit,
    ) -> Vec<Versioned> {
        let page = match (self, after) {
            (Self::With(entry), after) => store.records_with(entry, after.as_ref(), limit),
            (Self::Correlation(id), None) => store.pending_events_by_correlation(*id, None, limit),
            (Self::Correlation(id), Some(Key::Event(after))) => {
                store.pending_events_by_correlation(*id, Some(after), limit)
            }
            (Self::Task(task), None) => store.open_waits_of_task(*task, None, limit),
            (Self::Task(task), Some(Key::Wait(after))) => {
                store.open_waits_of_task(*task, Some(after), limit)
            }
            (_, Some(key)) => panic!("a paged read returned a {:?}", key.kind()),
        };
        page.expect("a paged read answers")
    }

    /// The record after a commit that takes it out of the read: [`PagedRead::settled`] for the two landed reads,
    /// [`left`] for an entry of `records_with`.
    fn leave(&self, record: &Record) -> Record {
        match self {
            Self::Correlation(_) | Self::Task(_) => Self::settled(record),
            Self::With(entry) => left(entry, record),
        }
    }

    fn settled(record: &Record) -> Record {
        match record.clone() {
            Record::Event(event) => Record::Event(Event {
                status: EventStatus::Handled,
                ..event
            }),
            Record::Wait(wait) => Record::Wait(Wait {
                state: WaitState::Completed,
                ..wait
            }),
            other => unreachable!(
                "a paged read holds events or waits, not a {:?}",
                other.kind()
            ),
        }
    }
}

/// One paged read's fixture. `rows` holds the matching records sorted by key, each with the store version the
/// fixture gave it. `gap` and `past` were never stored: `gap` lies between the first two matches and `past` after
/// the last. `foreign` is a stored row of the read's kind under another selector, between two matches.
struct Paged {
    read: PagedRead,
    rows: Vec<Versioned>,
    gap: Key,
    past: Key,
    foreign: Key,
}

/// The fixture sorts the candidates by key and keeps the second and the last unwritten as `gap` and `past`. It
/// stamps the rest with times that fall as keys rise, the first two swapped, so neither time order is key order.
/// It writes them out of key order alongside nonmatching records and puts the middle match a second time with a
/// changed body that keeps its indexed values, so the read returns one changed record at store version 2.
/// Time-index candidates keep their fixture timestamps so they still match the requested entry.
fn land_paged(
    store: &dyn RecordStore,
    read: PagedRead,
    mut candidates: Vec<Record>,
    others: &[Record],
    foreign: Key,
) -> Paged {
    let size = if matches!(read, PagedRead::With(_)) {
        EQUALITY_CANDIDATES
    } else {
        PAGE_BOUND + 4
    };
    assert_eq!(
        candidates.len(),
        size,
        "the fixture reserves two unwritten cursor keys"
    );
    candidates.sort_by_key(Record::key);
    let past = candidates.pop().expect("a last candidate").key();
    let gap = candidates.remove(1).key();
    let mut matching = candidates;
    let mut times: Vec<u64> = (1_001..).take(matching.len()).collect();
    times.reverse();
    times.swap(0, 1);
    let timed = matches!(
        read.entry(),
        IndexEntry::ClaimableFrom(_)
            | IndexEntry::OpenWaitDeadline(_)
            | IndexEntry::AtRestartBound(_)
    );
    for (record, millis) in matching.iter_mut().zip(times).filter(|_| !timed) {
        let at = Timestamp::from_millis(millis);
        match record {
            Record::Event(event) => event.created_at = at,
            Record::Wait(wait) => (wait.created_at, wait.deadline) = (at, at),
            Record::Task(task) => task.created_at = at,
            Record::Operation(operation) => operation.created_at = at,
            Record::Link(link) => link.created_at = at,
            Record::Claim(claim) => claim.created_at = at,
            other => unreachable!("a paged read holds no {:?}", other.kind()),
        }
    }
    let (first, last) = (matching[0].key(), matching[PAGE_BOUND - 1].key());
    let inside = others
        .iter()
        .any(|record| record.kind() == read.kind() && first < record.key() && record.key() < last);
    let rule = "a nonmatching record of the read's kind lies inside the first full page";
    assert!(inside, "{rule}");
    let mut order: Vec<&Record> = others.iter().chain(matching.iter().rev()).collect();
    let third = order.len() / 3;
    order.rotate_left(third);
    let ends = (order.first(), order.last());
    let rule = "the nonmatching records are written between two runs of matches";
    assert!(
        matches!(ends, (Some(start), Some(end)) if matching.contains(start) && matching.contains(end)),
        "{rule}"
    );
    for batch in order.chunks(TRANSACTION_BOUND) {
        lands(
            store,
            put_all(batch.iter().copied()),
            "a paged read's fixture lands",
        );
    }
    let middle = PAGE_BOUND / 2;
    let before = read.page(store, None, PageLimit::MAX);
    let rule = "the read holds the middle match before its second put";
    assert!(
        before.contains(&Versioned::new(matching[middle].clone(), 1)),
        "{rule}"
    );
    let again = match matching[middle].clone() {
        Record::Event(event) => Record::Event(Event {
            payload_hash: ContentHash::of(b"revised"),
            ..event
        }),
        Record::Task(task) if timed => with_token(&task, 7),
        wait => touched(&wait),
    };
    let rule = "the second put of a task in an untimed fixture keeps the task's fencing token";
    if let (false, Record::Task(old), Record::Task(new)) = (timed, &matching[middle], &again) {
        assert_eq!(new.fencing_token, old.fencing_token, "{rule}");
    }
    lands(
        store,
        put(&again, Expect::Version(1)),
        "a matching record is put a second time",
    );
    matching[middle] = again;
    let rows = matching
        .into_iter()
        .enumerate()
        .map(|(place, record)| Versioned::new(record, if place == middle { 2 } else { 1 }))
        .collect();
    Paged {
        read,
        rows,
        gap,
        past,
        foreign,
    }
}

/// The first three candidates take the later id time and the smallest draws, so the first full page ends where
/// the earlier time ends. After every eighth candidate the fixture mints a nonmatching event at that candidate's
/// id time, so its key falls between two matches: a handled event of the correlation id, a pending event of
/// another correlation id, a pending event of none, and a pending event of `twin`, which shares the target's
/// draw at the other id time.
fn correlation_fixture(store: &dyn RecordStore, mint: &mut Mint) -> Paged {
    let (earlier, later) = two_times(mint);
    let draw = mint.draw();
    let id = CorrelationId::mint(later, draw).expect("an id time inside the id range");
    let twin = CorrelationId::mint(earlier, draw).expect("an id time inside the id range");
    let elsewhere = correlation_id(mint);
    let source = mint.text();
    let (mut candidates, mut others, mut foreign) = (Vec::new(), Vec::new(), None);
    for index in 0..PAGE_BOUND + 4 {
        let at = match index {
            0..=2 => later,
            ANCIENT_CANDIDATE => Timestamp::from_millis(0),
            _ => earlier,
        };
        let mut event = mint.event();
        event.id = EventId::mint(at, mint.draw()).expect("an id time inside the id range");
        event.delivery_id = delivery(&source, &mint.text());
        event.correlation_id = Some(id);
        if index % 2 == 1 {
            event = claimed(mint, event);
        }
        candidates.push(Record::Event(event));
        if index % 8 == 3 {
            let mut miss = mint.event();
            miss.id = EventId::mint(at, mint.draw()).expect("an id time inside the id range");
            match index / 8 % 4 {
                0 => (miss.correlation_id, miss.status) = (Some(id), EventStatus::Handled),
                1 => miss.correlation_id = Some(elsewhere),
                2 => {}
                _ => miss.correlation_id = Some(twin),
            }
            let miss = Record::Event(miss);
            if index / 8 % 4 == 1 {
                foreign.get_or_insert(miss.key());
            }
            others.push(miss);
        }
    }
    let tasked = |record: &Record| matches!(record, Record::Event(event) if event.task.is_some());
    let rule = "the candidates at the odd places, and no others, are bound to a task";
    let turns = [false, true].repeat(PAGE_BOUND / 2 + 2);
    assert!(candidates.iter().map(tasked).eq(turns), "{rule}");
    let other_task = mint.task().id;
    let mut wait = wait_of(mint, other_task, WaitState::Open);
    wait.correlation_id = id;
    others.push(Record::Wait(wait));
    let mut bound = mint.event();
    bound.id = EventId::mint(earlier, mint.draw()).expect("an id time inside the id range");
    bound.task = TaskId::mint(later, draw);
    let rule = "the bound event's task holds the bytes of the correlation id";
    assert_eq!(
        bound.task.map(TaskId::to_bytes),
        Some(id.to_bytes()),
        "{rule}"
    );
    others.push(Record::Event(bound));
    let mut keyed = mint.event();
    keyed.id = EventId::mint(later, draw).expect("an id time inside the id range");
    keyed.correlation_id = Some(elsewhere);
    let rule = "the keyed event's id holds the bytes of the correlation id";
    assert_eq!(keyed.id.to_bytes(), id.to_bytes(), "{rule}");
    others.push(Record::Event(keyed));
    let foreign = foreign.expect("a pending event of another correlation id");
    let paged = land_paged(
        store,
        PagedRead::Correlation(id),
        candidates,
        &others,
        foreign,
    );
    let rule = "the first page ends at the earlier id time and the next match has the later time and a smaller draw";
    let times = [earlier.as_millis(), later.as_millis()];
    assert_eq!(seam(&paged), (times, std::cmp::Ordering::Less), "{rule}");
    let page = &paged.rows[..PAGE_BOUND];
    let last = page.last().expect("a full first page");
    let span = page[0].record().key()..last.record().key();
    let inside = |record: &&Record| span.contains(&record.key());
    let rule =
        "the pending misses inside the first full page hold elsewhere, none and the twin id, twice";
    let missed: Vec<Option<CorrelationId>> = others
        .iter()
        .filter(inside)
        .filter_map(|record| match record {
            Record::Event(Event {
                status: EventStatus::Pending,
                correlation_id,
                ..
            }) => Some(*correlation_id),
            _ => None,
        })
        .collect();
    let ids = [Some(elsewhere), None, Some(twin)];
    assert_eq!(missed, [ids, ids].concat(), "{rule}");
    let twin = IndexEntry::PendingCorrelation(twin);
    let rule = "a pending event of the twin id stands inside the first full page";
    let held = |record: &Record| index_entries(record).contains(&twin);
    assert!(others.iter().filter(inside).any(held), "{rule}");
    let cursor = others.iter().find(|record| record.key() == paged.foreign);
    let entries = index_entries(cursor.expect("the stored cursor row")).into_iter();
    let pending: Vec<IndexEntry> = entries
        .filter(|entry| matches!(entry, IndexEntry::PendingCorrelation(_)))
        .collect();
    let asked = pending.contains(&IndexEntry::PendingCorrelation(id));
    let rule = "the stored cursor row is a pending event of an id other than the asked one";
    assert_eq!((pending.len(), asked), (1, false), "{rule}");
    let rule = "the summary counts past a page of pending events";
    let past = summary_of(PAGE_BOUND + 2, Some(1_001));
    assert_eq!(summary(store, &source_id(&source)), past, "{rule}");
    paged
}

/// The first three candidates take the later id time and the smallest draws, so the first full page ends where
/// the earlier time ends. After every eighth candidate the fixture mints a nonmatching wait at that candidate's
/// id time, so its key falls between two matches: a wait of the task in each settled state, an open wait of
/// another task, and an open wait of `twin`, which shares the task's draw at the other id time.
fn task_fixture(store: &dyn RecordStore, mint: &mut Mint) -> Paged {
    let (earlier, later) = two_times(mint);
    let draw = mint.draw();
    let task = Task {
        id: TaskId::mint(later, draw).expect("an id time inside the id range"),
        ..mint.task()
    };
    let twin = TaskId::mint(earlier, draw).expect("an id time inside the id range");
    let other_task = mint.task().id;
    let misses = [
        WaitState::Completed,
        WaitState::TimedOut,
        WaitState::Cancelled,
    ];
    let (mut candidates, mut others, mut foreign) = (Vec::new(), Vec::new(), None);
    for index in 0..PAGE_BOUND + 4 {
        let at = match index {
            0..=2 => later,
            ANCIENT_CANDIDATE => Timestamp::from_millis(0),
            _ => earlier,
        };
        let mut wait = wait_of(mint, task.id, WaitState::Open);
        wait.correlation_id =
            CorrelationId::mint(at, mint.draw()).expect("an id time inside the id range");
        if index % 2 == 1 {
            let (own, other) = (mint.fresh_scope().id, mint.fresh_scope().id);
            (wait.scope, wait.compartment) = (own, CompartmentId::of(other));
        }
        candidates.push(Record::Wait(wait));
        if index % 8 == 3 {
            let (owner, state) = match index / 8 % 5 {
                3 => (other_task, WaitState::Open),
                4 => (twin, WaitState::Open),
                state => (task.id, misses[state]),
            };
            let mut miss = wait_of(mint, owner, state);
            miss.correlation_id =
                CorrelationId::mint(at, mint.draw()).expect("an id time inside the id range");
            let miss = Record::Wait(miss);
            if owner == other_task {
                foreign.get_or_insert(miss.key());
            }
            others.push(miss);
        }
    }
    let apart = |record: &Record| matches!(record, Record::Wait(wait) if wait.compartment != task.compartment);
    let rule = "the candidates at the odd places, and no others, stand in another compartment than the task's";
    let turns = [false, true].repeat(PAGE_BOUND / 2 + 2);
    assert!(candidates.iter().map(apart).eq(turns), "{rule}");
    let turn = [
        (task.id, WaitState::Completed),
        (task.id, WaitState::TimedOut),
        (task.id, WaitState::Cancelled),
        (other_task, WaitState::Open),
        (twin, WaitState::Open),
    ];
    let missed = others.iter().filter_map(|record| match record {
        Record::Wait(wait) => Some((wait.task, wait.state)),
        _ => None,
    });
    let rule = "the misses are the settled waits of the task, an open wait of another task and one of the twin, in turn";
    let turns = turn.into_iter().cycle().take(PAGE_BOUND / 8 + 1);
    assert!(missed.eq(turns), "{rule}");
    let mut bound = mint.event();
    bound.task = Some(task.id);
    let mut keyed = wait_of(mint, other_task, WaitState::Open);
    keyed.correlation_id =
        CorrelationId::mint(later, draw).expect("an id time inside the id range");
    let rule = "the keyed wait's key holds the bytes of the task id";
    assert_eq!(
        keyed.correlation_id.to_bytes(),
        task.id.to_bytes(),
        "{rule}"
    );
    others.extend([
        Record::Event(bound),
        Record::Task(task.clone()),
        Record::Wait(keyed),
    ]);
    let foreign = foreign.expect("an open wait of another task");
    let paged = land_paged(
        store,
        PagedRead::Task(task.id),
        candidates,
        &others,
        foreign,
    );
    let rule = "the first page ends at the earlier id time and the next match has the later time and a smaller draw";
    let times = [earlier.as_millis(), later.as_millis()];
    assert_eq!(seam(&paged), (times, std::cmp::Ordering::Less), "{rule}");
    let compartments: BTreeSet<CompartmentId> = paged
        .rows
        .iter()
        .map(|row| match row.record() {
            Record::Wait(wait) => wait.compartment,
            other => unreachable!("the read holds waits, not a {:?}", other.kind()),
        })
        .collect();
    let rule = "a landed wait of the task stands in another compartment than the task's";
    assert_ne!(compartments, BTreeSet::from([task.compartment]), "{rule}");
    let cursor = others.iter().find(|record| record.key() == paged.foreign);
    let entries = index_entries(cursor.expect("the stored cursor row")).into_iter();
    let open: Vec<IndexEntry> = entries
        .filter(|entry| matches!(entry, IndexEntry::OpenWaitTask(_)))
        .collect();
    let asked = open.contains(&IndexEntry::OpenWaitTask(task.id));
    let rule = "the stored cursor row is an open wait of another task";
    assert_eq!((open.len(), asked), (1, false), "{rule}");
    paged
}

#[track_caller]
fn filtered_scan(store: &dyn RecordStore, read: &PagedRead) -> Vec<Versioned> {
    let entry = read.entry();
    let rows = scan(store, read.kind()).into_iter();
    rows.filter(|row| index_entries(row.record()).contains(&entry))
        .collect()
}

/// `PageBudget` defers the sizing scan so that a walk's first request to `store` reads a page. When a walk
/// requests another page after `most` pages, `PageBudget` scans `kind`. For `n` rows, it raises `most` to
/// `n / limit.get() + 2` if that value exceeds `most`; otherwise it panics with `rule`.
struct PageBudget {
    most: usize,
    sized: bool,
}

impl PageBudget {
    const fn new() -> Self {
        Self {
            most: 4 * PAGE_BOUND + 1,
            sized: false,
        }
    }

    #[track_caller]
    fn admit(
        &mut self,
        pages: usize,
        store: &dyn RecordStore,
        kind: RecordKind,
        limit: PageLimit,
        rule: &str,
    ) {
        if pages < self.most {
            return;
        }
        let rows = if self.sized {
            0
        } else {
            scan(store, kind).len() / limit.get() + 2
        };
        assert!(rows > self.most, "{rule}");
        (self.most, self.sized) = (rows, true);
    }
}

/// `read_in_pages` reads every page of `read` at `limit` and calls `between` with the last row of each full page
/// before requesting the next page.
#[track_caller]
fn read_in_pages(
    store: &dyn RecordStore,
    read: &PagedRead,
    limit: PageLimit,
    mut between: impl FnMut(&Versioned),
) -> Vec<Versioned> {
    let mut rows = Vec::new();
    let mut last: Option<Key> = None;
    let mut budget = PageBudget::new();
    let rule = "a paged read ends with a page shorter than its limit";
    for pages in 0.. {
        budget.admit(pages, store, read.kind(), limit, rule);
        let page = read.page(store, last.clone(), limit);
        assert!(page.len() <= limit.get(), "a page holds at most its limit");
        let keys: Vec<Key> = last
            .iter()
            .cloned()
            .chain(page.iter().map(|row| row.record().key()))
            .collect();
        let rule = "a page holds keys past `after`, in key order";
        assert!(keys.windows(2).all(|pair| pair[0] < pair[1]), "{rule}");
        rows.extend(page.iter().cloned());
        let Some(tail) = page.last().filter(|_| page.len() == limit.get()) else {
            return rows;
        };
        between(tail);
        last = Some(tail.record().key());
    }
    unreachable!("the page budget ends the walk")
}

/// The row of `ledger` under `row`'s key, which has to equal `row` in body and version. The suite settles only
/// such rows, so its writes stay under the fixture's keys whatever a page returns.
#[track_caller]
fn fixture_record<'a>(ledger: &'a [Versioned], row: &Versioned) -> &'a Versioned {
    let place = ledger.binary_search_by_key(&row.record().key(), |entry| entry.record().key());
    let entry = place.ok().map(|place| &ledger[place]);
    let rule = "a paged read returns only the fixture's records";
    assert_eq!(entry, Some(row), "{rule}");
    entry.expect("the fixture's row")
}

/// `restore` puts each settled record back under the version its settling stored, in batches of the bound.
fn restore(store: &dyn RecordStore, settled: &[Versioned]) {
    for batch in settled.chunks(TRANSACTION_BOUND) {
        let transaction = batch.iter().fold(Transaction::new(), |transaction, row| {
            transaction.put(row.record().clone(), Expect::Version(row.version()))
        });
        lands(
            store,
            transaction,
            "a settled record moves back into the read",
        );
    }
}

#[track_caller]
fn paged_read_equals_its_filter(store: &dyn RecordStore, paged: &Paged, name: &str) {
    let expected = filtered_scan(store, &paged.read);
    let rule = format!(
        "{name}: a filter of scan through index_entries holds the fixture's rows and versions"
    );
    assert_eq!(expected, paged.rows, "{rule}");
    let rows = read_in_pages(store, &paged.read, PageLimit::MAX, |_| {});
    let rule = format!("{name} come in key order and equal a filter of scan through index_entries");
    assert_eq!(rows, expected, "{rule}");
    let rule = format!("{name}: the cursor keys were never stored");
    assert_eq!(get(store, &paged.gap), None, "{rule}");
    assert_eq!(get(store, &paged.past), None, "{rule}");
    let rule = format!("{name}: a page after a key that was never stored starts at the next match");
    let after_gap = paged
        .read
        .page(store, Some(paged.gap.clone()), PageLimit::MAX);
    assert_eq!(after_gap.as_slice(), &expected[1..=PAGE_BOUND], "{rule}");
    let rule = format!("{name}: a page after a key past every match is empty");
    let after_past = paged
        .read
        .page(store, Some(paged.past.clone()), PageLimit::MAX);
    assert!(after_past.is_empty(), "{rule}");
    let rule = format!("{name}: the cursor row of another selector is stored between two matches");
    let suffix: Vec<Versioned> = expected
        .iter()
        .filter(|row| row.record().key() > paged.foreign)
        .take(PAGE_BOUND)
        .cloned()
        .collect();
    assert!(get(store, &paged.foreign).is_some(), "{rule}");
    assert!(
        !suffix.is_empty() && suffix.len() < expected.len(),
        "{rule}"
    );
    let rule =
        format!("{name}: a page after a stored row of another selector starts at the next match");
    let after_foreign = paged
        .read
        .page(store, Some(paged.foreign.clone()), PageLimit::MAX);
    assert_eq!(after_foreign, suffix, "{rule}");
}

fn pending_events_come_in_key_order(store: &dyn RecordStore, events: &Paged) {
    paged_read_equals_its_filter(store, events, "pending events of a correlation id");
}

fn open_waits_come_in_key_order(store: &dyn RecordStore, waits: &Paged) {
    paged_read_equals_its_filter(store, waits, "open waits of a task");
}

/// Each walk starts from the fixture's own rows and versions, which `ledger` carries from one limit to the next.
fn pages_hold_each_record_once(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    fixtures: &[&Paged],
) {
    for &paged in fixtures {
        let mut ledger = paged.rows.clone();
        for size in [1, 2, PAGE_BOUND / 2 + 1, PAGE_BOUND] {
            let limit = PageLimit::new(size).expect("a limit from 1 to the page bound");
            let rule = "the read holds the fixture's rows and versions before each walk";
            assert_eq!(filtered_scan(store, &paged.read), ledger, "{rule}");
            let mut settled = Vec::new();
            let walked = read_in_pages(store, &paged.read, limit, |tail| {
                let entry = fixture_record(&ledger, tail);
                let done = paged.read.leave(entry.record());
                let rule = "the last record of a page is settled before the next page";
                lands(store, put(&done, Expect::Version(entry.version())), rule);
                let rule = "the other handle reads the settled record before the next page";
                holds(other, &done, entry.version() + 1, rule);
                settled.push(Versioned::new(entry.record().clone(), entry.version() + 1));
            });
            let rule = format!(
                "pages of {size}, each last record settled before the next page, hold every record once"
            );
            assert_eq!(walked, ledger, "{rule}");
            let moved = |key: &Key| settled.iter().any(|row| row.record().key() == *key);
            let left: Vec<Versioned> = ledger
                .iter()
                .filter(|row| !moved(&row.record().key()))
                .cloned()
                .collect();
            let rule = format!(
                "after pages of {size} the read holds the records that were not settled, and no settled one"
            );
            let unsettled = read_in_pages(store, &paged.read, PageLimit::MAX, |_| {});
            assert_eq!(unsettled, left, "{rule}");
            restore(store, &settled);
            ledger = ledger
                .iter()
                .map(|row| {
                    let gain = if moved(&row.record().key()) { 2 } else { 0 };
                    Versioned::new(row.record().clone(), row.version() + gain)
                })
                .collect();
            let restored = read_in_pages(store, &paged.read, limit, |_| {});
            let rule = format!(
                "pages of {size} hold every settled record back in the read, two versions later"
            );
            assert_eq!(restored, ledger, "{rule}");
        }
        continuation_reads_a_later_commit(store, other, paged, &ledger);
    }
}

/// Between two pages the other handle settles a match past the cursor, and later puts it back. The continuation
/// page on the first handle reflects each commit, and the first handle makes no other call between its pages.
fn continuation_reads_a_later_commit(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    paged: &Paged,
    ledger: &[Versioned],
) {
    let limit = PageLimit::MAX;
    let remaining = &ledger[PAGE_BOUND..];
    let ahead = &remaining[0];
    let first = paged.read.page(store, None, limit);
    let rule = "a first full page holds the first matches";
    assert_eq!(first.as_slice(), &ledger[..PAGE_BOUND], "{rule}");
    let cursor = first.last().map(|row| row.record().key());
    let done = paged.read.leave(ahead.record());
    let rule = "the other handle settles a match past the cursor";
    lands(other, put(&done, Expect::Version(ahead.version())), rule);
    let rule =
        "a continuation page leaves out a match the other handle settled after the first page";
    let page = paged.read.page(store, cursor.clone(), limit);
    assert_eq!(page, remaining[1..], "{rule}");
    let rule = "the other handle puts the match back";
    let back = put(ahead.record(), Expect::Version(ahead.version() + 1));
    lands(other, back, rule);
    let back = Versioned::new(ahead.record().clone(), ahead.version() + 2);
    let rule = "a continuation page holds a match the other handle put back after the first page";
    let page = paged.read.page(store, cursor, limit);
    let mut expected = remaining.to_vec();
    expected[0] = back;
    assert_eq!(page, expected, "{rule}");
}

fn settled_records_leave_their_reads(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    mint: &mut Mint,
) {
    changed_entries_move_their_record(store, other, mint);
    changed_entries_move_their_record(other, store, mint);
    handled_event_leaves_its_reads(store, mint);
    settled_waits_leave_their_read(store, mint);
}

fn handled_event_leaves_its_reads(store: &dyn RecordStore, mint: &mut Mint) {
    let correlation = correlation_id(mint);
    let mut event = mint.event();
    event.delivery_id = delivery(&mint.text(), &mint.text());
    event.correlation_id = Some(correlation);
    let pending = Record::Event(event.clone());
    put_new(store, &pending);
    let source = event.delivery_id.source();
    let read = PagedRead::Correlation(correlation);
    let limit = PageLimit::MAX;
    let one = summary_of(1, Some(mint.at.as_millis()));
    let rule = "a pending event stands in its source's summary";
    assert_eq!(summary(store, source), one, "{rule}");
    let rows = vec![Versioned::new(pending.clone(), 1)];
    let rule = "a pending event stands in its correlation read";
    assert_eq!(read.page(store, None, limit), rows, "{rule}");
    let handled = PagedRead::settled(&pending);
    let missing = mint.task().id;
    let conflicting = Record::Task(mint.task());
    let refusals = [
        (
            put(&handled, Expect::Version(1)).fence(missing, FencingToken::INITIAL),
            CommitError::Fenced(missing),
        ),
        (
            put(&handled, Expect::Version(1)).put(conflicting.clone(), Expect::Version(1)),
            CommitError::Conflict(conflicting.key()),
        ),
    ];
    for (failing, failure) in refusals {
        let rule = "a mark of an event beside a failing guard or put is refused";
        refused(store, failing, failure, rule);
        let rule = "an event whose mark was refused keeps its reads";
        assert_eq!(summary(store, source), one, "{rule}");
        assert_eq!(read.page(store, None, limit), rows, "{rule}");
        let found = Some(Versioned::new(pending.clone(), 1));
        assert_eq!(by_delivery(store, &event.delivery_id), found, "{rule}");
    }
    lands(
        store,
        put(&handled, Expect::Version(1)),
        "an event is marked Handled",
    );
    let rule = "an event marked Handled leaves the summary in the commit that marks it";
    assert_eq!(summary(store, source), summary_of(0, None), "{rule}");
    let rule = "an event marked Handled leaves the correlation read in the commit that marks it";
    assert!(read.page(store, None, limit).is_empty(), "{rule}");
    let rule = "an event marked Handled is still found by its delivery id";
    let found = Some(Versioned::new(handled, 2));
    assert_eq!(by_delivery(store, &event.delivery_id), found, "{rule}");
}

fn settled_waits_leave_their_read(store: &dyn RecordStore, mint: &mut Mint) {
    let task = mint.task().id;
    let mut waits: Vec<Wait> = (0..3)
        .map(|_| wait_of(mint, task, WaitState::Open))
        .collect();
    waits.sort_by_key(|wait| wait.correlation_id);
    let records: Vec<Record> = waits.iter().cloned().map(Record::Wait).collect();
    lands(
        store,
        put_all(&records),
        "three open waits of one task land",
    );
    let read = PagedRead::Task(task);
    let limit = PageLimit::MAX;
    let all: Vec<Versioned> = records
        .iter()
        .map(|wait| Versioned::new(wait.clone(), 1))
        .collect();
    let first = PagedRead::settled(&records[0]);
    let conflicting = Record::Task(mint.task());
    let failing = put(&first, Expect::Version(1)).put(conflicting.clone(), Expect::Version(1));
    let rule = "a settling of a wait beside a put that conflicts is refused";
    refused(
        store,
        failing,
        CommitError::Conflict(conflicting.key()),
        rule,
    );
    let rule = "a wait whose settling was refused keeps its read";
    assert_eq!(read.page(store, None, limit), all, "{rule}");
    let states = [
        WaitState::Completed,
        WaitState::TimedOut,
        WaitState::Cancelled,
    ];
    for (index, state) in states.into_iter().enumerate() {
        let settled = Record::Wait(Wait {
            state,
            ..waits[index].clone()
        });
        lands(
            store,
            put(&settled, Expect::Version(1)),
            "a wait is settled",
        );
        let rule =
            format!("a wait settled as {state:?} leaves its read in the commit that settles it");
        assert_eq!(read.page(store, None, limit), all[index + 1..], "{rule}");
    }
    let rule = "a wait of each settled state is put Open again";
    lands(store, put_each(&records, Expect::Version(2)), rule);
    let reopened: Vec<Versioned> = records
        .iter()
        .map(|wait| Versioned::new(wait.clone(), 3))
        .collect();
    let rule = "a wait put Open again from each settled state joins its read";
    assert_eq!(read.page(store, None, limit), reopened, "{rule}");
}

/// A put that changes the indexed values of a record that stays `Pending` or `Open` moves the record from the
/// reads of its old values to the reads of its new ones in the commit that changes it, on the writing handle and
/// on the other handle, which read the old answers first. A refused move leaves every read as it was.
fn changed_entries_move_their_record(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    mint: &mut Mint,
) {
    let (old_correlation, new_correlation) = (correlation_id(mint), correlation_id(mint));
    let (old_source, new_source) = (mint.text(), mint.text());
    let (old_delivery, new_delivery) = (
        delivery(&old_source, &mint.text()),
        delivery(&new_source, &mint.text()),
    );
    let (old_source, new_source) = (source_id(&old_source), source_id(&new_source));
    let (old_task, new_task) = (mint.task().id, mint.task().id);
    let mut event = mint.event();
    event.delivery_id = old_delivery.clone();
    event.correlation_id = Some(old_correlation);
    let mut wait = wait_of(mint, old_task, WaitState::Open);
    let (old_event, old_wait) = (Record::Event(event.clone()), Record::Wait(wait.clone()));
    lands(
        store,
        put_all([&old_event, &old_wait]),
        "a pending event and an open wait land",
    );
    event.delivery_id = new_delivery.clone();
    event.correlation_id = Some(new_correlation);
    wait.task = new_task;
    let cleared = Record::Event(Event {
        correlation_id: None,
        ..event.clone()
    });
    let (new_event, new_wait) = (Record::Event(event), Record::Wait(wait));
    let limit = PageLimit::MAX;
    let at = mint.at.as_millis();
    let old = (&old_delivery, &old_source, old_correlation, old_task);
    let new = (&new_delivery, &new_source, new_correlation, new_task);
    let reads =
        |handle: &dyn RecordStore,
         (delivery, source, correlation, task): (&DeliveryId, &SourceId, CorrelationId, TaskId),
         rows: Option<(&Record, &Record, u64)>,
         rule: &str| {
            let (event, wait, count) = match rows {
                Some((event, wait, version)) => (
                    Some(Versioned::new(event.clone(), version)),
                    Some(Versioned::new(wait.clone(), version)),
                    summary_of(1, Some(at)),
                ),
                None => (None, None, summary_of(0, None)),
            };
            assert_eq!(by_delivery(handle, delivery), event, "{rule}");
            assert_eq!(summary(handle, source), count, "{rule}");
            let events = PagedRead::Correlation(correlation).page(handle, None, limit);
            assert_eq!(events, event.into_iter().collect::<Vec<_>>(), "{rule}");
            let waits = PagedRead::Task(task).page(handle, None, limit);
            assert_eq!(waits, wait.into_iter().collect::<Vec<_>>(), "{rule}");
        };
    let before = Some((&old_event, &old_wait, 1));
    reads(
        other,
        old,
        before,
        "the other handle reads a record under its old values",
    );
    reads(
        other,
        new,
        None,
        "the other handle reads no record under the new values",
    );
    let conflicting = Record::Task(mint.task());
    let failing = put(&new_event, Expect::Version(1))
        .put(new_wait.clone(), Expect::Version(1))
        .put(conflicting.clone(), Expect::Version(1));
    let rule = "a move of indexed values beside a put that conflicts is refused";
    refused(
        store,
        failing,
        CommitError::Conflict(conflicting.key()),
        rule,
    );
    reads(
        store,
        old,
        before,
        "a refused move leaves a record in the reads of its old values",
    );
    reads(
        store,
        new,
        None,
        "a refused move adds no record to the reads of its new values",
    );
    let transaction = put(&new_event, Expect::Version(1)).put(new_wait.clone(), Expect::Version(1));
    let rule = "a pending event and an open wait change their indexed values";
    lands(store, transaction, rule);
    let after = Some((&new_event, &new_wait, 2));
    for handle in [other, store] {
        let rule = "a record whose indexed value changes leaves the read of its old value";
        reads(handle, old, None, rule);
        let rule = "a record whose indexed value changes joins the read of its new value";
        reads(handle, new, after, rule);
    }
    let rule = "a pending event's correlation id is cleared";
    lands(store, put(&cleared, Expect::Version(2)), rule);
    let rule = "an event whose correlation id is cleared leaves the correlation read and keeps its other reads";
    let page = PagedRead::Correlation(new_correlation).page(store, None, limit);
    assert!(page.is_empty(), "{rule}");
    let found = Some(Versioned::new(cleared, 3));
    assert_eq!(by_delivery(store, &new_delivery), found, "{rule}");
    assert_eq!(
        summary(store, &new_source),
        summary_of(1, Some(at)),
        "{rule}"
    );
    let rule = "a commit of the writing handle is refused";
    let failing = put(&conflicting, Expect::Version(1));
    refused(
        store,
        failing,
        CommitError::Conflict(conflicting.key()),
        rule,
    );
    let Record::Event(event) = found
        .map(Versioned::into_record)
        .expect("the cleared event")
    else {
        unreachable!("the delivery read's record is an event")
    };
    let Record::Wait(wait) = new_wait.clone() else {
        unreachable!("the task read's record is a wait")
    };
    let event = Record::Event(Event {
        correlation_id: Some(new_correlation),
        created_at: Timestamp::from_millis(77),
        ..event
    });
    let wait = Record::Wait(Wait {
        task: old_task,
        ..wait
    });
    let back = put(&event, Expect::Version(3)).put(wait.clone(), Expect::Version(2));
    let rule =
        "the other handle changes each indexed value after the writing handle's refused commit";
    lands(other, back, rule);
    let rule = "a handle whose last commit was refused reads a later commit of the other handle";
    let (event, wait) = (Versioned::new(event, 4), Versioned::new(wait, 3));
    let found = by_delivery(store, &new_delivery);
    assert_eq!(found, Some(event.clone()), "{rule}");
    assert_eq!(
        summary(store, &new_source),
        summary_of(1, Some(77)),
        "{rule}"
    );
    let page = PagedRead::Correlation(new_correlation).page(store, None, limit);
    assert_eq!(page, vec![event], "{rule}");
    let page = PagedRead::Task(new_task).page(store, None, limit);
    assert!(page.is_empty(), "{rule}");
    let page = PagedRead::Task(old_task).page(store, None, limit);
    assert_eq!(page, vec![wait], "{rule}");
}

#[track_caller]
fn applies_nothing(store: &dyn RecordStore, records: [&Record; 2]) {
    for record in records {
        absent(store, record, "an invalid transaction applies nothing");
        scans_none(store, record, "an invalid transaction applies nothing");
    }
}

/// Each record kind requires a `schema_version` equal to its [`RecordKind::level`].
fn unknown_schema_version_is_invalid(store: &dyn RecordStore, mint: &mut Mint) {
    let held = Record::Subject(mint.subject());
    put_new(store, &held);
    let missing = mint.task().id;
    let largest = SchemaVersion::new(u64::MAX).expect("a valid schema version");
    for kind in RecordKind::ALL {
        let level = kind.level();
        let below =
            (1..level.get()).map(|version| SchemaVersion::new(version).expect("at least 1"));
        let later = level.successor().expect("a later schema version");
        let wide = SchemaVersion::new(level.get() | 1 << 32).expect("a valid schema version");
        let versions: Vec<SchemaVersion> = below.chain([later, wide, largest]).collect();
        let unstamped = mint.record(kind, false);
        for &version in &versions {
            let stamped = with_schema(&unstamped, version);
            let fresh = Record::Task(mint.task());
            let cases = [
                put(&stamped, Expect::Absent),
                put_all([&fresh, &stamped]),
                put_all([&stamped, &fresh]),
                put(&stamped, Expect::Absent).check(held.key(), Expect::Absent),
                put(&stamped, Expect::Absent).fence(missing, FencingToken::INITIAL),
                put(&fresh, Expect::Absent).put(stamped.clone(), Expect::Version(7)),
            ];
            for transaction in cases {
                let rule = format!(
                    "a put of a {kind:?} at {version:?} is invalid, also beside a guard that would fail"
                );
                refused(store, transaction, CommitError::Invalid, &rule);
                applies_nothing(store, [&stamped, &fresh]);
            }
        }
        put_new(store, &unstamped);
        for &version in &versions {
            let raised = with_schema(&touched(&unstamped), version);
            let rule = format!("a changed put of a held {kind:?} at {version:?} is invalid");
            let transaction = put(&raised, Expect::Version(1));
            refused(store, transaction, CommitError::Invalid, &rule);
            let rule = "an invalid transaction leaves the held record unchanged";
            holds(store, &unstamped, 1, rule);
            scans(store, &unstamped, 1, rule);
        }
    }
}

/// A note whose stored body is exactly `MAX_BODY_LEN` bytes long: subjects fill all but the last 140 bytes or a
/// little more, and one cursor key of 137 bytes or a little more, whose length varint takes two bytes, fills the
/// rest.
fn longest_note(mint: &mut Mint) -> Note {
    let len = MAX_BODY_LEN;
    let id = NoteId::mint(mint.ids, mint.draw()).expect("an id time inside the id range");
    let body = ContentHash::of(b"conformance");
    let mut note = Note::new(id, body, mint.scope, mint.compartment, mint.at);
    let length = |note: &Note| match encode(&Record::Note(note.clone())) {
        Ok(bytes) => bytes.len(),
        Err(other) => panic!("a note below the bound encodes: {other:?}"),
    };
    let subject = mint.subject().id;
    let empty = length(&note);
    note.subjects.push(subject);
    let each = length(&note) - empty;
    let wanted = (len - 200 - empty) / each;
    let rule = "a subject adds its id's 16 bytes to the note's body";
    assert_eq!(each, subject.to_bytes().len(), "{rule}");
    note.subjects.resize(wanted, subject);
    let rule = "the first subjects and their count of three bytes leave 198 bytes of the body and less than one subject more";
    assert!((198..198 + each).contains(&(len - length(&note))), "{rule}");
    while length(&note) + each <= len - 140 {
        note.subjects.push(subject);
    }
    let rest = len - length(&note);
    let rule = "the subjects leave 140 bytes of the body and less than one subject more";
    assert!((140..140 + each).contains(&rest), "{rule}");
    let fill = Mint::long("c", rest - 3, SourceId::new);
    note.sources.push(Key::SourceCursor(fill));
    assert_eq!(length(&note), len, "the note's body has the wanted length");
    note
}

/// A body of exactly `MAX_BODY_LEN` bytes lands and reads back whole; a transaction that holds one a byte longer
/// is `Invalid` and applies none of its puts.
/// `note` under `id` with one more byte in its cursor key's text, whose length varint keeps its two bytes, so
/// a note of exactly `MAX_BODY_LEN` bytes and an id of the same width give a body one byte longer.
fn one_byte_past(mut note: Note, id: NoteId) -> Note {
    note.id = id;
    let Some(Key::SourceCursor(text)) = note.sources.pop() else {
        panic!("the longest note ends with a cursor key");
    };
    let text = format!("{}c", text.as_str());
    assert!(
        text.len() < 1 << 14,
        "the text's length varint keeps two bytes"
    );
    note.sources
        .push(Key::SourceCursor(Mint::label(&text, SourceId::new)));
    note
}

fn body_at_the_bound_lands(store: &dyn RecordStore, mint: &mut Mint) {
    let note = longest_note(mint);
    let longest = Record::Note(note.clone());
    let rule = "a record whose body is MAX_BODY_LEN bytes lands and reads back whole";
    lands(store, put(&longest, Expect::Absent), rule);
    holds(store, &longest, 1, rule);
    let id = NoteId::mint(mint.ids, mint.draw()).expect("an id time inside the id range");
    let over = Record::Note(one_byte_past(note.clone(), id));
    let rule = "a body a byte past MAX_BODY_LEN is TooLarge";
    assert_eq!(encode(&over), Err(FormError::TooLarge), "{rule}");
    let fresh = Record::Task(mint.task());
    let rule = "a transaction that holds a body a byte past MAX_BODY_LEN is invalid";
    refused(store, put_all([&fresh, &over]), CommitError::Invalid, rule);
    refused(store, put_all([&over, &fresh]), CommitError::Invalid, rule);
    for record in [&fresh, &over] {
        absent(
            store,
            record,
            "a transaction with an oversized body applies none of its puts",
        );
    }
    // In isolation, the failing check and the stale put each yield `Conflict`, and the fence on `missing`
    // yields `Fenced`.
    let missing = mint.task().id;
    let failing = [
        Transaction::new().check(longest.key(), Expect::Version(7)),
        Transaction::new().fence(missing, FencingToken::INITIAL),
        Transaction::new().put(longest.clone(), Expect::Version(9)),
    ];
    let rule =
        "an oversized body is Invalid ahead of a failing check, a failing fence and a stale put";
    for transaction in failing {
        let transaction = transaction
            .put(over.clone(), Expect::Absent)
            .put(fresh.clone(), Expect::Absent);
        refused(store, transaction, CommitError::Invalid, rule);
        holds(store, &longest, 1, rule);
        absent(store, &fresh, rule);
        absent(store, &over, rule);
    }
    let held_id = note.id;
    let grown = Record::Note(one_byte_past(note, held_id));
    let rule = "a matching update whose body is a byte past MAX_BODY_LEN is invalid";
    refused(
        store,
        put(&grown, Expect::Version(1)),
        CommitError::Invalid,
        rule,
    );
    let beside = put(&fresh, Expect::Absent).put(grown, Expect::Version(1));
    refused(store, beside, CommitError::Invalid, rule);
    holds(store, &longest, 1, rule);
    absent(store, &fresh, rule);
}

fn scan_orders_ids_of_two_times(store: &dyn RecordStore, mint: &mut Mint) {
    let (earlier, later) = two_times(mint);
    let (late_draw, early_draw) = (mint.draw(), mint.draw());
    let late_subject = Subject {
        id: SubjectId::mint(later, late_draw).expect("an id time inside the id range"),
        ..mint.subject()
    };
    let early_subject = Subject {
        id: SubjectId::mint(earlier, early_draw).expect("an id time inside the id range"),
        ..mint.subject()
    };
    let late_event = Event {
        id: EventId::mint(later, late_draw).expect("an id time inside the id range"),
        ..mint.event()
    };
    let early_event = Event {
        id: EventId::mint(earlier, early_draw).expect("an id time inside the id range"),
        ..mint.event()
    };
    let pairs = [
        (
            Record::Subject(late_subject),
            Record::Subject(early_subject),
        ),
        (Record::Event(late_event), Record::Event(early_event)),
    ];
    for (late, early) in pairs {
        use std::cmp::Ordering::{Greater, Less};
        let [(late_ms, late_draw), (early_ms, early_draw)] =
            [&late, &early].map(|record| id_parts(&record.key()));
        let order = (late_ms.cmp(&early_ms), late_draw.cmp(&early_draw));
        let rule = "the id of the later time holds the smaller draw";
        assert_eq!(order, (Greater, Less), "{rule}");
        assert!(
            early.key() < late.key(),
            "an id of an earlier time sorts first"
        );
        put_new(store, &late);
        put_new(store, &early);
        let rule = "a scan returns key order for ids minted at two times, the later one put first";
        let rows = scan(store, late.kind());
        let both = [&early, &late]
            .iter()
            .all(|record| rows.contains(&Versioned::new((*record).clone(), 1)));
        assert!(both, "{rule}");
    }
}

fn now_after_a_commit_on_another_handle(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    mint: &mut Mint,
) {
    for (first, second) in [(store, other), (other, store)] {
        let before = first.now().expect("now answers");
        put_new(first, &Record::Subject(mint.subject()));
        let after = second.now().expect("now answers");
        let rule = "now on the second handle after a commit through the first is not earlier than the first \
                    handle's reading before that commit";
        assert!(before <= after, "{rule}");
    }
}

/// What one handle reads of the stopped handle's fixture. Every read has to answer.
#[derive(Debug, PartialEq, Eq)]
struct Reads {
    held: Option<Versioned>,
    fresh: Option<Versioned>,
    subjects: Vec<Versioned>,
    delivery: Option<Versioned>,
    summary: PendingSummary,
    correlation: Vec<Versioned>,
    waits: Vec<Versioned>,
    with: Vec<Versioned>,
    sources: Vec<Versioned>,
    due: Vec<Versioned>,
}

/// The scan keeps the held and the fresh subject alone, so a comparison with literal rows holds on a store with
/// other subjects. Beside these reads, each refused commit's check compares the live handle's whole scan of the
/// kind with its scan before, and each read through the stopped handle compares the stopped handle's whole scan
/// of the kind with the live handle's.
#[track_caller]
fn every_read(handle: &dyn RecordStore, subjects: [&Key; 2], event: &Event, task: TaskId) -> Reads {
    let deadline = Timestamp::from_millis(DUE_AT + 7);
    let correlation = event
        .correlation_id
        .expect("the fixture's event carries a correlation id");
    let limit = PageLimit::MAX;
    let [held, fresh] = subjects;
    let kept = |row: &Versioned| subjects.contains(&&row.record().key());
    Reads {
        held: get(handle, held),
        fresh: get(handle, fresh),
        subjects: scan(handle, RecordKind::Subject)
            .into_iter()
            .filter(kept)
            .collect(),
        delivery: by_delivery(handle, &event.delivery_id),
        summary: summary(handle, event.delivery_id.source()),
        correlation: PagedRead::Correlation(correlation).page(handle, None, limit),
        waits: PagedRead::Task(task).page(handle, None, limit),
        with: PagedRead::With(IndexEntry::WaitTask(task)).page(handle, None, limit),
        sources: PagedRead::With(IndexEntry::Source).page(handle, None, limit),
        due: walk_due(handle, DueIndex::OpenWaitDeadline, deadline, None, limit)
            .into_iter()
            .filter(|row| matches!(row.record(), Record::Wait(wait) if wait.task == task))
            .collect(),
    }
}

fn stopped_handle_refuses_commits(
    store: &dyn RecordStore,
    stopped: &dyn RecordStore,
    mint: &mut Mint,
) {
    let task = mint.task().id;
    let mut event = mint.event();
    event.delivery_id = delivery(&mint.text(), &mint.text());
    event.correlation_id = Some(correlation_id(mint));
    let mut open = wait_of(mint, task, WaitState::Open);
    open.deadline = Timestamp::from_millis(DUE_AT + 7);
    let (pending, wait) = (Record::Event(event.clone()), Record::Wait(open.clone()));
    let held_subject = mint.subject();
    let held = Record::Subject(held_subject.clone());
    let fresh = Record::Subject(mint.subject());
    lands(
        store,
        put_all([&pending, &wait, &held]),
        "the live handle commits the stopped handle's fixture",
    );
    let (held_key, fresh_key) = (held.key(), fresh.key());
    let keys = [&held_key, &fresh_key];
    let row = |record: &Record, version| Versioned::new(record.clone(), version);
    let mut sources = filtered_scan(store, &PagedRead::With(IndexEntry::Source));
    sources.truncate(PAGE_BOUND);
    let rule = "the stopped handle's fixture stands beside the cursors of the Source rules";
    assert!(!sources.is_empty(), "{rule}");
    let before = Reads {
        held: Some(row(&held, 1)),
        fresh: None,
        subjects: vec![row(&held, 1)],
        delivery: Some(row(&pending, 1)),
        summary: summary_of(1, Some(mint.at.as_millis())),
        correlation: vec![row(&pending, 1)],
        waits: vec![row(&wait, 1)],
        with: vec![row(&wait, 1)],
        sources: sources.clone(),
        due: vec![row(&wait, 1)],
    };
    let rule = "the live handle reads the stopped handle's fixture";
    assert_eq!(every_read(store, keys, &event, task), before, "{rule}");
    let rule = "the stopped handle answers every read as the live handle does";
    assert_eq!(every_read(stopped, keys, &event, task), before, "{rule}");
    let rule =
        "the stopped handle's whole scan of Subject equals the live handle's before the live write";
    assert_eq!(
        scan(stopped, RecordKind::Subject),
        scan(store, RecordKind::Subject),
        "{rule}"
    );
    for index in [
        DueIndex::ClaimableFrom,
        DueIndex::OpenWaitDeadline,
        DueIndex::AtRestartBound,
    ] {
        let walk = |handle| walk_due(handle, index, open.deadline, None, PageLimit::MAX);
        let rule = "the stopped handle's whole due walk equals the live handle's";
        assert_eq!(walk(stopped), walk(store), "{rule}: {index:?}");
    }
    let first_reading = stopped.now().expect("the stopped handle reads the clock");
    let missing = mint.task().id;
    let later = RecordKind::Subject
        .level()
        .successor()
        .expect("a later schema version");
    let duplicate = put_all([&fresh, &fresh]);
    let taken = put(&held, Expect::Absent);
    let checked = Transaction::new().check(held_key.clone(), Expect::Absent);
    let id = NoteId::mint(mint.ids, mint.draw()).expect("an id time inside the id range");
    let over = Record::Note(one_byte_past(longest_note(mint), id));
    let oversized = put(&over, Expect::Absent).put(fresh.clone(), Expect::Absent);
    let rule = "the live handle judges the stopped handle's refusals";
    refused(store, duplicate.clone(), CommitError::Invalid, rule);
    refused(store, oversized.clone(), CommitError::Invalid, rule);
    refused(
        store,
        taken.clone(),
        CommitError::Conflict(held_key.clone()),
        rule,
    );
    refused(
        store,
        checked.clone(),
        CommitError::Conflict(held_key.clone()),
        rule,
    );
    let refusals = [
        Transaction::new(),
        Transaction::new().check(held_key.clone(), Expect::Version(1)),
        put(&fresh, Expect::Absent),
        put(&with_alias(&held_subject, "stopped"), Expect::Version(1)),
        put(&wait, Expect::Version(1)).check(held_key.clone(), Expect::Version(1)),
        put(&fresh, Expect::Absent).fence(missing, FencingToken::INITIAL),
        Transaction::new().fence(missing, FencingToken::INITIAL),
        put(&with_schema(&fresh, later), Expect::Absent),
        duplicate,
        oversized,
        taken,
        checked,
    ];
    let whole = scan(store, RecordKind::Subject);
    for transaction in refusals {
        let rule = "the stopped handle refuses every commit with Unavailable";
        refused(stopped, transaction, CommitError::Unavailable, rule);
        let rule = "a commit the stopped handle refuses applies nothing";
        assert_eq!(every_read(store, keys, &event, task), before, "{rule}");
        absent(store, &over, rule);
        assert_eq!(scan(store, RecordKind::Subject), whole, "{rule}");
    }
    drop(whole);
    let handled = PagedRead::settled(&pending);
    let settled = Record::Wait(Wait {
        state: WaitState::Cancelled,
        ..open
    });
    let cancelled = settled.clone();
    let transaction = put(&fresh, Expect::Absent)
        .put(handled.clone(), Expect::Version(1))
        .put(settled, Expect::Version(1));
    let reading = store.now().expect("now answers");
    lands(
        store,
        transaction,
        "the live handle commits beside the stopped handle",
    );
    let rule = "now on the stopped handle after a live commit is not earlier than the live handle's reading \
                before that commit";
    let later_reading = stopped.now().expect("now answers");
    assert!(later_reading >= reading, "{rule}");
    let rule = "now on the stopped handle is not earlier than its own first reading";
    assert!(later_reading >= first_reading, "{rule}");
    let mut subjects = vec![row(&held, 1), row(&fresh, 1)];
    subjects.sort_by_key(|row| row.record().key());
    let after = Reads {
        held: Some(row(&held, 1)),
        fresh: Some(row(&fresh, 1)),
        subjects,
        delivery: Some(row(&handled, 2)),
        summary: summary_of(0, None),
        correlation: Vec::new(),
        waits: Vec::new(),
        with: vec![row(&cancelled, 2)],
        sources,
        due: Vec::new(),
    };
    let rule = "the stopped handle reads a later commit of the live handle";
    assert_eq!(every_read(stopped, keys, &event, task), after, "{rule}");
    let rule =
        "the stopped handle's whole scan of Subject equals the live handle's after the live write";
    assert_eq!(
        scan(stopped, RecordKind::Subject),
        scan(store, RecordKind::Subject),
        "{rule}"
    );
    let rule = "the live handle reads its own commit";
    assert_eq!(every_read(store, keys, &event, task), after, "{rule}");
    let retry = put(&with_alias(&held_subject, "retried"), Expect::Version(1));
    let whole = scan(store, RecordKind::Subject);
    let rule =
        "the stopped handle refuses a commit after it reads a later commit of the live handle";
    refused(stopped, retry, CommitError::Unavailable, rule);
    let rule = "a commit the stopped handle refuses after a live commit applies nothing";
    assert_eq!(every_read(store, keys, &event, task), after, "{rule}");
    assert_eq!(scan(store, RecordKind::Subject), whole, "{rule}");
}

/// The least task id, which the suite never mints. An entry that every record of its kind holds moves its
/// record to this task when the record leaves the read.
fn nobody() -> TaskId {
    TaskId::mint(Timestamp::from_millis(0), 0).expect("the least id time")
}

/// `record` after a commit that takes it out of `entry`'s read: an operation or a wait moves to [`nobody`], an
/// owner link becomes an agent's, a result goes back to `Claimed`, a child loses its parent and a pending event
/// is handled. A task leaves `ClaimableFrom` when it enters `Waiting`. Resetting `grants_since_step` to 0 removes
/// the task from `AtRestartBound` and keeps its `ClaimableFrom` time. An open wait leaves `OpenWaitDeadline` when
/// it settles.
fn left(entry: &IndexEntry, record: &Record) -> Record {
    match (entry, record.clone()) {
        (IndexEntry::OperationTask(_), Record::Operation(operation)) => {
            Record::Operation(Operation {
                task: nobody(),
                ..operation
            })
        }
        (IndexEntry::WaitTask(_), Record::Wait(wait)) => Record::Wait(Wait {
            task: nobody(),
            ..wait
        }),
        (IndexEntry::OwnerLinkTo(_), Record::Link(link)) => Record::Link(Link {
            origin: Origin::Agent,
            ..link
        }),
        (IndexEntry::ResultOf(_), Record::Claim(claim)) => Record::Claim(Claim {
            state: ClaimState::Claimed,
            ..claim
        }),
        (IndexEntry::ChildOf(_), Record::Task(task)) => Record::Task(Task {
            parent_task: None,
            ..task
        }),
        (IndexEntry::ClaimableFrom(_), Record::Task(task)) => Record::Task(Task {
            state: TaskState::Waiting,
            ..task
        }),
        (IndexEntry::AtRestartBound(_), Record::Task(task)) => Record::Task(Task {
            grants_since_step: 0,
            ..task
        }),
        (IndexEntry::PendingEventTask(_), event @ Record::Event(_)) => PagedRead::settled(&event),
        (IndexEntry::OpenWaitDeadline(_), wait @ Record::Wait(_)) => PagedRead::settled(&wait),
        (entry, record) => unreachable!("{entry:?} holds no {:?}", record.kind()),
    }
}

/// Four matches extend beyond the first page. Two more keys serve as unwritten cursors.
const EQUALITY_CANDIDATES: usize = PAGE_BOUND + 4 + 2;

struct EqualRead {
    name: &'static str,
    entry: IndexEntry,
    candidates: Vec<Record>,
    misses: Vec<(Record, &'static str)>,
}

/// The six equality entries' fixtures, one builder each.
fn equal_reads(mint: &mut Mint) -> Vec<EqualRead> {
    vec![
        operations_of_a_task(mint),
        owner_links_to_a_finding(mint),
        results_of_a_finding(mint),
        children_of_a_task(mint),
        pending_events_of_a_task(mint),
        waits_of_a_task(mint),
    ]
}

/// Two ids of one draw, at the later and the earlier time of [`two_times`], so their bytes differ in the time
/// alone.
fn same_draw<T>(mint: &Mint, draw: u128, id: fn(Timestamp, u128) -> Option<T>) -> (T, T) {
    let (earlier, later) = two_times(mint);
    let id = |at| id(at, draw).expect("an id time inside the id range");
    (id(later), id(earlier))
}

const OPERATION_STATES: [OperationState; 5] = [
    OperationState::Intended,
    OperationState::Dispatched,
    OperationState::Confirmed,
    OperationState::Failed,
    OperationState::Unknown,
];

/// An operation of `owner` under a destination of its own, in the state `place` names.
fn operation_for(mint: &mut Mint, owner: TaskId, place: usize) -> Record {
    let Record::Operation(mut operation) = mint.record(RecordKind::Operation, false) else {
        unreachable!("the builder builds an operation")
    };
    let destination = DestinationId::new(&mint.ascii()).expect("a valid destination");
    let effect = EffectKind::new("conformance").expect("a valid label");
    operation.id = OperationId::derive(
        operation.compartment,
        owner,
        Serves::Goal,
        &effect,
        &destination,
    );
    (operation.task, operation.destination) = (owner, destination);
    operation.state = OPERATION_STATES[place % OPERATION_STATES.len()];
    Record::Operation(operation)
}

/// The operations of one task in every state. The misses are operations of other tasks and of the task's twin,
/// and a wait and a bound event of the task. Operation ids are digests, so the 24 operations of other tasks fall
/// among the candidates' keys by the digest's order.
fn operations_of_a_task(mint: &mut Mint) -> EqualRead {
    let draw = mint.draw();
    let (task, twin) = same_draw(mint, draw, TaskId::mint);
    let candidates = (0..EQUALITY_CANDIDATES)
        .map(|place| operation_for(mint, task, place))
        .collect();
    let mut misses = Vec::new();
    for place in 0..24 {
        let owner = mint.task().id;
        misses.push((
            operation_for(mint, owner, place),
            "an operation of another task",
        ));
    }
    misses.push((
        operation_for(mint, twin, 0),
        "an operation of a task that shares the draw",
    ));
    misses.push((
        Record::Wait(wait_of(mint, task, WaitState::Open)),
        "a wait of the task",
    ));
    let mut bound = mint.event();
    bound.task = Some(task);
    misses.push((Record::Event(bound), "an event bound to the task"));
    EqualRead {
        name: "operations of a task",
        entry: IndexEntry::OperationTask(task),
        candidates,
        misses,
    }
}

/// One way a record misses an entry, with the builder of such a record.
type Miss<'a> = (&'static str, &'a dyn Fn(&mut Mint) -> Record);

/// `candidates` and `misses` interleave in mint order: after every sixth candidate the next miss of `cycle` is
/// built, so a miss of a minted kind takes a key between two candidates.
fn interleaved(
    mint: &mut Mint,
    mut candidate: impl FnMut(&mut Mint, usize) -> Record,
    cycle: &[Miss<'_>],
) -> (Vec<Record>, Vec<(Record, &'static str)>) {
    let (mut candidates, mut misses) = (Vec::new(), Vec::new());
    let mut first = cycle.iter();
    let mut next = first.by_ref().chain(cycle.iter().cycle());
    for place in 0..EQUALITY_CANDIDATES {
        candidates.push(candidate(mint, place));
        if place % 6 == 2 {
            let (how, build) = next.next().expect("a cycle of one miss or more");
            misses.push((build(mint), *how));
        }
    }
    assert!(first.as_slice().is_empty(), "each way to miss is built");
    (candidates, misses)
}

fn link_of(mint: &mut Mint, to: SubjectId, origin: Origin, place: usize) -> Record {
    let Record::Link(mut link) = mint.record(RecordKind::Link, false) else {
        unreachable!("the builder builds a link")
    };
    let kind = if place.is_multiple_of(2) {
        "judges"
    } else {
        "caused_by"
    };
    (link.to, link.origin) = (to, origin);
    link.kind = LinkKind::new(kind).expect("a valid label");
    Record::Link(link)
}

/// The owner's links to one finding, of two kinds. The misses are an agent's and an extractor's link to it, an
/// owner's link from it, an owner's link to another finding and one to the finding's twin.
fn owner_links_to_a_finding(mint: &mut Mint) -> EqualRead {
    let draw = mint.draw();
    let (finding, twin) = same_draw(mint, draw, SubjectId::mint);
    let away = |mint: &mut Mint| {
        let mut link = link_of(mint, finding, Origin::Owner, 0);
        if let Record::Link(link) = &mut link {
            (link.from, link.to) = (finding, mint.subject().id);
        }
        link
    };
    let cycle: [Miss<'_>; 5] = [
        ("an owner's link to another finding", &|mint| {
            let to = mint.subject().id;
            link_of(mint, to, Origin::Owner, 0)
        }),
        ("an agent's link to the finding", &|mint| {
            link_of(mint, finding, Origin::Agent, 0)
        }),
        ("an extractor's link to the finding", &|mint| {
            link_of(mint, finding, Origin::Extractor, 1)
        }),
        ("an owner's link from the finding", &away),
        (
            "an owner's link to a finding that shares the draw",
            &|mint| link_of(mint, twin, Origin::Owner, 0),
        ),
    ];
    let candidate = |mint: &mut Mint, place| link_of(mint, finding, Origin::Owner, place);
    let (candidates, misses) = interleaved(mint, candidate, &cycle);
    EqualRead {
        name: "owner links to a finding",
        entry: IndexEntry::OwnerLinkTo(finding),
        candidates,
        misses,
    }
}

fn claim_of(mint: &mut Mint, subject: SubjectId, state: ClaimState) -> Record {
    let Record::Claim(mut claim) = mint.record(RecordKind::Claim, false) else {
        unreachable!("the builder builds a claim")
    };
    (claim.subject, claim.state) = (subject, state);
    Record::Claim(claim)
}

/// The verified and disputed claims about one finding. The misses are a claimed claim about it, a verified claim
/// about another finding and one about the finding's twin, and an owner's link to it.
fn results_of_a_finding(mint: &mut Mint) -> EqualRead {
    let draw = mint.draw();
    let (finding, twin) = same_draw(mint, draw, SubjectId::mint);
    let cycle: [Miss<'_>; 4] = [
        ("a verified claim about another finding", &|mint| {
            let other = mint.subject().id;
            claim_of(mint, other, ClaimState::Verified)
        }),
        ("a claimed claim about the finding", &|mint| {
            claim_of(mint, finding, ClaimState::Claimed)
        }),
        (
            "a verified claim about a finding that shares the draw",
            &|mint| claim_of(mint, twin, ClaimState::Verified),
        ),
        ("an owner's link to the finding", &|mint| {
            link_of(mint, finding, Origin::Owner, 0)
        }),
    ];
    let candidate = |mint: &mut Mint, place: usize| {
        let state = if place.is_multiple_of(2) {
            ClaimState::Verified
        } else {
            ClaimState::Disputed
        };
        claim_of(mint, finding, state)
    };
    let (candidates, misses) = interleaved(mint, candidate, &cycle);
    EqualRead {
        name: "results of a finding",
        entry: IndexEntry::ResultOf(finding),
        candidates,
        misses,
    }
}

const TASK_STATES: [TaskState; 5] = [
    TaskState::Pending,
    TaskState::Running,
    TaskState::Waiting,
    TaskState::Done,
    TaskState::Cancelled,
];

/// A task under `parent`, in the state `place` names; a running task holds a lease.
fn child_of(mint: &mut Mint, parent: Option<TaskId>, place: usize) -> Record {
    let mut task = mint.task();
    task.parent_task = parent;
    task.state = TASK_STATES[place % TASK_STATES.len()];
    if task.state == TaskState::Running {
        task.lease_holder =
            Some(WorkerId::mint(mint.ids, mint.draw()).expect("an id time inside the id range"));
        task.lease_expires_at = Some(mint.at);
    }
    Record::Task(task)
}

/// The children of one task in every state. The misses are a task with no parent, children of another task and
/// of the task's twin, the parent itself and an operation of the parent.
fn children_of_a_task(mint: &mut Mint) -> EqualRead {
    let draw = mint.draw();
    let (parent, twin) = same_draw(mint, draw, TaskId::mint);
    let cycle: [Miss<'_>; 4] = [
        ("a child of another task", &|mint| {
            let other = mint.task().id;
            child_of(mint, Some(other), 0)
        }),
        ("a task with no parent", &|mint| child_of(mint, None, 0)),
        ("a child of a task that shares the draw", &|mint| {
            child_of(mint, Some(twin), 1)
        }),
        ("an operation of the parent", &|mint| {
            operation_for(mint, parent, 0)
        }),
    ];
    let candidate = |mint: &mut Mint, place| child_of(mint, Some(parent), place);
    let (candidates, mut misses) = interleaved(mint, candidate, &cycle);
    let Record::Task(task) = child_of(mint, None, 0) else {
        unreachable!("the builder builds a task")
    };
    misses.push((Record::Task(Task { id: parent, ..task }), "the parent task"));
    EqualRead {
        name: "children of a task",
        entry: IndexEntry::ChildOf(parent),
        candidates,
        misses,
    }
}

fn event_for(mint: &mut Mint, task: Option<TaskId>, status: EventStatus) -> Record {
    let mut event = mint.event();
    (event.task, event.status) = (task, status);
    Record::Event(event)
}

/// The pending events bound to one task, with and without a correlation id. The misses are a handled event of
/// the task, an unbound pending event, pending events of another task and of the task's twin, and a wait of
/// the task.
fn pending_events_of_a_task(mint: &mut Mint) -> EqualRead {
    let draw = mint.draw();
    let (task, twin) = same_draw(mint, draw, TaskId::mint);
    let cycle: [Miss<'_>; 5] = [
        ("a pending event of another task", &|mint| {
            let other = mint.task().id;
            event_for(mint, Some(other), EventStatus::Pending)
        }),
        ("a handled event of the task", &|mint| {
            event_for(mint, Some(task), EventStatus::Handled)
        }),
        ("a pending event bound to no task", &|mint| {
            event_for(mint, None, EventStatus::Pending)
        }),
        ("a pending event of a task that shares the draw", &|mint| {
            event_for(mint, Some(twin), EventStatus::Pending)
        }),
        ("a wait of the task", &|mint| {
            Record::Wait(wait_of(mint, task, WaitState::Open))
        }),
    ];
    let candidate = |mint: &mut Mint, place: usize| {
        let mut event = event_for(mint, Some(task), EventStatus::Pending);
        if let Record::Event(event) = &mut event
            && place % 2 == 1
        {
            event.correlation_id = Some(correlation_id(mint));
        }
        event
    };
    let (candidates, misses) = interleaved(mint, candidate, &cycle);
    let correlated =
        |record: &Record| matches!(record, Record::Event(event) if event.correlation_id.is_some());
    let rule = "a pending event of the task holds a correlation id";
    assert!(candidates.iter().any(correlated), "{rule}");
    let rule = "the candidates at the odd places, and no others, hold a correlation id";
    let turns = [false, true].repeat(EQUALITY_CANDIDATES / 2);
    assert!(candidates.iter().map(correlated).eq(turns), "{rule}");
    EqualRead {
        name: "pending events of a task",
        entry: IndexEntry::PendingEventTask(task),
        candidates,
        misses,
    }
}

const WAIT_STATES: [WaitState; 4] = [
    WaitState::Open,
    WaitState::Completed,
    WaitState::TimedOut,
    WaitState::Cancelled,
];

/// The waits of one task in every state. The misses are waits of another task and of the task's twin, a bound
/// event of the task and an operation of the task.
fn waits_of_a_task(mint: &mut Mint) -> EqualRead {
    let draw = mint.draw();
    let (task, twin) = same_draw(mint, draw, TaskId::mint);
    let cycle: [Miss<'_>; 4] = [
        ("a wait of another task", &|mint| {
            let other = mint.task().id;
            Record::Wait(wait_of(mint, other, WaitState::Open))
        }),
        ("a wait of a task that shares the draw", &|mint| {
            Record::Wait(wait_of(mint, twin, WaitState::Completed))
        }),
        ("an event bound to the task", &|mint| {
            event_for(mint, Some(task), EventStatus::Pending)
        }),
        ("an operation of the task", &|mint| {
            operation_for(mint, task, 0)
        }),
    ];
    let candidate = |mint: &mut Mint, place: usize| {
        Record::Wait(wait_of(mint, task, WAIT_STATES[place % WAIT_STATES.len()]))
    };
    let (candidates, misses) = interleaved(mint, candidate, &cycle);
    EqualRead {
        name: "waits of a task",
        entry: IndexEntry::WaitTask(task),
        candidates,
        misses,
    }
}

/// Runs the paged reads' rules over each equality entry's fixture, then the landed reads' agreement with
/// `records_with` and the three time-ordered entries. `conformance_indexed` calls it once, after the landed rules.
fn entries_hold_their_records(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    mint: &mut Mint,
    landed: [&Paged; 2],
) {
    landed_reads_agree_with_records_with(store, landed);
    for read in equal_reads(mint) {
        equal_read_holds_its_rules(store, other, read, mint.task().id);
    }
    for index in [
        DueIndex::ClaimableFrom,
        DueIndex::OpenWaitDeadline,
        DueIndex::AtRestartBound,
    ] {
        due_read_holds_its_rules(store, other, mint, index);
    }
    for read in exact_time_reads(store, mint) {
        equal_read_holds_its_rules(store, other, read, mint.task().id);
    }
}

/// Exact-time `records_with` reads share the equality-read contract.
fn exact_time_reads(store: &dyn RecordStore, mint: &mut Mint) -> Vec<EqualRead> {
    // The three selectors start at residues 0, 2 and 4 modulo eight and step by eight, so they stay apart when an
    // index skips occupied times.
    let unused = |index: DueIndex, start: u64| {
        let occupied: BTreeSet<_> = scan(store, index.kind())
            .iter()
            .filter_map(|row| index.time_of(row.record()))
            .collect();
        (start..u64::MAX - 1)
            .step_by(8)
            .find(|&time| !occupied.contains(&Timestamp::from_millis(time)))
            .expect("an unused exact-time selector")
    };
    vec![
        tasks_claimable_from_a_time(
            mint,
            DueIndex::ClaimableFrom,
            unused(DueIndex::ClaimableFrom, 1 << 41),
        ),
        open_waits_due_at_a_time(mint, unused(DueIndex::OpenWaitDeadline, (1 << 41) + 4)),
        tasks_claimable_from_a_time(
            mint,
            DueIndex::AtRestartBound,
            unused(DueIndex::AtRestartBound, (1 << 41) + 2),
        ),
    ]
}

fn tasks_claimable_from_a_time(mint: &mut Mint, index: DueIndex, t: u64) -> EqualRead {
    let (pending, running) = (TaskState::Pending, TaskState::Running);
    let bound = index == DueIndex::AtRestartBound;
    let count = if bound {
        crate::verbs::RESTART_BOUND
    } else {
        0
    };
    let task =
        |mint: &mut Mint, state, created, expiry| counted_task(mint, state, created, expiry, count);
    let shared: [Miss<'_>; 7] = [
        ("a pending task created one millisecond earlier", &|mint| {
            task(mint, pending, t - 1, None)
        }),
        ("a pending task created one millisecond later", &|mint| {
            task(mint, pending, t + 1, None)
        }),
        ("a running task whose lease expires at the time", &|mint| {
            task(mint, running, t, Some(t))
        }),
        (
            "a task created at the time whose lease expired earlier",
            &|mint| task(mint, pending, t, Some(t - 2)),
        ),
        ("a waiting task created at the time", &|mint| {
            task(mint, TaskState::Waiting, t, None)
        }),
        ("a finished task created at the time", &|mint| {
            task(mint, TaskState::Done, t, None)
        }),
        ("an open wait whose deadline is the time", &|mint| {
            due_wait(mint, WaitState::Open, t)
        }),
    ];
    let below: Miss<'_> = (
        "a task claimable at the time one grant below the bound",
        &|mint| counted_task(mint, pending, t, None, crate::verbs::RESTART_BOUND - 1),
    );
    let cycle: Vec<Miss<'_>> = shared.into_iter().chain(bound.then_some(below)).collect();
    let cycle = &cycle[..];
    let candidate = |mint: &mut Mint, place: usize| match place % 3 {
        0 => task(mint, pending, t, None),
        1 => task(mint, running, 0, Some(t - 1)),
        _ => task(mint, pending, t + 1, Some(t - 1)),
    };
    let (candidates, misses) = interleaved(mint, candidate, cycle);
    let claimable = |(record, _): &(Record, &str)| {
        let leased = matches!(record, Record::Task(task) if task.lease_expires_at.is_some());
        Some((index.time_of(record)?.as_millis(), leased))
    };
    let near: BTreeSet<(u64, bool)> = misses.iter().filter_map(claimable).collect();
    let both = [(t - 1, false), (t - 1, true), (t + 1, false), (t + 1, true)];
    let rule = "the claimable misses stand one millisecond before and after the time, with a lease and without one";
    assert_eq!(near, BTreeSet::from(both), "{rule}");
    let class = |record: &Record| match record {
        Record::Task(task) => (
            task.state,
            task.lease_expires_at.is_some(),
            task.created_at.as_millis() > t,
        ),
        other => unreachable!(
            "a candidate of the claimable tasks is a task, not a {:?}",
            other.kind()
        ),
    };
    // `land_paged` reserves the second candidate in key order as a gap, so `candidates[PAGE_BOUND + 1]` is the
    // first stored match past the first full page.
    let past: Vec<(TaskState, bool, bool)> = candidates[PAGE_BOUND + 1..PAGE_BOUND + 4]
        .iter()
        .map(class)
        .collect();
    let classes = [
        (pending, false, false),
        (running, true, false),
        (pending, true, true),
    ];
    let each = classes.iter().all(|class| past.contains(class));
    let rule = "past the first full page stand a match without a lease, a running match and a leased match created later";
    assert_eq!((past.len(), each), (classes.len(), true), "{rule}");
    EqualRead {
        name: if bound {
            "tasks at the restart bound from a time"
        } else {
            "tasks claimable from a time"
        },
        entry: due_entry(index, Timestamp::from_millis(t)),
        candidates,
        misses,
    }
}

fn open_waits_due_at_a_time(mint: &mut Mint, t: u64) -> EqualRead {
    let cycle: [Miss<'_>; 6] = [
        (
            "an open wait whose deadline is one millisecond earlier",
            &|mint| due_wait(mint, WaitState::Open, t - 1),
        ),
        (
            "an open wait whose deadline is one millisecond later",
            &|mint| due_wait(mint, WaitState::Open, t + 1),
        ),
        ("a completed wait whose deadline is the time", &|mint| {
            due_wait(mint, WaitState::Completed, t)
        }),
        ("a timed-out wait whose deadline is the time", &|mint| {
            due_wait(mint, WaitState::TimedOut, t)
        }),
        ("a cancelled wait whose deadline is the time", &|mint| {
            due_wait(mint, WaitState::Cancelled, t)
        }),
        ("a pending task created at the time", &|mint| {
            due_task(mint, TaskState::Pending, t, None)
        }),
    ];
    let candidate = |mint: &mut Mint, _| due_wait(mint, WaitState::Open, t);
    let (candidates, misses) = interleaved(mint, candidate, &cycle);
    let deadline = |(record, _): &(Record, &str)| DueIndex::OpenWaitDeadline.time_of(record);
    let near: BTreeSet<Timestamp> = misses.iter().filter_map(deadline).collect();
    let both = [t - 1, t + 1].map(Timestamp::from_millis);
    let rule =
        "the misses that hold a deadline entry are due one millisecond before and after the time";
    assert_eq!(near, BTreeSet::from(both), "{rule}");
    EqualRead {
        name: "open waits due at a time",
        entry: IndexEntry::OpenWaitDeadline(Timestamp::from_millis(t)),
        candidates,
        misses,
    }
}

/// `records_with` over the entry of each landed paged read returns that read's pages, and over the delivery and
/// source entries of the correlation fixture's first event it returns the delivery read's event and as many
/// events as the summary counts.
fn landed_reads_agree_with_records_with(store: &dyn RecordStore, landed: [&Paged; 2]) {
    for paged in landed {
        let with = PagedRead::With(paged.read.entry());
        for size in [1, PAGE_BOUND] {
            let limit = PageLimit::new(size).expect("a limit from 1 to the page bound");
            let rule = format!(
                "records_with over a landed entry agrees with its paged read in pages of {size}"
            );
            let landed = read_in_pages(store, &paged.read, limit, |_| {});
            assert_eq!(read_in_pages(store, &with, limit, |_| {}), landed, "{rule}");
        }
    }
    let Record::Event(event) = landed[0].rows[0].record() else {
        unreachable!("the correlation fixture holds events")
    };
    let delivery = IndexEntry::Delivery(event.delivery_id.clone());
    let first = store
        .records_with(&delivery, None, PageLimit::new(1).expect("a limit of one"))
        .expect("records_with answers");
    let rule = "records_with over a delivery entry starts at the event the delivery read returns";
    assert_eq!(
        first.first(),
        by_delivery(store, &event.delivery_id).as_ref(),
        "{rule}"
    );
    let source = event.delivery_id.source();
    let pending = read_in_pages(
        store,
        &PagedRead::With(IndexEntry::PendingSource(source.clone())),
        PageLimit::MAX,
        |_| {},
    );
    let rule = "records_with over a source entry returns as many events as the summary counts";
    assert_eq!(pending.len(), summary(store, source).count(), "{rule}");
    let entries = [
        IndexEntry::PendingSource(source.clone()),
        IndexEntry::Delivery(event.delivery_id.clone()),
    ];
    for entry in entries {
        let read = PagedRead::With(entry);
        let rule =
            "records_with over a source or a delivery entry equals a filter of scan in key order";
        let walked = read_in_pages(store, &read, PageLimit::MAX, |_| {});
        assert_eq!(walked, filtered_scan(store, &read), "{rule}");
    }
}

/// A key of the earliest kind whose bytes are the greatest, and one of the latest kind whose bytes are the
/// least, so a cursor compared by its bytes alone falls on the wrong side of every match.
fn cursors_of_other_kinds() -> (Key, Key) {
    let latest = Timestamp::from_millis(LAST_ID_MILLI);
    let earlier = ScopeId::mint(latest, u128::MAX).expect("an id time inside the id range");
    let later = NoteId::mint(Timestamp::from_millis(0), 0).expect("an id time inside the id range");
    (Key::Scope(earlier), Key::Note(later))
}

/// The suite's cursors for the rules of [`IndexEntry::Source`]: four past a full page.
const SOURCE_CURSORS: usize = PAGE_BOUND + 4;

/// The initial scan accounts for preexisting cursors. Each subsequent expectation comes from a fixture write.
/// The stopped handle refuses a commit before its first `Source` read. Both readers probe the changed cursor
/// before a scan can refresh a stale index.
fn source_holds_its_rules(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    stopped: &dyn RecordStore,
    mint: &mut Mint,
) {
    let read = PagedRead::With(IndexEntry::Source);
    let mut expected = scan(store, RecordKind::SourceCursor);
    let failure = || PortError::new(PortErrorKind::Unavailable, "conformance");
    let mut fixture: Vec<Record> = (0..SOURCE_CURSORS)
        .map(|place| {
            let Record::SourceCursor(mut cursor) = mint.record(RecordKind::SourceCursor, false)
            else {
                unreachable!("the builder builds a cursor")
            };
            if place % 3 == 0 {
                cursor.last_failure = Some(IntakeFailure::new(mint.at, failure()));
            }
            Record::SourceCursor(cursor)
        })
        .collect();
    let stem = mint.ascii();
    for (record, tail) in fixture.iter_mut().zip(["Za", "aZ", "aZ~"]) {
        if let Record::SourceCursor(cursor) = record {
            cursor.source = Mint::label(&format!("{stem}{tail}"), SourceId::new);
        }
    }
    for batch in fixture
        .iter()
        .rev()
        .collect::<Vec<_>>()
        .chunks(TRANSACTION_BOUND)
    {
        lands(store, put_all(batch.iter().copied()), "the cursors land");
    }
    expected.extend(
        fixture
            .iter()
            .cloned()
            .map(|record| Versioned::new(record, 1)),
    );
    expected.sort_by_key(|row| row.record().key());
    source_pages_are_slices(store, &read, &expected);
    let gap = Key::SourceCursor(source_id(&format!("{stem}aZ!")));
    let rule = "Source: an unstored source key bounds the page";
    assert_eq!(get(store, &gap), None, "{rule}");
    let start = expected.partition_point(|row| row.record().key() < gap);
    let page = read.page(store, Some(gap), PageLimit::MAX);
    assert_eq!(
        page,
        expected[start..expected.len().min(start + PAGE_BOUND)],
        "{rule}"
    );
    let (earlier, later) = cursors_of_other_kinds();
    let rule = "Source: a cursor of an earlier kind starts at the first match";
    let page = read.page(store, Some(earlier), PageLimit::MAX);
    assert_eq!(page.as_slice(), &expected[..PAGE_BOUND], "{rule}");
    let rule = "Source: a cursor of a later kind returns no record";
    assert!(
        read.page(store, Some(later), PageLimit::MAX).is_empty(),
        "{rule}"
    );
    let subjects = scan(store, RecordKind::Subject);
    let rule = "the stopped handle refuses every commit with Unavailable";
    refused(stopped, Transaction::new(), CommitError::Unavailable, rule);
    let rule = "a commit the stopped handle refuses applies nothing";
    assert_eq!(scan(store, RecordKind::Subject), subjects, "{rule}");
    stopped_handle_refuses_commits(store, stopped, mint);
    let middle = PageLimit::new(PAGE_BOUND / 2 + 1).expect("a limit from 1 to the page bound");
    let rule = "Source: the stopped handle pages the cursors as the live handle does";
    assert_eq!(
        read_in_pages(stopped, &read, middle, |_| {}),
        expected,
        "{rule}"
    );
    // The name sorts after every fixture name, so after the first full page whatever names other rows hold, and
    // a stored name past it keeps its place in the expected rows.
    let name = format!("\u{10ffff}{}", mint.ascii());
    let Record::SourceCursor(mut past) = mint.record(RecordKind::SourceCursor, false) else {
        unreachable!("the builder builds a cursor")
    };
    past.source = Mint::label(&name, SourceId::new);
    let past = Versioned::new(Record::SourceCursor(past), 1);
    let mut pending = Some(past.record().clone());
    let walked = read_in_pages(store, &read, PageLimit::MAX, |_| {
        let rule = "the other handle commits a cursor past the last key between two pages";
        if let Some(record) = pending.take() {
            lands(other, put_all([&record]), rule);
        }
    });
    let rule =
        "Source: a cursor committed past the last key between two pages is in the continuation";
    assert!(pending.is_none(), "{rule}");
    expected.push(past);
    expected.sort_by_key(|row| row.record().key());
    assert_eq!(walked, expected, "{rule}");
    let rule =
        "Source: after a new cursor lands, the stopped handle pages it as the live handle does";
    assert_eq!(
        read_in_pages(stopped, &read, middle, |_| {}),
        expected,
        "{rule}"
    );
    let Record::SourceCursor(held) = fixture[SOURCE_CURSORS / 2].clone() else {
        unreachable!("the fixture holds cursors")
    };
    let key = Key::SourceCursor(held.source.clone());
    let place = expected.partition_point(|row| row.record().key() < key);
    let before = place.checked_sub(1).map(|at| expected[at].record().key());
    let probe = |handle: &dyn RecordStore| read.page(handle, before.clone(), middle);
    let mut moved = Vec::new();
    let mut cursor = held;
    for change in 0..3 {
        match change {
            0 => {
                cursor.position =
                    Position::new(cursor.position.get() + 1).expect("a valid position")
            }
            1 => cursor.checked_at = Some(mint.at),
            _ => cursor.last_failure = Some(IntakeFailure::new(mint.at, failure())),
        }
        moved.push(cursor.clone());
    }
    for handle in [store, stopped] {
        let rule = "Source: the page that starts at a cursor holds it first";
        let first = probe(handle).first().map(|row| row.record().key());
        assert_eq!(first, Some(key.clone()), "{rule}");
    }
    for (version, cursor) in (1..).zip(moved) {
        let changed = Record::SourceCursor(cursor);
        lands(
            other,
            put(&changed, Expect::Version(version)),
            "a cursor is put again",
        );
        let held = Versioned::new(changed, version + 1);
        expected[place] = held.clone();
        let kept =
            "Source: a put that changes a cursor's position, check or failure keeps it in the read";
        let live = format!("{kept}, read before any scan");
        let live = live.as_str();
        let halted = "Source: after a put, the stopped handle pages the changed cursor as the live handle does";
        // Each handle reads first after one of the puts, so neither reads a row the other's read refreshed.
        let probes = [(store, live), (stopped, halted)];
        for at in [version % 2, 1 - version % 2] {
            let (handle, rule) = probes[usize::from(at == 1)];
            assert_eq!(probe(handle).first(), Some(&held), "{rule}");
        }
        let indexed = read_in_pages(store, &read, PageLimit::MAX, |_| {});
        let rule = "Source: a cursor update preserves every other source row";
        assert_eq!(indexed, expected, "{rule}");
        let paged = read_in_pages(stopped, &read, middle, |_| {});
        assert_eq!(paged, expected, "{halted}");
        assert_eq!(
            paged,
            read_in_pages(store, &read, middle, |_| {}),
            "{halted}"
        );
        let rule = "Source: after a put, the stopped handle's pages at the largest limit equal the live handle's";
        let at_most = read_in_pages(stopped, &read, PageLimit::MAX, |_| {});
        assert_eq!(at_most, indexed, "{rule}");
        source_pages_are_slices(store, &read, &expected);
    }
}

/// `expected` includes preexisting `SourceCursor` rows and accounts for the suite's inserts and updates.
#[track_caller]
fn source_pages_are_slices(store: &dyn RecordStore, read: &PagedRead, expected: &[Versioned]) {
    let whole = filtered_scan(store, read);
    assert_eq!(
        whole, expected,
        "Source: the scan holds every expected cursor"
    );
    for size in [1, PAGE_BOUND / 2 + 1, PAGE_BOUND] {
        let limit = PageLimit::new(size).expect("a limit from 1 to the page bound");
        let rule = format!(
            "Source: each page of {size} equals the same slice of a filter of scan over the whole store"
        );
        assert_eq!(read_in_pages(store, read, limit, |_| {}), whole, "{rule}");
    }
}

const PENDING_ORDER: &str = "pending events of a source: a page holds its events in key order";
const PENDING_CURSOR: &str = "pending events of a source: a page starts past `after`, at the least id with no \
    cursor, and a cursor may name an event that left the read or an id that was never stored";
const PENDING_LIMIT: &str = "pending events of a source: a page holds at most its limit, and a page shorter \
    than its limit is the last";
const PENDING_TASK: &str = "pending events of a source: a row answers its event's task, and none for an event with no task";
const PENDING_CORRELATION: &str = "pending events of a source: a row answers its event's correlation id, and \
    none for an event with none";
const PENDING_COMPARTMENT: &str =
    "pending events of a source: a row answers its own event's compartment";
const PENDING_LEFT: &str = "pending events of a source: an event marked Handled between two pages is in no \
    later page, and the walk holds every other event once";
const PENDING_EQUAL: &str = "pending events of a source: a page holds the ids of records_with under the \
    source's entry, cursor and limit, in its order, and each row equals PendingEvent::of of that record's event";
const PENDING_HANDLES: &str = "pending events of a source: the other handle and the stopped handle answer as \
    the live handle does, and a refused commit changes no answer";

#[track_caller]
fn pending_page(
    store: &dyn RecordStore,
    source: &SourceId,
    after: Option<EventId>,
    limit: PageLimit,
) -> Vec<PendingEvent> {
    store
        .pending_of(source, after, limit)
        .expect("the pending read answers")
}

#[track_caller]
fn judged_pending_page(
    store: &dyn RecordStore,
    source: &SourceId,
    after: Option<EventId>,
    limit: PageLimit,
) -> Vec<PendingEvent> {
    let page = pending_page(store, source, after, limit);
    assert!(page.len() <= limit.get(), "{PENDING_LIMIT}");
    let ascending = page.windows(2).all(|pair| pair[0].id < pair[1].id);
    assert!(ascending, "{PENDING_ORDER}");
    let past = page
        .iter()
        .all(|row| after.is_none_or(|after| row.id > after));
    assert!(past, "{PENDING_CURSOR}");
    let entry = IndexEntry::PendingSource(source.clone());
    let cursor = after.map(Key::Event);
    let with = store
        .records_with(&entry, cursor.as_ref(), limit)
        .expect("records_with answers");
    let keys: Vec<Key> = with.iter().map(|row| row.record().key()).collect();
    let ids: Vec<Key> = page.iter().map(|row| Key::Event(row.id)).collect();
    assert_eq!(ids, keys, "{PENDING_EQUAL}");
    for (row, held) in page.iter().zip(&with) {
        let Record::Event(event) = held.record() else {
            unreachable!("an event key holds an event")
        };
        assert_eq!(row.task, event.task, "{PENDING_TASK}");
        assert_eq!(
            row.correlation_id, event.correlation_id,
            "{PENDING_CORRELATION}"
        );
        assert_eq!(row.compartment, event.compartment, "{PENDING_COMPARTMENT}");
        assert_eq!(*row, PendingEvent::of(event), "{PENDING_EQUAL}");
    }
    page
}

#[track_caller]
fn walk_pending(
    store: &dyn RecordStore,
    limit: PageLimit,
    mut page: impl FnMut(Option<EventId>, PageLimit) -> Vec<PendingEvent>,
    mut between: impl FnMut(),
) -> Vec<PendingEvent> {
    let (mut rows, mut after, mut budget) = (Vec::new(), None, PageBudget::new());
    for pages in 0.. {
        budget.admit(pages, store, RecordKind::Event, limit, PENDING_LIMIT);
        let next = page(after, limit);
        rows.extend(next.iter().copied());
        let Some(last) = next.last().filter(|_| next.len() == limit.get()) else {
            return rows;
        };
        after = Some(last.id);
        between();
    }
    unreachable!("the page budget ends the walk")
}

fn max_page_past(rows: &[PendingEvent], cursor: EventId) -> Vec<PendingEvent> {
    let past = rows.iter().filter(|row| row.id > cursor);
    past.take(PAGE_BOUND).copied().collect()
}

fn event_id(key: &Key) -> EventId {
    match key {
        Key::Event(id) => *id,
        other => unreachable!("an event fixture's cursor is no {:?}", other.kind()),
    }
}

fn pending_fixture(store: &dyn RecordStore, mint: &mut Mint, events: &Paged) -> Vec<Event> {
    let mut fixture: Vec<Event> = events
        .rows
        .iter()
        .map(|row| match row.record() {
            Record::Event(event) => event.clone(),
            other => unreachable!("the correlation fixture holds no {:?}", other.kind()),
        })
        .collect();
    let source = fixture[0].delivery_id.source().clone();
    let plain = mint.event();
    let bound = mint.event();
    for mut event in [plain, claimed(mint, bound)] {
        event.delivery_id = delivery(source.as_str(), &mint.text());
        put_new(store, &Record::Event(event.clone()));
        fixture.push(event);
    }
    fixture.sort_by_key(|event| event.id);
    let compartments: BTreeSet<CompartmentId> =
        fixture.iter().map(|event| event.compartment).collect();
    let held = [
        fixture.iter().any(|event| event.task.is_some()),
        fixture.iter().any(|event| event.task.is_none()),
        fixture.iter().any(|event| event.correlation_id.is_some()),
        fixture.iter().any(|event| event.correlation_id.is_none()),
        compartments.len() > 1,
        fixture
            .iter()
            .any(|event| event.task.is_some() && event.correlation_id.is_none()),
    ];
    let rule = "pending events of a source: the fixture holds events with a task and with none, with a \
        correlation id and with none, in more than one compartment, and an event with a task and no \
        correlation id";
    assert_eq!(held, [true; 6], "{rule}");
    fixture
}

#[track_caller]
fn walk_alike(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    stopped: &dyn RecordStore,
    source: &SourceId,
) -> Vec<PendingEvent> {
    let pages = |after, limit| {
        let page = pending_page(store, source, after, limit);
        for handle in [other, stopped] {
            let answer = pending_page(handle, source, after, limit);
            assert_eq!(answer, page, "{PENDING_HANDLES}");
        }
        page
    };
    walk_pending(store, PageLimit::MAX, pages, || {})
}

fn walk_at_the_bound_passes_a_left_event(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    source: &SourceId,
    expected: &[PendingEvent],
) {
    let marked = expected[PAGE_BOUND].id;
    let first_of_page_two = Key::Event(marked);
    let held = get(store, &first_of_page_two).expect("the event to mark");
    let (version, pending) = (held.version(), held.into_record());
    assert!(
        matches!(pending, Record::Event(_)),
        "an event key holds an event"
    );
    let mut mark = Some(put(&PagedRead::settled(&pending), Expect::Version(version)));
    let unjudged = |after, limit| pending_page(store, source, after, limit);
    let walked = walk_pending(store, PageLimit::MAX, unjudged, || {
        if let Some(transaction) = mark.take() {
            let rule = "the other handle marks an event past the cursor Handled between two pages";
            lands(other, transaction, rule);
        }
    });
    let left: Vec<PendingEvent> = expected
        .iter()
        .filter(|row| row.id != marked)
        .copied()
        .collect();
    assert!(mark.is_none(), "{PENDING_LEFT}");
    assert_eq!(walked, left, "{PENDING_LEFT}");
    let page = judged_pending_page(store, source, Some(marked), PageLimit::MAX);
    assert_eq!(page, max_page_past(&left, marked), "{PENDING_CURSOR}");
    let rule = "the live handle puts the event back";
    lands(store, put(&pending, Expect::Version(version + 1)), rule);
}

fn pending_of_holds_its_rules(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    stopped: &dyn RecordStore,
    mint: &mut Mint,
    events: &Paged,
) {
    let fixture = pending_fixture(store, mint, events);
    let source = fixture[0].delivery_id.source().clone();
    let expected: Vec<PendingEvent> = fixture.iter().map(PendingEvent::of).collect();
    let judged = |after, limit| judged_pending_page(store, &source, after, limit);
    for size in [PAGE_BOUND, PAGE_BOUND / 2 + 1, 2, 1] {
        let limit = PageLimit::new(size).expect("a limit from 1 to the page bound");
        let walked = walk_pending(store, limit, judged, || {});
        assert_eq!(walked, expected, "{PENDING_LIMIT}");
    }
    let first = judged_pending_page(store, &source, None, PageLimit::MAX);
    assert_eq!(
        first.as_slice(),
        &expected[..PAGE_BOUND],
        "{PENDING_CURSOR}"
    );
    let last = expected.last().expect("the fixture's last event").id;
    let cursors = [&events.gap, &events.past, &events.foreign].map(event_id);
    for cursor in cursors.into_iter().chain([last]) {
        let page = judged_pending_page(store, &source, Some(cursor), PageLimit::MAX);
        assert_eq!(page, max_page_past(&expected, cursor), "{PENDING_CURSOR}");
    }
    let half = PageLimit::new(PAGE_BOUND / 2 + 1).expect("a limit from 1 to the page bound");
    let rule =
        "the walk with a mark between two pages takes a limit of more than half the page bound";
    assert!(half.get() > PAGE_BOUND / 2, "{rule}");
    let marked = fixture[half.get()].id;
    let held = get(store, &Key::Event(marked)).expect("the event to mark");
    let (version, pending) = (held.version(), held.into_record());
    assert!(
        matches!(pending, Record::Event(_)),
        "an event key holds an event"
    );
    let mut mark = Some(put(&PagedRead::settled(&pending), Expect::Version(version)));
    let unjudged = |after, limit| pending_page(store, &source, after, limit);
    let walked = walk_pending(store, half, unjudged, || {
        if let Some(transaction) = mark.take() {
            let rule = "the other handle marks an event past the cursor Handled between two pages";
            lands(other, transaction, rule);
        }
    });
    let left: Vec<PendingEvent> = expected
        .iter()
        .filter(|row| row.id != marked)
        .copied()
        .collect();
    assert!(mark.is_none(), "{PENDING_LEFT}");
    assert_eq!(walked, left, "{PENDING_LEFT}");
    let first = judged_pending_page(store, &source, None, PageLimit::MAX);
    assert_eq!(first.as_slice(), &left[..PAGE_BOUND], "{PENDING_CURSOR}");
    let page = judged_pending_page(store, &source, Some(marked), PageLimit::MAX);
    assert_eq!(page, max_page_past(&left, marked), "{PENDING_CURSOR}");
    let before = walk_alike(store, other, stopped, &source);
    let rule = "a put back under the version before the mark conflicts";
    let failure = CommitError::Conflict(Key::Event(marked));
    refused(
        store,
        put(&pending, Expect::Version(version)),
        failure,
        rule,
    );
    let rule = "the stopped handle refuses the put back with Unavailable";
    let failure = CommitError::Unavailable;
    refused(
        stopped,
        put(&pending, Expect::Version(version + 1)),
        failure,
        rule,
    );
    let refusals = walk_alike(store, other, stopped, &source);
    assert_eq!(refusals, before, "{PENDING_HANDLES}");
    let rule = "the live handle puts the event back";
    lands(store, put(&pending, Expect::Version(version + 1)), rule);
    let landed = walk_alike(store, other, stopped, &source);
    assert_eq!(landed, expected, "{PENDING_HANDLES}");
    walk_at_the_bound_passes_a_left_event(store, other, &source, &expected);
    let twins = [
        source_id(&source.as_str().to_ascii_uppercase()),
        source_id(&format!("{} ", source.as_str())),
        source_id(&format!("{}\0", source.as_str())),
        source_id(&decomposed(source.as_str())),
        source_id(&mint.text()),
    ];
    for twin in &twins {
        let page = judged_pending_page(store, twin, None, PageLimit::MAX);
        assert!(page.is_empty(), "{PENDING_EQUAL}");
    }
    let plain = fixture
        .iter()
        .position(|event| event.task.is_none() && event.correlation_id.is_none())
        .expect("the fixture's event with no task and no correlation id");
    let bare = (fixture[plain].task, fixture[plain].correlation_id);
    let rule = "the event to change holds no task and no correlation id";
    assert_eq!(bare, (None, None), "{rule}");
    let lent = fixture
        .iter()
        .find(|event| event.task.is_some() && event.compartment != fixture[plain].compartment)
        .expect("an event with a task in another compartment");
    let rule = "the lent event holds a correlation id";
    assert!(lent.correlation_id.is_some(), "{rule}");
    let shared = Event {
        task: lent.task,
        correlation_id: lent.correlation_id,
        compartment: lent.compartment,
        ..fixture[plain].clone()
    };
    let rule = "the changed event holds the lent correlation id, and another task and compartment than the fixture's";
    assert_eq!(shared.correlation_id, lent.correlation_id, "{rule}");
    assert_ne!(shared.task, fixture[plain].task, "{rule}");
    assert_ne!(shared.compartment, fixture[plain].compartment, "{rule}");
    let held = get(store, &Key::Event(shared.id)).expect("the event to change");
    let (version, stored) = (held.version(), held.into_record());
    let rule = "the live handle puts a pending event back with another task, correlation id and compartment";
    let transaction = put(&Record::Event(shared.clone()), Expect::Version(version));
    lands(store, transaction, rule);
    let mut rows = expected.clone();
    rows[plain] = PendingEvent::of(&shared);
    let walked = walk_pending(store, PageLimit::MAX, judged, || {});
    assert_eq!(walked, rows, "{PENDING_EQUAL}");
    let rule = "the live handle puts the event back as it stood";
    lands(store, put(&stored, Expect::Version(version + 1)), rule);
    let walked = walk_pending(store, PageLimit::MAX, judged, || {});
    assert_eq!(walked, expected, "{PENDING_EQUAL}");
    let changed = Event {
        task: lent.task,
        correlation_id: Some(correlation_id(mint)),
        compartment: lent.compartment,
        ..fixture[plain].clone()
    };
    let rule = "the event changed again holds another task and compartment than the fixture's";
    assert_ne!(changed.task, fixture[plain].task, "{rule}");
    assert_ne!(changed.compartment, fixture[plain].compartment, "{rule}");
    let held = get(store, &Key::Event(changed.id)).expect("the event to change");
    let rule = "the live handle puts a pending event back with another task, correlation id and compartment";
    let transaction = put(
        &Record::Event(changed.clone()),
        Expect::Version(held.version()),
    );
    lands(store, transaction, rule);
    let mut rows = expected;
    rows[plain] = PendingEvent::of(&changed);
    let walked = walk_pending(store, PageLimit::MAX, judged, || {});
    assert_eq!(walked, rows, "{PENDING_EQUAL}");
    let mut strays = Vec::new();
    for twin in &twins[..4] {
        let mut stray = mint.event();
        stray.delivery_id = delivery(twin.as_str(), &mint.text());
        put_new(store, &Record::Event(stray.clone()));
        strays.push(PendingEvent::of(&stray));
    }
    let moved = Event {
        delivery_id: delivery(twins[4].as_str(), &mint.text()),
        ..changed
    };
    let rule = "the live handle puts a pending event back under another source";
    let transaction = put(
        &Record::Event(moved.clone()),
        Expect::Version(held.version() + 1),
    );
    lands(store, transaction, rule);
    strays.push(PendingEvent::of(&moved));
    rows.remove(plain);
    let walked = walk_pending(store, PageLimit::MAX, judged, || {});
    assert_eq!(walked, rows, "{PENDING_EQUAL}");
    for (twin, stray) in twins.iter().zip(strays) {
        let page = judged_pending_page(store, twin, None, PageLimit::MAX);
        assert_eq!(page, [stray], "{PENDING_EQUAL}");
    }
}

fn equal_read_holds_its_rules(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    read: EqualRead,
    missing: TaskId,
) {
    let EqualRead {
        name,
        entry,
        candidates,
        misses,
    } = read;
    let mut keys: Vec<Key> = candidates.iter().map(Record::key).collect();
    keys.sort();
    let (first, last) = (&keys[0], &keys[keys.len() - 2]);
    let foreign = misses
        .iter()
        .map(|(record, _)| record.key())
        .find(|key| key.kind() == entry.kind() && first < key && key < last)
        .expect("a miss of the entry's kind between two matches");
    let others: Vec<Record> = misses.iter().map(|(record, _)| record.clone()).collect();
    let paged = land_paged(store, PagedRead::With(entry), candidates, &others, foreign);
    let greatest = paged.rows.last().map(|row| row.record().key());
    let rule = "the last match holds the greatest key that the paged fixture keeps";
    assert_eq!(greatest.as_ref(), Some(last), "{rule}");
    paged_read_equals_its_filter(store, &paged, name);
    let rows = read_in_pages(store, &paged.read, PageLimit::MAX, |_| {});
    for (miss, how) in &misses {
        let rule = format!("{name}: {how} is not returned");
        assert!(
            rows.iter().all(|row| row.record().key() != miss.key()),
            "{rule}"
        );
    }
    let (earlier, later) = cursors_of_other_kinds();
    let rule = format!("{name}: a cursor of an earlier kind starts at the first match");
    let page = paged.read.page(store, Some(earlier), PageLimit::MAX);
    assert_eq!(page.as_slice(), &rows[..PAGE_BOUND], "{rule}");
    let rule = format!("{name}: a cursor of a later kind returns no record");
    assert!(
        paged
            .read
            .page(store, Some(later), PageLimit::MAX)
            .is_empty(),
        "{rule}"
    );
    pages_hold_each_record_once(store, other, &[&paged]);
    refused_commit_changes_no_read(store, other, &paged, name, missing);
    leaves_in_the_commit_that_changes_it(store, other, &paged, name);
}

/// A refusal leaves every entry of the stored body and of the refused body unchanged.
fn refused_commit_changes_no_read(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    paged: &Paged,
    name: &str,
    missing: TaskId,
) {
    let fixture = paged.rows[paged.rows.len() / 2].record();
    let blocker = paged.rows[0].record();
    let key = fixture.key();
    let version = get(store, &key)
        .expect("the fixture's middle row")
        .version();
    let index = match paged.read.entry() {
        IndexEntry::ClaimableFrom(_) => Some(DueIndex::ClaimableFrom),
        IndexEntry::OpenWaitDeadline(_) => Some(DueIndex::OpenWaitDeadline),
        IndexEntry::AtRestartBound(_) => Some(DueIndex::AtRestartBound),
        _ => None,
    };
    let mut changes = vec![paged.read.leave(fixture)];
    if let Some(index) = index {
        let at = index.time_of(fixture).expect("a match holds the index");
        changes.push(moved_to(index, fixture, at));
    }
    let far = Timestamp::from_millis(u64::MAX);
    for changed in changes {
        let mut entries = index_entries(fixture);
        entries.extend(index_entries(&changed));
        let reads = || {
            let with = |entry: &IndexEntry| {
                read_in_pages(
                    store,
                    &PagedRead::With(entry.clone()),
                    PageLimit::MAX,
                    |_| {},
                )
            };
            let with: Vec<Vec<Versioned>> = entries.iter().map(with).collect();
            let due = index.map(|index| walk_due(store, index, far, None, PageLimit::MAX));
            (with, due, get(store, &key))
        };
        let before = reads();
        let leaving = put(&changed, Expect::Version(version));
        let refusals = [
            (
                leaving.clone().put(blocker.clone(), Expect::Absent),
                CommitError::Conflict(blocker.key()),
            ),
            (
                leaving.clone().fence(missing, FencingToken::INITIAL),
                CommitError::Fenced(missing),
            ),
            (
                leaving.put(changed.clone(), Expect::Version(version)),
                CommitError::Invalid,
            ),
        ];
        for (transaction, failure) in refusals {
            for handle in [store, other] {
                let rule = format!("{name}: a commit that fails as {failure:?} is refused");
                refused(handle, transaction.clone(), failure.clone(), &rule);
                let rule = format!("{name}: a refused commit changes no indexed read");
                assert_eq!(reads(), before, "{rule}");
            }
        }
    }
}

/// The rule moves the fixture's middle record out of the read through `other`, reads a moved operation or wait
/// under its new entry, and moves the record back. The record's key and body come from `paged.rows` and its
/// version from a read by that key, so the suite writes only the fixture's own record. The rule compares every
/// record of its first walk with `paged.rows` before the first write.
fn leaves_in_the_commit_that_changes_it(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    paged: &Paged,
    name: &str,
) {
    let read = &paged.read;
    let rows = read_in_pages(store, read, PageLimit::MAX, |_| {});
    let rule = "a paged read returns only the fixture's records";
    for held in &rows {
        let key = held.record().key();
        let fixture = paged.rows.iter().find(|row| row.record().key() == key);
        assert_eq!(
            fixture.map(Versioned::record),
            Some(held.record()),
            "{rule}"
        );
    }
    let bodies = |rows: &[Versioned]| -> Vec<Record> {
        rows.iter().map(|row| row.record().clone()).collect()
    };
    let rule = format!("{name}: the read holds every fixture record before one leaves");
    assert_eq!(bodies(&rows), bodies(&paged.rows), "{rule}");
    let fixture = paged.rows[paged.rows.len() / 2].record();
    let key = fixture.key();
    let row = get(store, &key).expect("the fixture's middle row");
    let rule = format!("{name}: the read by key returns the fixture's middle record");
    assert_eq!(row.record(), fixture, "{rule}");
    let rule = format!("{name}: the read holds the fixture's middle record at its stored version");
    assert!(rows.contains(&row), "{rule}");
    let gone = read.leave(row.record());
    let version = row.version();
    lands(
        other,
        put(&gone, Expect::Version(version)),
        "a record leaves its entry",
    );
    let after = read_in_pages(store, read, PageLimit::MAX, |_| {});
    let rule = format!("{name}: a record leaves the read in the commit that changes its entry");
    assert!(
        after.iter().all(|held| held.record().key() != key),
        "{rule}"
    );
    let survivors: Vec<Versioned> = rows
        .iter()
        .filter(|held| held.record().key() != key)
        .cloned()
        .collect();
    let rule = format!("{name}: the other records stay in the read when one leaves");
    assert_eq!(after, survivors, "{rule}");
    let entry = read.entry();
    let variant = std::mem::discriminant(&entry);
    let moved = index_entries(&gone);
    let moved = moved
        .into_iter()
        .filter(|held| std::mem::discriminant(held) == variant);
    for held in moved {
        let found = read_in_pages(store, &PagedRead::With(held), PageLimit::MAX, |_| {});
        let rule =
            format!("{name}: a record that moves is read under its new entry after that commit");
        assert!(
            found.contains(&Versioned::new(gone.clone(), version + 1)),
            "{rule}"
        );
    }
    lands(
        other,
        put(row.record(), Expect::Version(version + 1)),
        "the record comes back",
    );
    let back = Versioned::new(row.record().clone(), version + 2);
    let expected: Vec<Versioned> = rows
        .into_iter()
        .map(|held| {
            if held.record().key() == key {
                back.clone()
            } else {
                held
            }
        })
        .collect();
    let rule = format!("{name}: a record that comes back is read again at its new version");
    assert_eq!(
        read_in_pages(store, read, PageLimit::MAX, |_| {}),
        expected,
        "{rule}"
    );
}

/// The time of the due fixtures' middle records, far from every time the suite mints.
const DUE_AT: u64 = 1 << 40;

/// One time-ordered index's fixture: matches at `DUE_AT` minus one, three at `DUE_AT`, two at one past it, and
/// one each at 0 and at the largest time, minted so that key order differs from time order, beside records of
/// the kind that hold no time of the index, each with the way it misses.
struct Due {
    name: &'static str,
    index: DueIndex,
    matches: Vec<Record>,
    misses: Vec<(Record, &'static str)>,
}

fn due_task(mint: &mut Mint, state: TaskState, created: u64, expiry: Option<u64>) -> Record {
    counted_task(mint, state, created, expiry, 0)
}

fn counted_task(
    mint: &mut Mint,
    state: TaskState,
    created: u64,
    expiry: Option<u64>,
    count: u32,
) -> Record {
    let mut task = mint.task();
    task.state = state;
    task.grants_since_step = count;
    task.created_at = Timestamp::from_millis(created);
    if let Some(expiry) = expiry {
        task.lease_holder =
            Some(WorkerId::mint(mint.ids, mint.draw()).expect("an id time inside the id range"));
        task.lease_expires_at = Some(Timestamp::from_millis(expiry));
    }
    Record::Task(task)
}

fn due_wait(mint: &mut Mint, state: WaitState, deadline: u64) -> Record {
    let task = mint.task().id;
    let mut wait = wait_of(mint, task, state);
    wait.deadline = Timestamp::from_millis(deadline);
    Record::Wait(wait)
}

fn due_fixture(mint: &mut Mint, index: DueIndex) -> Due {
    let t = DUE_AT;
    match index {
        DueIndex::ClaimableFrom => {
            let (pending, running) = (TaskState::Pending, TaskState::Running);
            let matches = vec![
                due_task(mint, pending, t + 1, None),
                due_task(mint, running, 0, Some(t - 1)),
                due_task(mint, pending, t, None),
                due_task(mint, running, t + 5, Some(t)),
                due_task(mint, pending, 0, Some(t - 1)),
                due_task(mint, pending, t - 1, None),
                due_task(mint, pending, 0, None),
                due_task(mint, running, 0, Some(u64::MAX - 1)),
            ];
            let misses = vec![
                (
                    due_task(mint, TaskState::Waiting, t, None),
                    "a waiting task",
                ),
                (due_task(mint, TaskState::Done, t, None), "a finished task"),
                (
                    due_task(mint, TaskState::Cancelled, t, None),
                    "a cancelled task",
                ),
                (
                    due_task(mint, running, 0, Some(u64::MAX)),
                    "a task whose expiry is the largest time",
                ),
            ];
            Due {
                name: "claimable tasks",
                index,
                matches,
                misses,
            }
        }
        DueIndex::OpenWaitDeadline => {
            let open = WaitState::Open;
            let matches = vec![
                due_wait(mint, open, t + 1),
                due_wait(mint, open, t),
                due_wait(mint, open, t),
                due_wait(mint, open, t + 1),
                due_wait(mint, open, t),
                due_wait(mint, open, t - 1),
                due_wait(mint, open, 0),
                due_wait(mint, open, u64::MAX),
            ];
            let misses = vec![
                (due_wait(mint, WaitState::Completed, t), "a completed wait"),
                (due_wait(mint, WaitState::TimedOut, t), "a timed-out wait"),
                (due_wait(mint, WaitState::Cancelled, t), "a cancelled wait"),
            ];
            Due {
                name: "open waits by deadline",
                index,
                matches,
                misses,
            }
        }
        DueIndex::AtRestartBound => {
            let (pending, running) = (TaskState::Pending, TaskState::Running);
            let bound = crate::verbs::RESTART_BOUND;
            let matches = vec![
                counted_task(mint, pending, t + 1, None, bound),
                counted_task(mint, running, 0, Some(t - 1), bound + 1),
                counted_task(mint, pending, t, None, u32::MAX),
                counted_task(mint, running, t + 5, Some(t), bound),
                counted_task(mint, pending, 0, Some(t - 1), bound + 1),
                counted_task(mint, pending, t - 1, None, u32::MAX),
                counted_task(mint, pending, 0, None, bound),
                counted_task(mint, running, 0, Some(u64::MAX - 1), bound + 1),
            ];
            let misses = vec![
                (
                    counted_task(mint, TaskState::Waiting, t, None, bound),
                    "a waiting task at the bound",
                ),
                (
                    counted_task(mint, TaskState::Done, t, None, bound),
                    "a finished task at the bound",
                ),
                (
                    counted_task(mint, TaskState::Cancelled, t, None, bound),
                    "a cancelled task at the bound",
                ),
                (
                    counted_task(mint, running, 0, Some(u64::MAX), bound),
                    "a task at the bound whose expiry is the largest time",
                ),
                (
                    counted_task(mint, pending, t, None, bound - 1),
                    "a claimable task one grant below the bound",
                ),
                (
                    counted_task(mint, pending, t, None, 0),
                    "a claimable task with no grant",
                ),
                (
                    counted_task(mint, running, 0, Some(t - 1), bound - 1),
                    "a leased claimable task one grant below the bound",
                ),
                (
                    counted_task(mint, running, 0, Some(t - 1), 0),
                    "a leased claimable task with no grant",
                ),
            ];
            Due {
                name: "tasks at the restart bound",
                index,
                matches,
                misses,
            }
        }
    }
}

/// The pair a due read orders by, of a record the index holds.
fn due_pair(index: DueIndex, row: &Versioned) -> (Timestamp, Key) {
    let at = index
        .time_of(row.record())
        .expect("a record the index holds");
    (at, row.record().key())
}

/// A filter of scan through [`DueIndex::time_of`]: the records at or before `through` whose pair is past
/// `after`, in time order and then key order.
#[track_caller]
fn filtered_due(
    store: &dyn RecordStore,
    index: DueIndex,
    through: Timestamp,
    after: Option<&(Timestamp, Key)>,
) -> Vec<Versioned> {
    let mut rows: Vec<((Timestamp, Key), Versioned)> = scan(store, index.kind())
        .into_iter()
        .filter(|row| index.time_of(row.record()).is_some_and(|at| at <= through))
        .map(|row| (due_pair(index, &row), row))
        .filter(|(pair, _)| after.is_none_or(|after| pair > after))
        .collect();
    rows.sort_by(|(one, _), (two, _)| one.cmp(two));
    rows.into_iter().map(|(_, row)| row).collect()
}

/// Reads every page of a due read at `limit` from `after`, passing the last pair of each full page as the next
/// cursor.
#[track_caller]
fn walk_due(
    store: &dyn RecordStore,
    index: DueIndex,
    through: Timestamp,
    after: Option<(Timestamp, Key)>,
    limit: PageLimit,
) -> Vec<Versioned> {
    let (mut rows, mut last) = (Vec::new(), after);
    let mut budget = PageBudget::new();
    let rule = "a due read ends with a page shorter than its limit";
    for pages in 0.. {
        budget.admit(pages, store, index.kind(), limit, rule);
        let page = store
            .records_due(index, through, last.as_ref(), limit)
            .expect("a due read answers");
        due_tasks_pairs(store, (index, through, limit), last.as_ref(), &page);
        assert!(
            page.len() <= limit.get(),
            "a page of a due read holds at most its limit"
        );
        let rule = "a due read's cursor is exclusive: the cursor's pair is not returned again";
        let first = page.first().map(|row| due_pair(index, row));
        assert!(last.is_none() || first != last, "{rule}");
        let rule = "a due read returns no record past `through`";
        assert!(
            page.iter().all(|row| due_pair(index, row).0 <= through),
            "{rule}"
        );
        let pairs: Vec<(Timestamp, Key)> = last
            .iter()
            .cloned()
            .chain(page.iter().map(|row| due_pair(index, row)))
            .collect();
        let rule =
            "a page of a due read holds pairs past `after`, in time order and then key order";
        assert!(pairs.windows(2).all(|pair| pair[0] < pair[1]), "{rule}");
        rows.extend(page.iter().cloned());
        let Some(tail) = page.last().filter(|_| page.len() == limit.get()) else {
            return rows;
        };
        last = Some(due_pair(index, tail));
    }
    unreachable!("the page budget ends the walk")
}

fn due_read_holds_its_rules(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    mint: &mut Mint,
    index: DueIndex,
) {
    let Due {
        name,
        index,
        matches,
        misses,
    } = due_fixture(mint, index);
    let all = matches
        .iter()
        .chain(misses.iter().map(|(record, _)| record));
    lands(store, put_all(all), "a due read's fixture lands");
    let time = |record: &Record| index.time_of(record).expect("a match holds the index");
    let t = Timestamp::from_millis(DUE_AT);
    let throughs = [0, DUE_AT - 1, DUE_AT, DUE_AT + 1, u64::MAX].map(Timestamp::from_millis);
    let rule = format!(
        "{name}: the fixture's matches at or before the five cutoffs number 1, 2, 5, 7 and 8"
    );
    assert_eq!(
        throughs.map(|through| matches
            .iter()
            .filter(|record| time(record) <= through)
            .count()),
        [1, 2, 5, 7, 8],
        "{rule}"
    );
    for through in throughs {
        let expected = filtered_due(store, index, through, None);
        for size in [PAGE_BOUND, 2, 1] {
            let limit = PageLimit::new(size).expect("a limit from 1 to the page bound");
            let rule = format!(
                "{name}: a walk through {} in pages of {size} equals a filter of scan in time order",
                through.as_millis()
            );
            assert_eq!(
                walk_due(store, index, through, None, limit),
                expected,
                "{rule}"
            );
        }
        for record in &matches {
            let held = expected.iter().any(|row| row.record() == record);
            let rule = if time(record) <= through {
                format!("{name}: a record at or before `through` is returned")
            } else {
                format!("{name}: a record past `through` is left out")
            };
            assert_eq!(held, time(record) <= through, "{rule}");
        }
    }
    let largest = matches
        .iter()
        .find(|record| time(record) == Timestamp::from_millis(u64::MAX));
    let largest = Versioned::new(largest.expect("a match at the largest time").clone(), 1);
    let rule = "the selected match is due at the largest time";
    assert_eq!(due_pair(index, &largest).0.as_millis(), u64::MAX, "{rule}");
    let rule = "a due read returns a record past the store's clock that `through` reaches";
    let every = walk_due(
        store,
        index,
        Timestamp::from_millis(u64::MAX),
        None,
        PageLimit::MAX,
    );
    assert!(every.contains(&largest), "{rule}");
    for (miss, how) in &misses {
        let rule = format!("{name}: {how} is left out");
        assert!(
            every.iter().all(|row| row.record().key() != miss.key()),
            "{rule}"
        );
    }
    due_cursors_are_exclusive(store, mint, index, name, &matches);
    due_walk_crosses_a_commit(store, other, index, name, &matches);
    time_entry_reads_exactly_its_time(store, index, name, &matches, t);
    due_record_leaves_and_moves(store, other, index, name, &matches, t);
}

fn due_entry(index: DueIndex, at: Timestamp) -> IndexEntry {
    match index {
        DueIndex::ClaimableFrom => IndexEntry::ClaimableFrom(at),
        DueIndex::OpenWaitDeadline => IndexEntry::OpenWaitDeadline(at),
        DueIndex::AtRestartBound => IndexEntry::AtRestartBound(at),
    }
}

/// A key of the index's kind that the suite mints and never stores.
fn unstored_key(mint: &mut Mint, index: DueIndex) -> Key {
    match index {
        DueIndex::ClaimableFrom | DueIndex::AtRestartBound => Key::Task(mint.task().id),
        DueIndex::OpenWaitDeadline => Key::Wait(correlation_id(mint)),
    }
}

/// `page` is the answer of `records_due` to the same read.
#[track_caller]
fn due_tasks_pairs(
    store: &dyn RecordStore,
    (index, through, limit): (DueIndex, Timestamp, PageLimit),
    after: Option<&(Timestamp, Key)>,
    page: &[Versioned],
) {
    let pairs = store.due_tasks(index, through, after, limit);
    let timed = |row: &Versioned| (due_pair(index, row).0, TaskRow::Sound(row.clone()));
    let expected = match index.kind() {
        RecordKind::Task => Ok(page.iter().map(timed).collect()),
        _ => Err(PortErrorKind::Refused),
    };
    let rule = "due_tasks pairs the page of records_due, and refuses an index of waits";
    assert_eq!(pairs.map_err(|error| error.kind()), expected, "{rule}");
}

fn due_cursors_are_exclusive(
    store: &dyn RecordStore,
    mint: &mut Mint,
    index: DueIndex,
    name: &str,
    matches: &[Record],
) {
    let through = Timestamp::from_millis(u64::MAX);
    let page_after = |after: &(Timestamp, Key)| {
        let page = store
            .records_due(index, through, Some(after), PageLimit::MAX)
            .expect("a due read answers");
        due_tasks_pairs(store, (index, through, PageLimit::MAX), Some(after), &page);
        page
    };
    let first_page = |after: &(Timestamp, Key)| {
        let rows = filtered_due(store, index, through, Some(after));
        rows.into_iter().take(PAGE_BOUND).collect::<Vec<_>>()
    };
    for record in matches {
        let pair = (
            index.time_of(record).expect("a match holds the index"),
            record.key(),
        );
        let page = page_after(&pair);
        let rule = format!("{name}: a page after a stored pair starts at the next pair");
        assert_eq!(page, first_page(&pair), "{rule}");
        let rule = format!("{name}: the cursor's record is not returned again");
        assert!(
            page.iter().all(|row| row.record().key() != pair.1),
            "{rule}"
        );
    }
    let gap = (Timestamp::from_millis(DUE_AT), unstored_key(mint, index));
    let rule = format!("{name}: the cursor pair was never stored");
    assert_eq!(get(store, &gap.1), None, "{rule}");
    for key in matches.iter().map(Record::key).chain([gap.1.clone()]) {
        if let Key::Task(task) = key {
            let row = store.task_row(task).expect("a task's row answers");
            let rule = format!("{name}: task_row answers the row of get");
            assert_eq!(row, get(store, &key).map(TaskRow::Sound), "{rule}");
        }
    }
    let rule = format!("{name}: a page after a pair that was never stored starts at the next pair");
    assert_eq!(page_after(&gap), first_page(&gap), "{rule}");
    let (earlier, later) = cursors_of_other_kinds();
    for at in [DUE_AT, u64::MAX].map(Timestamp::from_millis) {
        for key in [&earlier, &later] {
            let pair = (at, key.clone());
            let rule =
                format!("{name}: a due cursor of another kind follows Key's order within its time");
            assert_eq!(page_after(&pair), first_page(&pair), "{rule}");
        }
    }
}

/// A walk in pages of 2 through the largest time, during which `other` moves a match past the cursor one
/// millisecond later after the first page. The first call on `store` after that commit is the next page. The
/// pages after the commit hold each record as `other` reads it by key, and they equal a filter of `other`'s scan
/// past the cursor, so the moved record returns once at its new time. Every record whose time stays returns
/// once in the whole walk.
fn due_walk_crosses_a_commit(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    index: DueIndex,
    name: &str,
    matches: &[Record],
) {
    let through = Timestamp::from_millis(u64::MAX);
    let record = matches
        .iter()
        .find(|record| index.time_of(record) == Some(Timestamp::from_millis(DUE_AT)))
        .expect("a match at the fixture's time");
    let key = record.key();
    let version = get(store, &key).expect("the match is stored").version();
    let before = filtered_due(store, index, through, None);
    let two = PageLimit::new(2).expect("a limit of two");
    let first = store
        .records_due(index, through, None, two)
        .expect("a due read answers");
    let cursor = first.last().map(|row| due_pair(index, row));
    let rule = format!("{name}: the moved match lies past the first page's cursor");
    let pair = (Timestamp::from_millis(DUE_AT), key.clone());
    assert!(
        cursor.as_ref().is_some_and(|cursor| *cursor < pair),
        "{rule}"
    );
    let moved = moved_to(index, record, Timestamp::from_millis(DUE_AT));
    lands(
        other,
        put(&moved, Expect::Version(version)),
        "a match's time moves between two pages",
    );
    let rest = walk_due(store, index, through, cursor.clone(), two);
    let rule = format!(
        "{name}: a continuation after another handle's commit returns each record as that commit left it"
    );
    for row in &rest {
        assert_eq!(
            get(other, &row.record().key()).as_ref(),
            Some(row),
            "{rule}"
        );
    }
    let rule = format!(
        "{name}: a continuation after another handle's commit equals a filter of scan past its cursor"
    );
    let expected = filtered_due(other, index, through, cursor.as_ref());
    assert!(
        expected.contains(&Versioned::new(moved, version + 1)),
        "{rule}"
    );
    assert_eq!(rest, expected, "{rule}");
    let mut walked = first;
    walked.extend(rest);
    for row in &before {
        let held = row.record().key();
        let count = walked
            .iter()
            .filter(|seen| seen.record().key() == held)
            .count();
        let rule = if held == key {
            format!("{name}: a record whose time moves during a walk returns at most twice")
        } else {
            format!(
                "{name}: a record whose time stays returns once in a walk across another commit"
            )
        };
        assert!(if held == key { count <= 2 } else { count == 1 }, "{rule}");
    }
    let back = put(record, Expect::Version(version + 1));
    lands(other, back, "the match's time moves back after the walk");
}

fn time_entry_reads_exactly_its_time(
    store: &dyn RecordStore,
    index: DueIndex,
    name: &str,
    matches: &[Record],
    at: Timestamp,
) {
    let read = PagedRead::With(due_entry(index, at));
    let rows = read_in_pages(store, &read, PageLimit::MAX, |_| {});
    let rule = format!(
        "{name}: records_with over a time entry returns the records at exactly that time, in key order"
    );
    assert_eq!(rows, filtered_scan(store, &read), "{rule}");
    let one = PageLimit::new(1).expect("a limit of one");
    let rule =
        format!("{name}: records_with over a time entry in pages of 1 returns the same records");
    assert_eq!(read_in_pages(store, &read, one, |_| {}), rows, "{rule}");
    for record in matches {
        let held = rows.iter().any(|row| row.record() == record);
        assert_eq!(held, index.time_of(record) == Some(at), "{rule}");
    }
}

/// `record` with its time under `index` moved to one past `at`.
fn moved_to(index: DueIndex, record: &Record, at: Timestamp) -> Record {
    match record.clone() {
        Record::Task(task)
            if matches!(index, DueIndex::ClaimableFrom | DueIndex::AtRestartBound) =>
        {
            Record::Task(Task {
                lease_holder: task.lease_holder.or(Some(
                    WorkerId::mint(Timestamp::from_millis(0), 1).expect("the least id time"),
                )),
                lease_expires_at: Some(at),
                ..task
            })
        }
        Record::Wait(wait) if index == DueIndex::OpenWaitDeadline => Record::Wait(Wait {
            deadline: Timestamp::from_millis(at.as_millis() + 1),
            ..wait
        }),
        other => unreachable!("{index:?} holds no {:?}", other.kind()),
    }
}

/// Through `other`, a match at `at` leaves the index and comes back, then its time moves one millisecond later
/// and back. Each due read on `store` reflects each commit.
fn due_record_leaves_and_moves(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    index: DueIndex,
    name: &str,
    matches: &[Record],
    at: Timestamp,
) {
    let record = matches
        .iter()
        .find(|record| index.time_of(record) == Some(at));
    let record = record.expect("a match at the fixture's time");
    let key = record.key();
    let version = get(store, &key).expect("the match is stored").version();
    let later = Timestamp::from_millis(at.as_millis() + 1);
    let read = |through| walk_due(store, index, through, None, PageLimit::MAX);
    let holds_key = |rows: &[Versioned]| rows.iter().any(|row| row.record().key() == key);
    let gone = left(&due_entry(index, at), record);
    lands(
        other,
        put(&gone, Expect::Version(version)),
        "a match leaves the index",
    );
    let rule = format!("{name}: a record that leaves the index in a commit is left out after it");
    assert!(
        !holds_key(&read(Timestamp::from_millis(u64::MAX))),
        "{rule}"
    );
    lands(
        other,
        put(record, Expect::Version(version + 1)),
        "the match comes back",
    );
    let rule = format!("{name}: a record back in the index is read again at its new version");
    let back = Versioned::new(record.clone(), version + 2);
    assert!(read(at).contains(&back), "{rule}");
    let moved = moved_to(index, record, at);
    lands(
        other,
        put(&moved, Expect::Version(version + 2)),
        "a match's time moves",
    );
    let rule =
        format!("{name}: a record whose time moves is read at its new time after the commit");
    assert!(!holds_key(&read(at)), "{rule}");
    assert!(
        read(later).contains(&Versioned::new(moved, version + 3)),
        "{rule}"
    );
    lands(
        other,
        put(record, Expect::Version(version + 3)),
        "the match's time moves back",
    );
}

pub fn conformance_max_version(store: &dyn RecordStore, plant: &dyn Fn(&Key, u64), run: u64) {
    let bound = store.max_version();
    let mut mint = Mint::new(store.now().expect("now answers"), run);
    let first = Record::Subject(mint.subject());
    let beside = Record::Subject(mint.subject());
    let key = first.key();
    let mut top = None;
    if bound >= 1 {
        put_new(store, &first);
        top = Some(first.clone());
    }
    if bound >= 2 {
        plant(&key, bound - 1);
        let rule = "the fixture route plants the row one under the bound the store states";
        holds(store, &first, bound - 1, rule);
        let last = touched(&first);
        let rule = "the put one under the bound the store states lands";
        lands(store, put(&last, Expect::Version(bound - 1)), rule);
        top = Some(last);
    }
    let past = match &top {
        Some(top) => put(&beside, Expect::Absent).put(touched(top), Expect::Version(bound)),
        None => put_all([&first, &beside]),
    };
    let top = top.map(|top| Versioned::new(top, bound));
    let rule = "the store holds a record at the bound it states";
    assert_eq!(get(store, &key), top, "{rule}");
    let rule = "a put that carries a version past the bound the store states conflicts";
    refused(store, past, CommitError::Conflict(key.clone()), rule);
    let rule = "a put refused past the bound stores nothing beside it";
    absent(store, &beside, rule);
    let rule = "a put refused past the bound leaves the row as it stood";
    assert_eq!(get(store, &key), top, "{rule}");
}

#[cfg(test)]
mod tests {
    use std::any::Any;
    use std::collections::{BTreeMap, BTreeSet};
    use std::panic::AssertUnwindSafe;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::{
        CommitError, DueIndex, EqualRead, Expect, Guard, InMemoryRecordStore, IndexEntry, Key,
        Mint, PAGE_BOUND, PENDING_COMPARTMENT, PENDING_CORRELATION, PENDING_CURSOR, PENDING_EQUAL,
        PENDING_HANDLES, PENDING_LEFT, PENDING_LIMIT, PENDING_ORDER, PENDING_TASK, PageLimit,
        PagedRead, PendingEvent, PendingSummary, Put, Record, RecordKind, RecordStore,
        TRANSACTION_BOUND, TaskRow, Transaction, Versioned, conformance, conformance_indexed,
        conformance_max_version, correlation_id, counted_task, delivery,
        equal_read_holds_its_rules, equal_reads, exact_time_reads, filtered_scan, holds,
        index_entries, judge, land_paged, leaves_in_the_commit_that_changes_it, moved_to, put_new,
        read_in_pages, scan, source_holds_its_rules, source_pages_are_slices, touched, wait_of,
        waits_of_a_task, with_schema,
    };
    use crate::port_error::{PortError, PortErrorKind};
    use crate::records::{
        Cause, ClaimState, CompartmentId, Connection, ConnectionState, ConnectorName,
        ConnectorVersion, CorrelationId, CredentialRef, DeliveredBy, DeliveryId, EventId,
        EventStatus, FormError, IntakeFailure, MAX_BODY_LEN, OperationState, Origin, Outcome,
        SourceId, TaskId, TaskState, Timestamp, WaitState,
    };

    /// Across both handles, `now` returns 1,001 ms for the first `drop_at` calls and 1,000 ms after them.
    struct Scripted<'a> {
        inner: &'a InMemoryRecordStore,
        calls: &'a AtomicUsize,
        drop_at: usize,
    }

    impl RecordStore for Scripted<'_> {
        fn max_version(&self) -> u64 {
            self.inner.max_version()
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            let call = self.calls.fetch_add(1, Ordering::Relaxed);
            let millis = if call < self.drop_at { 1_001 } else { 1_000 };
            Ok(Timestamp::from_millis(millis))
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            self.inner.get(key)
        }

        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            self.inner.scan(kind)
        }

        fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            self.inner.event_by_delivery(delivery)
        }

        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            self.inner.pending_event_summary(source)
        }

        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner
                .pending_events_by_correlation(correlation, after, limit)
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.open_waits_of_task(task, after, limit)
        }

        fn records_with(
            &self,
            entry: &IndexEntry,
            after: Option<&Key>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.records_with(entry, after, limit)
        }

        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.records_due(index, through, after, limit)
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            self.inner.commit(transaction)
        }
    }

    fn run_scripted(drop_at: usize) {
        let (inner, calls) = (InMemoryRecordStore::new(), AtomicUsize::new(0));
        let worker = inner.worker();
        let store = Scripted {
            inner: &inner,
            calls: &calls,
            drop_at,
        };
        let other = Scripted {
            inner: &worker,
            calls: &calls,
            drop_at,
        };
        conformance(&store, &other, 1);
    }

    #[test]
    fn the_suite_passes_a_clock_that_holds_still() {
        run_scripted(usize::MAX);
    }

    #[test]
    #[should_panic(expected = "now never goes back")]
    fn the_suite_compares_the_mint_reading() {
        run_scripted(1);
    }

    #[test]
    #[should_panic(expected = "now never goes back")]
    fn the_suite_compares_readings_across_its_passes() {
        run_scripted(7);
    }

    #[test]
    fn a_walk_crosses_more_pages_than_four_times_the_bound() {
        let store = InMemoryRecordStore::new();
        let mut mint = Mint::new(Timestamp::from_millis(1_000), 1);
        let correlation = correlation_id(&mut mint);
        let count = 5 * PAGE_BOUND;
        for _ in 0..count / TRANSACTION_BOUND {
            let batch = (0..TRANSACTION_BOUND).fold(Transaction::new(), |batch, _| {
                let mut event = mint.event();
                event.correlation_id = Some(correlation);
                batch.put(Record::Event(event), Expect::Absent)
            });
            assert_eq!(store.commit(batch), Ok(()), "the batch lands");
        }
        let one = PageLimit::new(1).expect("a limit of one");
        let rows = read_in_pages(&store, &PagedRead::Correlation(correlation), one, |_| {});
        assert_eq!(rows.len(), count, "a walk in pages of 1 reads every match");
    }

    #[test]
    fn same_state_puts_store_two_cancelled_tasks_at_version_3() {
        let store = InMemoryRecordStore::new();
        let mut mint = Mint::new(Timestamp::from_millis(1_000), 1);
        super::same_state_puts_keep_task_facts(&store, &mut mint);
        let held: Vec<_> = scan(&store, RecordKind::Task)
            .iter()
            .map(|row| match row.record() {
                Record::Task(task) => (task.state, row.version()),
                other => panic!("a scan of tasks returns a {:?}", other.kind()),
            })
            .collect();
        assert_eq!(
            held,
            [(TaskState::Cancelled, 3), (TaskState::Cancelled, 3)],
            "the helper leaves two Cancelled tasks at version 3"
        );
    }

    #[test]
    #[should_panic(expected = "the page past the sized budget is refused")]
    fn a_page_budget_admits_the_page_that_sizes_it_and_refuses_the_next() {
        let store = InMemoryRecordStore::new();
        let mut mint = Mint::new(Timestamp::from_millis(1_000), 1);
        for _ in 0..8 {
            let batch = (0..PAGE_BOUND).fold(Transaction::new(), |batch, _| {
                batch.put(mint.record(RecordKind::Note, false), Expect::Absent)
            });
            assert_eq!(store.commit(batch), Ok(()), "the batch lands");
        }
        let two = PageLimit::new(2).expect("a limit of two");
        let free = 4 * PAGE_BOUND + 1;
        let mut budget = super::PageBudget::new();
        let sizing = "the page that sizes the budget is admitted";
        budget.admit(free, &store, RecordKind::Note, two, sizing);
        let past = "the page past the sized budget is refused";
        budget.admit(free + 1, &store, RecordKind::Note, two, past);
    }

    #[test]
    fn interleaved_runs_distinct_builders_that_share_a_label() {
        let mut mint = Mint::new(Timestamp::from_millis(1_000), 1);
        let note = |mint: &mut Mint| mint.record(RecordKind::Note, false);
        let subject = |mint: &mut Mint| mint.record(RecordKind::Subject, false);
        let cycle: [super::Miss<'_>; 2] = [("a miss", &note), ("a miss", &subject)];
        let (_, misses) = super::interleaved(&mut mint, |mint, _| note(mint), &cycle);
        let kinds: Vec<_> = misses.iter().map(|(record, _)| record.kind()).collect();
        assert_eq!(kinds, [RecordKind::Note, RecordKind::Subject].repeat(6));
    }

    #[test]
    #[should_panic(expected = "each way to miss is built")]
    fn interleaved_builds_each_entry_of_a_cycle_whose_labels_repeat() {
        let mut mint = Mint::new(Timestamp::from_millis(1_000), 1);
        let note: &dyn Fn(&mut Mint) -> Record = &|mint| mint.record(RecordKind::Note, false);
        let cycle: [super::Miss<'_>; 13] = [("a note", note); 13];
        super::interleaved(&mut mint, |mint, _| note(mint), &cycle);
    }

    #[test]
    fn a_stopped_read_of_the_exact_time_returns_no_row_past_a_later_cursor() {
        let store = InMemoryRecordStore::new();
        let mut mint = Mint::new(Timestamp::from_millis(1_000), 1);
        let t = 5_000;
        let task = super::due_task(&mut mint, TaskState::Pending, t, None);
        let wait = super::due_wait(&mut mint, WaitState::Open, t);
        let landed = store.commit(super::put_all([&task, &wait]));
        assert_eq!(landed, Ok(()), "the records land");
        let (through, later) = (Timestamp::from_millis(t), Timestamp::from_millis(t + 1));
        for index in [DueIndex::ClaimableFrom, DueIndex::OpenWaitDeadline] {
            let faulty = Faulty::new(&store, Fault::StoppedReadsOnlyThrough(index));
            let read = |after| faulty.records_due(index, through, after, PageLimit::MAX);
            let rows = read(None).map(|rows| rows.len());
            assert_eq!(rows, Ok(1), "the read holds the record due at through");
            let past = read(Some(&(later, task.key())));
            assert_eq!(past, Ok(Vec::new()), "a cursor past through ends the read");
        }
    }

    #[test]
    fn the_second_suite_walks_each_time_entry_past_four_times_the_bound() {
        let store = InMemoryRecordStore::new();
        store.set(Timestamp::from_millis(1_000));
        let observer = store.worker();
        let mut mint = Mint::new(Timestamp::from_millis(1_000), 99);
        let mut held = Vec::new();
        for _ in 0..=4 * PAGE_BOUND {
            let task = super::due_task(&mut mint, TaskState::Pending, super::DUE_AT, None);
            held.extend([
                task,
                super::due_wait(&mut mint, WaitState::Open, super::DUE_AT),
            ]);
        }
        for batch in held.chunks(TRANSACTION_BOUND) {
            let rule = "the records at the fixtures' time land";
            assert_eq!(store.commit(super::put_all(batch)), Ok(()), "{rule}");
        }
        run_indexed(&store, 1);
        let rule = "the suite leaves each record it did not write at its body and version";
        for record in held {
            let row = observer.get(&record.key());
            assert_eq!(row, Ok(Some(Versioned::new(record, 1))), "{rule}");
        }
    }

    #[test]
    fn the_suite_runs_past_the_id_time_range() {
        for millis in [(1 << 48) - 1, 1 << 48, u64::MAX] {
            let store = InMemoryRecordStore::new();
            store.set(Timestamp::from_millis(millis));
            conformance(&store, &store.worker(), 1);
            conformance(&store, &store.worker(), 2);
        }
    }

    #[test]
    fn a_put_at_the_largest_version_conflicts() {
        let mut mint = Mint::new(Timestamp::from_millis(1), 1);
        let held = Record::Task(mint.task());
        let fresh = Record::Subject(mint.subject());
        let rows = BTreeMap::from([(held.key(), Versioned::new(held.clone(), u64::MAX))]);
        let transaction = Transaction::new()
            .put(fresh.clone(), Expect::Absent)
            .put(held.clone(), Expect::Version(u64::MAX));
        assert_eq!(
            judge(&rows, transaction),
            Err(CommitError::Conflict(held.key())),
            "a put has no version past u64::MAX"
        );
        let transaction = Transaction::new()
            .check(held.key(), Expect::Version(u64::MAX))
            .put(fresh.clone(), Expect::Absent);
        let stored = vec![(fresh.key(), Versioned::new(fresh, 1))];
        assert_eq!(
            judge(&rows, transaction),
            Ok(stored),
            "a check needs no later version"
        );
        let below = BTreeMap::from([(held.key(), Versioned::new(held.clone(), u64::MAX - 1))]);
        let transaction = Transaction::new().check(held.key(), Expect::Version(u64::MAX));
        assert_eq!(
            judge(&below, transaction),
            Err(CommitError::Conflict(held.key())),
            "the two largest versions stay apart"
        );
        let transaction = Transaction::new().put(held.clone(), Expect::Version(u64::MAX - 1));
        let reached = vec![(held.key(), Versioned::new(held, u64::MAX))];
        assert_eq!(
            judge(&below, transaction),
            Ok(reached),
            "a put below u64::MAX reaches it"
        );
    }

    #[test]
    fn a_page_limit_holds_1_to_the_page_bound() {
        assert_eq!(PAGE_BOUND, 64, "the page bound is the transaction bound");
        for refused in [0, 65, 257, usize::MAX] {
            assert_eq!(
                PageLimit::new(refused),
                None,
                "a limit of {refused} is refused"
            );
        }
        if let Ok(wide) = usize::try_from((1_u64 << 32) + 1) {
            let rule = "a limit whose low 32 bits are 1 is refused";
            assert_eq!(PageLimit::new(wide), None, "{rule}");
        }
        for accepted in [1, 64] {
            let limit = PageLimit::new(accepted).map(PageLimit::get);
            assert_eq!(limit, Some(accepted), "a limit of {accepted} is kept");
        }
        assert_eq!(
            PageLimit::MAX.get(),
            PAGE_BOUND,
            "the largest limit is the page bound"
        );
    }

    #[test]
    fn a_pending_summary_pairs_a_count_with_a_time() {
        let at = Timestamp::from_millis(7);
        let rule = "a positive count with no time is refused";
        assert_eq!(PendingSummary::new(3, None), None, "{rule}");
        for count in [256, 65_536, usize::MAX] {
            assert_eq!(PendingSummary::new(count, None), None, "{rule}");
        }
        if let Ok(wide) = usize::try_from(1_u64 << 32) {
            assert_eq!(PendingSummary::new(wide, None), None, "{rule}");
            let kept = PendingSummary::new(wide, Some(at)).map(PendingSummary::count);
            assert_eq!(
                kept,
                Some(wide),
                "a count above 32 bits is kept with a time"
            );
        }
        let rule = "a count of zero with a time is refused";
        assert_eq!(PendingSummary::new(0, Some(at)), None, "{rule}");
        let held =
            PendingSummary::new(3, Some(at)).map(|summary| (summary.count(), summary.oldest()));
        assert_eq!(
            held,
            Some((3, Some(at))),
            "a positive count with a time is kept"
        );
        let empty = PendingSummary::new(0, None).map(|summary| (summary.count(), summary.oldest()));
        assert_eq!(
            empty,
            Some((0, None)),
            "a count of zero with no time is kept"
        );
    }

    fn index_fixture(mint: &mut Mint) -> Vec<(Record, Vec<IndexEntry>)> {
        let mut fixture = Vec::new();
        for full in [false, true] {
            let Record::Event(built) = mint.record(RecordKind::Event, full) else {
                unreachable!("the builder builds an event")
            };
            let foreign = built.compartment != CompartmentId::of(built.scope);
            let set = built.task.is_some() && !built.subjects.is_empty() && foreign;
            let rule =
                "the full event alone carries a task, subjects and a compartment of another scope";
            assert_eq!(set, full, "{rule}");
            let plain = super::Event {
                status: EventStatus::Pending,
                correlation_id: None,
                ..built
            };
            let correlation =
                CorrelationId::mint(mint.ids, 9).expect("an id time inside the id range");
            let delivery = || IndexEntry::Delivery(plain.delivery_id.clone());
            let source = || IndexEntry::PendingSource(plain.delivery_id.source().clone());
            let correlated = super::Event {
                correlation_id: Some(correlation),
                ..plain.clone()
            };
            let handled = super::Event {
                status: EventStatus::Handled,
                ..correlated.clone()
            };
            let uncorrelated = super::Event {
                status: EventStatus::Handled,
                ..plain.clone()
            };
            // The full event is bound to a task, so its pending forms hold the task's entry.
            let bound: Vec<IndexEntry> = plain
                .task
                .map(IndexEntry::PendingEventTask)
                .into_iter()
                .collect();
            let with_bound = |mut entries: Vec<IndexEntry>| {
                entries.extend(bound.iter().cloned());
                entries
            };
            fixture.extend([
                (
                    Record::Event(plain.clone()),
                    with_bound(vec![delivery(), source()]),
                ),
                (
                    Record::Event(correlated),
                    with_bound(vec![
                        delivery(),
                        source(),
                        IndexEntry::PendingCorrelation(correlation),
                    ]),
                ),
                (Record::Event(handled), vec![delivery()]),
                (Record::Event(uncorrelated), vec![delivery()]),
            ]);
            let Record::Wait(built) = mint.record(RecordKind::Wait, full) else {
                unreachable!("the builder builds a wait")
            };
            let rule = "the full wait alone carries the largest deadline";
            assert_eq!(built.deadline.as_millis() == u64::MAX, full, "{rule}");
            let open = super::Wait {
                state: WaitState::Open,
                ..built
            };
            fixture.push((
                Record::Wait(open.clone()),
                vec![
                    IndexEntry::OpenWaitTask(open.task),
                    IndexEntry::WaitTask(open.task),
                    IndexEntry::OpenWaitDeadline(open.deadline),
                ],
            ));
            for state in [
                WaitState::Completed,
                WaitState::TimedOut,
                WaitState::Cancelled,
            ] {
                let settled = super::Wait {
                    state,
                    ..open.clone()
                };
                fixture.push((Record::Wait(settled), vec![IndexEntry::WaitTask(open.task)]));
            }
        }
        fixture.extend(task_rows(mint));
        fixture.extend(operation_link_and_claim_rows(mint));
        let others = [
            (RecordKind::Scope, Vec::new()),
            (RecordKind::TraceEntry, Vec::new()),
            (RecordKind::Subject, Vec::new()),
            (RecordKind::SourceCursor, vec![IndexEntry::Source]),
            (RecordKind::Note, Vec::new()),
            (RecordKind::Spend, Vec::new()),
        ];
        for (kind, entries) in others {
            for full in [false, true] {
                fixture.push((mint.record(kind, full), entries.clone()));
            }
        }
        for full in [false, true] {
            let Record::Connection(built) = mint.record(RecordKind::Connection, full) else {
                unreachable!("the builder builds a connection")
            };
            for state in [
                ConnectionState::Proposed,
                ConnectionState::Admitted,
                ConnectionState::Suspended,
                ConnectionState::Revoked,
            ] {
                let connection = Connection {
                    state,
                    ..built.clone()
                };
                fixture.push((Record::Connection(connection), Vec::new()));
            }
        }
        fixture
    }

    /// A task with a parent has a `ChildOf` entry. `ClaimableFrom` indexes only `Pending` or `Running` tasks
    /// whose expiry is unset or below the largest time. It indexes them at `created_at` when the expiry is unset
    /// and one millisecond after the expiry otherwise.
    fn task_rows(mint: &mut Mint) -> Vec<(Record, Vec<IndexEntry>)> {
        let at = |millis: u64| Timestamp::from_millis(millis);
        let Record::Task(plain) = mint.record(RecordKind::Task, false) else {
            unreachable!("the builder builds a task")
        };
        let Record::Task(full) = mint.record(RecordKind::Task, true) else {
            unreachable!("the builder builds a task")
        };
        let parent = full.parent_task.expect("the full task has a parent");
        let created = plain.created_at.as_millis();
        let expiry = full
            .lease_expires_at
            .expect("the full task holds a lease")
            .as_millis();
        let task = |state, expires: Option<u64>, parent| {
            Record::Task(super::Task {
                state,
                lease_expires_at: expires.map(at),
                parent_task: parent,
                ..plain.clone()
            })
        };
        let mut rows = vec![
            (
                Record::Task(plain.clone()),
                vec![IndexEntry::ClaimableFrom(at(created))],
            ),
            (
                Record::Task(full.clone()),
                vec![
                    IndexEntry::ChildOf(parent),
                    IndexEntry::ClaimableFrom(at(expiry + 1)),
                ],
            ),
            (
                task(TaskState::Pending, Some(41), None),
                vec![IndexEntry::ClaimableFrom(at(42))],
            ),
            (
                task(TaskState::Running, Some(0), Some(parent)),
                vec![
                    IndexEntry::ChildOf(parent),
                    IndexEntry::ClaimableFrom(at(1)),
                ],
            ),
            (
                task(TaskState::Running, Some(u64::MAX - 1), None),
                vec![IndexEntry::ClaimableFrom(at(u64::MAX))],
            ),
            (task(TaskState::Running, Some(u64::MAX), None), Vec::new()),
            (
                task(TaskState::Pending, Some(u64::MAX), Some(parent)),
                vec![IndexEntry::ChildOf(parent)],
            ),
        ];
        for state in [TaskState::Waiting, TaskState::Done, TaskState::Cancelled] {
            rows.push((task(state, None, None), Vec::new()));
            rows.push((
                task(state, Some(9), Some(parent)),
                vec![IndexEntry::ChildOf(parent)],
            ));
        }
        rows
    }

    /// An operation holds its task's entry in every state; a link holds `OwnerLinkTo` of its `to` while its
    /// origin is `Owner`; a claim holds `ResultOf` of its subject while `Verified` or `Disputed`.
    fn operation_link_and_claim_rows(mint: &mut Mint) -> Vec<(Record, Vec<IndexEntry>)> {
        let mut rows = Vec::new();
        for full in [false, true] {
            let Record::Operation(operation) = mint.record(RecordKind::Operation, full) else {
                unreachable!("the builder builds an operation")
            };
            for state in [
                OperationState::Intended,
                OperationState::Dispatched,
                OperationState::Confirmed,
                OperationState::Failed,
                OperationState::Unknown,
            ] {
                let record = Record::Operation(super::Operation {
                    state,
                    ..operation.clone()
                });
                rows.push((record, vec![IndexEntry::OperationTask(operation.task)]));
            }
            let Record::Link(link) = mint.record(RecordKind::Link, full) else {
                unreachable!("the builder builds a link")
            };
            let rule = "the full link alone is the owner's";
            assert_eq!(link.origin == Origin::Owner, full, "{rule}");
            for origin in [Origin::Extractor, Origin::Agent] {
                let record = Record::Link(super::Link {
                    origin,
                    ..link.clone()
                });
                rows.push((record, Vec::new()));
            }
            let owner = Record::Link(super::Link {
                origin: Origin::Owner,
                ..link.clone()
            });
            rows.push((owner, vec![IndexEntry::OwnerLinkTo(link.to)]));
            let Record::Claim(claim) = mint.record(RecordKind::Claim, full) else {
                unreachable!("the builder builds a claim")
            };
            let claimed = Record::Claim(super::Claim {
                state: ClaimState::Claimed,
                ..claim.clone()
            });
            rows.push((claimed, Vec::new()));
            for state in [ClaimState::Verified, ClaimState::Disputed] {
                let record = Record::Claim(super::Claim {
                    state,
                    ..claim.clone()
                });
                rows.push((record, vec![IndexEntry::ResultOf(claim.subject)]));
            }
        }
        rows
    }

    #[test]
    fn index_entries_covers_every_kind_and_state() {
        let mut mint = Mint::new(Timestamp::from_millis(1), 1);
        let fixture = index_fixture(&mut mint);
        let mut kinds: Vec<RecordKind> = fixture.iter().map(|(record, _)| record.kind()).collect();
        kinds.sort();
        kinds.dedup();
        assert_eq!(kinds, RecordKind::ALL, "the fixture holds every kind");
        for (record, entries) in fixture {
            let rule = format!("the index entries of a {:?}", record.kind());
            assert_eq!(index_entries(&record), entries, "{rule}");
        }
    }

    #[test]
    fn an_index_entry_starts_at_the_least_key_of_its_kind() {
        let mut mint = Mint::new(Timestamp::from_millis(1), 1);
        let entries = index_fixture(&mut mint).into_iter();
        let mut read = BTreeSet::new();
        for entry in entries.flat_map(|(_, entries)| entries) {
            let kind = entry.kind();
            let wanted = match kind {
                RecordKind::Operation => None,
                RecordKind::SourceCursor => Some((kind, vec![0])),
                _ => Some((kind, vec![0; 16])),
            };
            let (of, least) = entry.rows();
            let least = least.map(|key| (key.kind(), key.to_bytes()));
            assert_eq!((of, least), (kind, wanted), "{entry:?}");
            read.insert(kind);
        }
        let named = [
            RecordKind::Event,
            RecordKind::Wait,
            RecordKind::Task,
            RecordKind::Operation,
            RecordKind::Link,
            RecordKind::Claim,
            RecordKind::SourceCursor,
        ];
        let rule = "the fixture holds an entry of each kind that an entry can name";
        assert_eq!(read, BTreeSet::from(named), "{rule}");
    }

    /// `time_of` reads the time of the entry of the index it is asked of, against the hand-written entries of
    /// the fixture: a claimable task holds its `ClaimableFrom` time and no deadline, an open wait its deadline
    /// and no `ClaimableFrom` time, and every other record neither.
    #[test]
    fn time_of_reads_the_entry_of_its_own_index() {
        let mut mint = Mint::new(Timestamp::from_millis(1), 1);
        let (mut tasks, mut waits) = (0, 0);
        for (record, entries) in index_fixture(&mut mint) {
            let claimable = entries.iter().find_map(|entry| match entry {
                IndexEntry::ClaimableFrom(at) => Some(*at),
                _ => None,
            });
            let deadline = entries.iter().find_map(|entry| match entry {
                IndexEntry::OpenWaitDeadline(at) => Some(*at),
                _ => None,
            });
            let rule = format!("the due times of a {:?} with {entries:?}", record.kind());
            assert_eq!(
                DueIndex::ClaimableFrom.time_of(&record),
                claimable,
                "{rule}"
            );
            assert_eq!(
                DueIndex::OpenWaitDeadline.time_of(&record),
                deadline,
                "{rule}"
            );
            tasks += usize::from(claimable.is_some());
            waits += usize::from(deadline.is_some());
        }
        assert!(tasks > 0, "the fixture holds a claimable task");
        assert!(waits > 0, "the fixture holds an open wait");
    }

    #[test]
    fn a_task_holds_the_restart_bound_s_entry_only_at_or_above_the_bound_with_a_claimable_time() {
        let mut mint = Mint::new(Timestamp::from_millis(1), 1);
        let at = |millis: u64| Timestamp::from_millis(millis);
        let Record::Task(plain) = mint.record(RecordKind::Task, false) else {
            unreachable!("the builder builds a task")
        };
        let created = plain.created_at.as_millis();
        let bound = crate::verbs::RESTART_BOUND;
        let task = |state, expires: Option<u64>, grants| {
            Record::Task(super::Task {
                state,
                lease_expires_at: expires.map(at),
                grants_since_step: grants,
                ..plain.clone()
            })
        };
        let both = |time| {
            vec![
                IndexEntry::ClaimableFrom(time),
                IndexEntry::AtRestartBound(time),
            ]
        };
        let rows = [
            (task(TaskState::Pending, None, bound), both(at(created))),
            (task(TaskState::Running, Some(41), u32::MAX), both(at(42))),
            (
                task(TaskState::Pending, None, bound - 1),
                vec![IndexEntry::ClaimableFrom(at(created))],
            ),
            (task(TaskState::Waiting, None, bound), Vec::new()),
            (task(TaskState::Done, None, bound), Vec::new()),
            (task(TaskState::Cancelled, None, bound), Vec::new()),
            (task(TaskState::Running, Some(u64::MAX), bound), Vec::new()),
        ];
        let mut held = 0;
        for (record, entries) in rows {
            let rule = format!("the index entries and due times of {record:?}");
            assert_eq!(index_entries(&record), entries, "{rule}");
            let time = |pick: fn(&IndexEntry) -> Option<Timestamp>| entries.iter().find_map(pick);
            let claimable = time(|entry| match entry {
                IndexEntry::ClaimableFrom(time) => Some(*time),
                _ => None,
            });
            let restart = time(|entry| match entry {
                IndexEntry::AtRestartBound(time) => Some(*time),
                _ => None,
            });
            assert_eq!(
                (
                    DueIndex::ClaimableFrom.time_of(&record),
                    DueIndex::AtRestartBound.time_of(&record)
                ),
                (claimable, restart),
                "{rule}"
            );
            held += usize::from(restart.is_some());
        }
        assert_eq!(held, 2, "two rows hold the entry at the restart bound");
    }

    #[test]
    fn a_task_moved_past_a_time_holds_a_lease_s_holder_beside_its_expiry() {
        let mut mint = Mint::new(Timestamp::from_millis(1), 1);
        let (at, bound) = (1 << 40, crate::verbs::RESTART_BOUND);
        let later = Some(Timestamp::from_millis(at + 1));
        for index in [DueIndex::ClaimableFrom, DueIndex::AtRestartBound] {
            let free = counted_task(&mut mint, TaskState::Pending, at, None, bound);
            let held = counted_task(&mut mint, TaskState::Running, 0, Some(at - 1), bound);
            for record in [free, held] {
                let Record::Task(was) = &record else {
                    unreachable!("counted_task builds a task")
                };
                let moved = moved_to(index, &record, Timestamp::from_millis(at));
                let Record::Task(task) = &moved else {
                    unreachable!("a moved task is a task")
                };
                let rule = format!("{index:?}: a moved task holds a whole lease at its new time");
                let whole = (task.is_well_formed(), task.lease_holder.is_some());
                assert_eq!(
                    (whole, index.time_of(&moved)),
                    ((true, true), later),
                    "{rule}"
                );
                let rule =
                    format!("{index:?}: a leased task keeps its holder where its time moves");
                let kept = was.lease_holder.or(task.lease_holder);
                assert_eq!(task.lease_holder, kept, "{rule}");
            }
        }
    }

    #[test]
    #[should_panic(expected = "OpenWaitDeadline holds no Task")]
    fn moved_to_refuses_a_task_under_a_wait_index() {
        let task = Mint::new(Timestamp::from_millis(1), 1).task();
        let at = task.created_at;
        moved_to(DueIndex::OpenWaitDeadline, &Record::Task(task), at);
    }

    #[test]
    #[should_panic(expected = "ClaimableFrom holds no Wait")]
    fn moved_to_refuses_a_wait_under_a_task_index() {
        let mut mint = Mint::new(Timestamp::from_millis(1), 1);
        let wait = super::due_wait(&mut mint, WaitState::Open, 1);
        moved_to(DueIndex::ClaimableFrom, &wait, mint.at);
    }

    fn run_indexed(store: &InMemoryRecordStore, run: u64) {
        let (other, stopped) = (store.worker(), store.worker());
        stopped.kill_after(0);
        conformance_indexed(store, &other, &stopped, run);
    }

    #[test]
    fn the_second_suite_runs_at_every_store_clock() {
        for millis in [0, (1 << 48) - 1, 1 << 48, u64::MAX] {
            let store = InMemoryRecordStore::new();
            store.set(Timestamp::from_millis(millis));
            run_indexed(&store, 1);
            run_indexed(&store, 2);
        }
    }

    #[test]
    fn the_second_suite_refuses_a_handle_passed_twice() {
        let (first, second) = (InMemoryRecordStore::new(), InMemoryRecordStore::new());
        let third = first.worker();
        let shapes: [[&dyn RecordStore; 3]; 3] = [
            [&first, &first, &third],
            [&first, &third, &third],
            [&first, &second, &first],
        ];
        for [store, other, stopped] in shapes {
            let call = AssertUnwindSafe(|| conformance_indexed(store, other, stopped, 1));
            let refusal =
                std::panic::catch_unwind(call).expect_err("a handle passed twice is refused");
            let text = refusal
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            assert!(
                text.contains("three data addresses"),
                "the refusal names the rule: {text}"
            );
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Fold {
        LeadingSpace,
        TrailingNul,
        Cut,
        UpToNul,
        Composed,
        JoinedBy(char),
        EitherOrder,
    }

    impl Fold {
        fn text(self, text: &str) -> String {
            match self {
                Self::LeadingSpace => text.trim_start().to_owned(),
                Self::TrailingNul => text.trim_end_matches('\0').to_owned(),
                Self::Cut => {
                    let kept = &text.as_bytes()[..text.len().min(SourceId::MAX_LEN - 1)];
                    String::from_utf8_lossy(kept).into_owned()
                }
                Self::UpToNul => text.split('\0').next().unwrap_or_default().to_owned(),
                Self::Composed => text.replace("E\u{301}", "\u{c9}"),
                Self::JoinedBy(_) | Self::EitherOrder => text.to_owned(),
            }
        }

        fn id(self, id: &DeliveryId) -> (String, String) {
            let (source, key) = (id.source().as_str(), id.key().as_str());
            match self {
                Self::JoinedBy(mark) => (format!("{source}{mark}{key}"), String::new()),
                Self::EitherOrder => (source.min(key).to_owned(), source.max(key).to_owned()),
                _ => (self.text(source), self.text(key)),
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Fault {
        DueTasksPassesItsLimit,
        DueTasksPassesItsTime,
        DueTasksTakesAnIndexOfWaits,
        TaskRowLosesTheRow,
        GreatestKeyOfADelivery,
        LatestPutOfADelivery,
        LatestInsertOfADelivery,
        OldestOfADelivery,
        DeliveryFolds(Fold),
        DeliveryMatchesAKeyPrefix,
        DeliveryMissesATaskBoundEvent,
        DeliveryForgetsAMovedKey,
        HandledInTheSummary,
        SummaryFolds(Fold),
        SummaryCountsDeliveryIds,
        SummarySkipsATimeOfZero,
        SummaryReadsAThousand,
        SummaryTimesAThousand,
        SummaryComparesSignedTimes,
        SummaryKeepsARefusedTime,
        SummaryMatchesAKey,
        CorrelationReadsABoundTask,
        CorrelationReadsAnEventOfItsId,
        CorrelationKeepsAClaimedHandledEvent,
        CorrelationHalvesAPageUnderTheLargestLimit,
        OpenWaitsReadAWaitOfItsId,
        OpenWaitsForgetATimedOutWait,
        PagesLeaveOutOldIds(RecordKind),
        PagesReturnAnEarlierBody,
        PagesPinTheirFirstPage,
        FencedMarkLeavesTheReads,
        InvalidAppliesTheRest,
        SubjectScanOrdersByDraw,
        PagesIgnoreAfter,
        PagesIgnoreAfterAtLimitOne,
        OpenWaitsIgnoreState,
        PagesLimitBeforeState,
        NormalizesSchema,
        LaggingClock,
        LaggingStoppedClock,
        CachesMisses,
        CachesLastMiss,
        CachesHits,
        FreezesAtARefusal,
        StoppedJudgesAFence,
        StoppedWritesAnotherSubject,
        StoppedLandsAPutOfAnEvent,
        /// The handle's scan of Subject leaves out the row of the least key: at every scan, or, with
        /// `after_a_live_commit`, once the kind holds more rows than at the handle's first scan of it.
        StoppedScanLeavesOutASubject {
            after_a_live_commit: bool,
        },
        PagesReturnAStrayRow,
        WithReadsResultOfAClaimedClaim,
        WithReadsThroughATime,
        WithTakesATaskOneGrantBelowTheBound,
        WithComparesKeyBytes,
        WithReadsPastALaterKindCursor,
        WithDropsLandedEntries,
        WithKeepsAStaleEntry,
        WithCapsATimeEntryAtOnePage,
        WithKeepsARefusedEntry,
        WithKeepsItsFirstPage,
        WithHidesARowBesideALeave,
        WithDropsAMovedOperation,
        ChildOfLeavesOutALeasedRunningChild,
        ChildOfHoldsTheParent,
        SourceIgnoresTheCursor,
        SourceDropsAFailedCursor,
        /// The live handle's `Source` rows keep each key's first-read version until that handle scans the
        /// cursor kind.
        SourceKeepsRowsUntilAScan,
        SourceRequiresAStoredBound,
        SourceUpdateDropsAnotherCursor,
        /// The live handle's `Source` rows keep a key's last-read version while the cursor's position and check
        /// stay as read, so a change of its failure alone is lost.
        SourceKeepsARowWhoseFailureAloneChanged,
        /// The stopped handle's `Source` rows keep each key's first-read version.
        StoppedKeepsSourceBodies,
        /// The stopped handle's `Source` read past a cursor key returns no record.
        StoppedEndsSourceAtItsFirstPage,
        /// The stopped handle's `Source` read past a cursor key at the largest limit returns no record.
        StoppedEndsSourceAtTheLargestLimit,
        /// After the stopped handle's first refused commit, each `Source` query keeps the keys of its first
        /// answer, with each key's current version.
        StoppedFreezesSourceKeysAtItsStop,
        /// The live handle's `Source` rows keep a key's last-read row across a put that changes the named field
        /// of its cursor and leaves the other two of position, check and failure as read.
        SourceLosesAChangeOfOnly(Lone),
        /// A `Source` page at a limit under the largest holds at most half the page bound's records.
        /// `run_faulty` gives the fault to the stopped handle.
        SourceHalvesAPageUnderTheLargestLimit,
        /// The handle built with a peer returns the row its peer read last for a key whose stored cursor
        /// differs from that row in the position alone. The peer keeps each `Source` row it reads.
        StoppedReadsAPositionOnceItsPeerHas,
        WithLeavesOutAKey,
        WithReturnsAnotherVersionOfAKey,
        GetChangesTheBodyOfAKey,
        GetHidesAKey,
        DueOrdersByKey,
        DueReadsTheClock,
        DueComparesKeyBytesAcrossKinds,
        DueNeedsAStoredPair,
        DueKeepsARecordThatLeft,
        DueKeepsAMovedRecordAtItsOldTime,
        DueContinuesFromItsFirstPage,
        DueContinuationDropsAMovedRecord,
        DueKeepsItsViewUntilAScan,
        WithKeepsFirstPagesUntilAScan,
        StoppedLosesTheDueRead,
        StoppedRefusesTheDueRead,
        StoppedReadsThroughAsExclusive,
        StoppedReadsOnlyThrough(DueIndex),
        DueRepeatsTheCursorRow,
        DueFirstPageLeavesOutItsLeastRow,
        LosesAWaitOfTheLargestDeadline,
        DueClaimableAtTheExpiry,
        DueTakesARefusedPut(DueIndex),
        DueLeavesOutTasksCreatedPastThrough,
        StoppedLosesTheNewReads,
        MintedTaskHoldsARow,
        AbsentLandsOnAHeldKey,
        VersionLandsAtAnyVersion,
        FailedCheckAppliesThePuts,
        RefusedPutsScan,
        NotesReadAsAbsent,
        FenceComparesLow32Bits,
        UnfencedLoweringIsFenced,
        CursorScanIgnoresCase,
        ReadsOnlyItsOwnWrites,
        OversizedCommitsInTwoParts,
        PutComparesLow32Bits,
        CheckComparesLow32Bits,
        ScanInCommitOrder(RecordKind),
        CheckPassesTheVersionBefore(RecordKind),
        KeepsADeadlineOfMax,
        KeepsADeadlineOfZero,
        SettledHeldAsADouble,
        DropsTheEvidence(RecordKind),
        ScanStopsAtAThousand,
        RefusesABodyAtTheBound,
        RefusesAStored(Third),
        OversizedAppliesTheRest,
        JudgesGuardsBeforeSize,
        SizesOnlyInserts,
        TaskKeepsItsFirst(Kept),
        TaskKeepsItsFactsBesideItsState,
        TaskKeepsItsBitBesideItsState,
        TaskWritesItsBitAloneOnce,
        ConnectionLoses(Lost),
        DisputedClaimKeptAsVerified,
        KeepsTheLow63BitsOf(Wide),
        TradesTheStepTimes,
        KeepsItsStored(Stood),
        Bound {
            states: u64,
            holds: u64,
        },
        LandsOneUnderItsBound,
        PastTheBoundAppliesTheRest,
        PastTheBoundStoresItsBody,
        PendingSortsDownward,
        PendingKeepsTheCursorRow,
        WithEndsPastAnUnstoredKey,
        PendingPassesTheLimit,
        WithHalvesAPendingPageUnderTheLargestLimit,
        PendingLosesTheTask,
        PendingLosesTheCorrelation,
        PendingRepeatsTheFirstCorrelation,
        PendingTakesTheFirstCompartment,
        PendingKeepsEveryStatusPastACursor,
        PendingKeepsEveryStatusPastACursorAtTheLargestLimit,
        PendingRepeatsItsFirstRow,
        PendingAddsAnotherSource,
        StoppedKeepsItsFirstPendingPage,
        WithEndsPastALeftEvent,
        PendingTakesARefusedPut,
        PendingKeepsEveryStatusOnAFirstPage,
        PendingTakesARefusedPutOnEveryHandle,
        OtherKeepsItsFirstPendingPage,
        PendingFoldsTheSourceCase,
        PendingKeepsItsFirstFields,
        PendingLosesATaskWithNoCorrelation,
        PendingMatchesASourcePrefix,
        PendingKeepsItsFirstSource,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Third {
        InternalOrigin,
        LegacyCause,
        CompletedOutcome,
        TimedOutWait,
        UnknownOperation,
        AgentOrigin,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Kept {
        State,
        Exposed,
        ReadPrivate,
        Woken,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Lost {
        State(ConnectionState, ConnectionState),
        Definition,
        Repeat,
        Order,
        ConnectorBound,
        VersionBound,
        CredentialBound,
    }

    impl Lost {
        fn strip(self, connection: &mut Connection) {
            let cut = |text: &str| text[..text.len().min(63)].to_owned();
            match self {
                Self::State(put, kept) if connection.state == put => connection.state = kept,
                Self::State(..) => {}
                Self::Definition => connection.definition = None,
                Self::Repeat => {
                    let mut kept = Vec::new();
                    for credential in connection.credentials.drain(..) {
                        if !kept.contains(&credential) {
                            kept.push(credential);
                        }
                    }
                    connection.credentials = kept;
                }
                Self::Order => connection.credentials.sort(),
                Self::ConnectorBound => {
                    let text = cut(connection.connector.as_str());
                    connection.connector = ConnectorName::new(&text).expect("a label");
                }
                Self::VersionBound => {
                    let text = cut(connection.connector_version.as_str());
                    connection.connector_version = ConnectorVersion::new(&text).expect("a label");
                }
                Self::CredentialBound => {
                    for credential in &mut connection.credentials {
                        let text = cut(credential.as_str());
                        *credential = CredentialRef::new(&text).expect("a label");
                    }
                }
            }
        }
    }

    /// A field whose value in the full fixture of its kind has bit 63 set.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Wide {
        PausedAt,
        FailedAt,
        PendingAfterMs,
        PendingAlertAt,
    }

    /// `Stood` selects the field that `Fault::KeepsItsStored` copies from the held row.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Stood {
        PausedAt,
        PendingAfterMs,
        PendingAlertAt,
    }

    /// `Lone` names the one field of position, check and failure in which two rows of a cursor differ.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Lone {
        Position,
        Check,
        Failure,
    }

    impl Lone {
        /// Whether `old` and `new` are cursors that differ in this field and agree in the other two.
        fn alone_changed(self, old: &Record, new: &Record) -> bool {
            let (Record::SourceCursor(old), Record::SourceCursor(new)) = (old, new) else {
                return false;
            };
            let changed = [
                old.position != new.position,
                old.checked_at != new.checked_at,
                old.last_failure != new.last_failure,
            ];
            changed == [Self::Position, Self::Check, Self::Failure].map(|field| field == self)
        }
    }

    /// The conformance suites use `Fault` to exercise `RecordStore` contract violations.
    /// The caching faults keep indexed answers by query on their own handle and drop them on that handle's
    /// successful commits.
    struct Faulty<'a> {
        inner: &'a InMemoryRecordStore,
        fault: Fault,
        puts: Mutex<Vec<Key>>,
        left: Mutex<Vec<DeliveryId>>,
        dead: Mutex<Vec<Key>>,
        frozen: Mutex<Option<Vec<Versioned>>>,
        firsts: Mutex<Vec<Record>>,
        times: Mutex<BTreeMap<Key, Timestamp>>,
        answers: Mutex<Vec<(String, Box<dyn Any + Send>)>>,
        ghosts: Mutex<Vec<Record>>,
        own: Mutex<BTreeMap<Key, Versioned>>,
        inserted: Mutex<BTreeMap<Key, usize>>,
        first_subject_count: Mutex<Option<usize>>,
        stray: Option<Key>,
        /// The index entries of each key's first stored record, which `WithKeepsAStaleEntry` matches on.
        stale: Mutex<BTreeMap<Key, Vec<IndexEntry>>>,
        /// The index entries of each put of a refused commit, which `WithKeepsARefusedEntry` matches on.
        refused: Mutex<Vec<(Key, Vec<IndexEntry>)>>,
        /// `DueTakesARefusedPut(index)` saves the refused record in `taken` when `index.time_of` yields distinct
        /// `Some` values for the held and refused records.
        taken: Mutex<BTreeMap<Key, Record>>,
        /// `flipped` tracks task keys whose successful commit changed `woken` while preserving `state`, `exposed`,
        /// and `read_private`.
        flipped: Mutex<Vec<Key>>,
        /// The `Source` rows the faults that keep a row's version hold, by key.
        sources: Mutex<BTreeMap<Key, Versioned>>,
        /// Whether the handle has refused a commit with `Unavailable`.
        stopped: Mutex<bool>,
        /// `first_rows` retains the first row `pending_of` returns for each `EventId`.
        first_rows: Mutex<BTreeMap<EventId, PendingEvent>>,
        /// `first_sources` retains the source `pending_of` first reads for each `EventId` under the fault
        /// `PendingKeepsItsFirstSource`.
        first_sources: Mutex<BTreeMap<EventId, SourceId>>,
        /// The handle whose `sources` the fault `StoppedReadsAPositionOnceItsPeerHas` reads.
        peer: Option<&'a Self>,
    }

    impl<'a> Faulty<'a> {
        fn new(inner: &'a InMemoryRecordStore, fault: Fault) -> Self {
            Self {
                inner,
                fault,
                puts: Mutex::new(Vec::new()),
                left: Mutex::new(Vec::new()),
                dead: Mutex::new(Vec::new()),
                frozen: Mutex::new(None),
                firsts: Mutex::new(Vec::new()),
                times: Mutex::new(BTreeMap::new()),
                answers: Mutex::new(Vec::new()),
                ghosts: Mutex::new(Vec::new()),
                own: Mutex::new(BTreeMap::new()),
                inserted: Mutex::new(BTreeMap::new()),
                first_subject_count: Mutex::new(None),
                stray: None,
                stale: Mutex::new(BTreeMap::new()),
                refused: Mutex::new(Vec::new()),
                taken: Mutex::new(BTreeMap::new()),
                flipped: Mutex::new(Vec::new()),
                sources: Mutex::new(BTreeMap::new()),
                stopped: Mutex::new(false),
                first_rows: Mutex::new(BTreeMap::new()),
                first_sources: Mutex::new(BTreeMap::new()),
                peer: None,
            }
        }

        /// A page of one of the stray row's kind returns the stray row.
        fn with_stray(inner: &'a InMemoryRecordStore, stray: Key) -> Self {
            Self {
                stray: Some(stray),
                ..Self::new(inner, Fault::PagesReturnAStrayRow)
            }
        }

        fn wrong_pending_rows(
            &self,
            source: &SourceId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<PendingEvent>, PortError> {
            let entry = IndexEntry::PendingSource(source.clone());
            let every = match self.fault {
                Fault::PendingKeepsEveryStatusPastACursor => after.is_some(),
                Fault::PendingKeepsEveryStatusPastACursorAtTheLargestLimit => {
                    after.is_some() && limit == PageLimit::MAX
                }
                Fault::PendingKeepsEveryStatusOnAFirstPage => after.is_none(),
                _ => false,
            };
            let mut firsts = self
                .first_sources
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let mut ghosts = self
                .ghosts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if self.fault == Fault::PendingTakesARefusedPutOnEveryHandle
                && let Some(peer) = self.peer
            {
                let held = peer.ghosts.lock().unwrap_or_else(PoisonError::into_inner);
                ghosts.extend(held.iter().cloned());
            }
            let stored = self.inner.scan(RecordKind::Event)?.into_iter();
            let (mut events, mut others) = (BTreeMap::new(), Vec::new());
            for record in stored.map(Versioned::into_record).chain(ghosts) {
                let ours = index_entries(&record).contains(&entry);
                let Record::Event(event) = record else {
                    continue;
                };
                let held = event.delivery_id.source();
                let alike = match self.fault {
                    Fault::PendingFoldsTheSourceCase => {
                        held.as_str().eq_ignore_ascii_case(source.as_str())
                    }
                    Fault::PendingMatchesASourcePrefix => {
                        held.as_str().starts_with(source.as_str())
                    }
                    Fault::PendingKeepsItsFirstSource => {
                        firsts.entry(event.id).or_insert_with(|| held.clone()) == source
                    }
                    _ => false,
                };
                let folded = alike && event.status == EventStatus::Pending;
                if ours || folded || (every && held == source) {
                    events.insert(event.id, event);
                } else if event.status == EventStatus::Pending {
                    others.push(event);
                }
            }
            let mut rows: Vec<PendingEvent> = events.values().map(PendingEvent::of).collect();
            if self.fault == Fault::PendingAddsAnotherSource {
                let past = |event: &&super::Event| after.is_none_or(|after| event.id > after);
                let least = others.iter().filter(past).min_by_key(|event| event.id);
                rows.extend(least.map(PendingEvent::of));
                rows.sort_by_key(|row| row.id);
            }
            if self.fault == Fault::PendingKeepsTheCursorRow {
                rows.retain(|row| after.is_none_or(|after| row.id >= after));
            } else {
                rows.retain(|row| after.is_none_or(|after| row.id > after));
            }
            if self.fault == Fault::PendingSortsDownward {
                rows.reverse();
            }
            if self.fault == Fault::PendingRepeatsItsFirstRow
                && let Some(&first) = rows.first()
            {
                rows.insert(0, first);
            }
            let mut most = limit.get();
            if self.fault == Fault::PendingPassesTheLimit {
                most += 1;
            }
            rows.truncate(most);
            let first = rows.first().map(|row| row.compartment);
            if self.fault == Fault::PendingTakesTheFirstCompartment
                && let Some(first) = first
            {
                rows.iter_mut().for_each(|row| row.compartment = first);
            }
            if self.fault == Fault::PendingLosesTheTask {
                rows.iter_mut().for_each(|row| row.task = None);
            }
            if self.fault == Fault::PendingLosesATaskWithNoCorrelation {
                let bare = rows.iter_mut().filter(|row| row.correlation_id.is_none());
                bare.for_each(|row| row.task = None);
            }
            if self.fault == Fault::PendingLosesTheCorrelation {
                rows.iter_mut().for_each(|row| row.correlation_id = None);
            }
            if self.fault == Fault::PendingRepeatsTheFirstCorrelation {
                let first = rows.iter().find_map(|row| row.correlation_id);
                for row in &mut rows {
                    row.correlation_id = row.correlation_id.and(first);
                }
            }
            Ok(rows)
        }

        fn matching_events(&self, entry: &IndexEntry) -> Result<Vec<Versioned>, PortError> {
            let rows = self.inner.scan(RecordKind::Event)?.into_iter();
            Ok(rows
                .filter(|row| index_entries(row.record()).contains(entry))
                .collect())
        }

        fn stray_page(
            &self,
            kind: RecordKind,
            limit: PageLimit,
        ) -> Result<Option<Vec<Versioned>>, PortError> {
            let wanted = |key: &&Key| limit.get() == 1 && key.kind() == kind;
            let Some(key) = self.stray.as_ref().filter(wanted) else {
                return Ok(None);
            };
            Ok(Some(self.inner.get(key)?.into_iter().collect()))
        }

        const fn caches(&self) -> bool {
            matches!(
                self.fault,
                Fault::CachesMisses | Fault::CachesLastMiss | Fault::CachesHits
            )
        }

        /// `WithKeepsItsFirstPage` replays the saved first page for the same entry and limit.
        fn first_page(
            &self,
            entry: &IndexEntry,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            let query = format!("{entry:?} first {}", limit.get());
            let rows = self.inner.records_with(entry, None, limit)?;
            let mut answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
            let kept = answers
                .iter()
                .find(|(asked, _)| *asked == query)
                .and_then(|(_, answer)| answer.downcast_ref::<Vec<Versioned>>());
            let Some(kept) = kept else {
                answers.push((query, Box::new(rows.clone())));
                return Ok(rows);
            };
            if self.fault == Fault::WithKeepsItsFirstPage {
                return Ok(kept.clone());
            }
            let held = |key: Key| rows.iter().any(|row| row.record().key() == key);
            let left = kept.iter().any(|row| !held(row.record().key()));
            Ok(rows.iter().skip(usize::from(left)).cloned().collect())
        }

        fn ignores_after(&self, limit: PageLimit) -> bool {
            self.fault == Fault::PagesIgnoreAfter
                || (self.fault == Fault::PagesIgnoreAfterAtLimitOne && limit.get() == 1)
        }

        fn kept(&self, entry: &IndexEntry) -> Option<Vec<Versioned>> {
            let frozen = self.frozen.lock().unwrap_or_else(PoisonError::into_inner);
            let rows = frozen.as_ref()?.iter();
            let rows = rows.filter(|row| index_entries(row.record()).contains(entry));
            Some(rows.cloned().collect())
        }

        fn kept_page(
            &self,
            entry: &IndexEntry,
            after: Option<Key>,
            limit: PageLimit,
        ) -> Option<Vec<Versioned>> {
            let rows = self.kept(entry)?.into_iter();
            let rows = rows.filter(|row| {
                after
                    .as_ref()
                    .is_none_or(|after| row.record().key() > *after)
            });
            Some(rows.take(limit.get()).collect())
        }

        fn odd_page(
            &self,
            entry: &IndexEntry,
            kind: RecordKind,
            after: Option<Key>,
            limit: PageLimit,
        ) -> Result<Option<Vec<Versioned>>, PortError> {
            let past = |row: &&Versioned| {
                after
                    .as_ref()
                    .is_none_or(|after| row.record().key() > *after)
            };
            let matching = || -> Result<Vec<Versioned>, PortError> {
                let rows = self.inner.scan(kind)?.into_iter();
                Ok(rows
                    .filter(|row| index_entries(row.record()).contains(entry))
                    .collect())
            };
            match self.fault {
                Fault::PagesReturnAnEarlierBody => {
                    let firsts = self.firsts.lock().unwrap_or_else(PoisonError::into_inner);
                    let first = |row: &Versioned| {
                        let held = firsts.iter().find(|held| held.key() == row.record().key());
                        Versioned::new(held.unwrap_or(row.record()).clone(), row.version())
                    };
                    let rows = matching()?;
                    let page = rows.iter().filter(past).take(limit.get());
                    Ok(Some(page.map(first).collect()))
                }
                Fault::PagesLeaveOutOldIds(old) if old == kind => {
                    let now = self.inner.now()?.as_millis();
                    let recent = |row: &&Versioned| {
                        let bytes = match row.record().key() {
                            Key::Event(id) => id.to_bytes(),
                            Key::Wait(id) => id.to_bytes(),
                            _ => return false,
                        };
                        let millis = bytes[..6]
                            .iter()
                            .fold(0_u64, |millis, byte| millis << 8 | u64::from(*byte));
                        millis.saturating_add(500) >= now
                    };
                    let rows = matching()?;
                    let page = rows.iter().filter(recent).filter(past).take(limit.get());
                    Ok(Some(page.cloned().collect()))
                }
                Fault::PagesPinTheirFirstPage => {
                    let query = format!("{entry:?}");
                    let mut answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
                    if after.is_none() {
                        answers.retain(|(asked, _)| *asked != query);
                        answers.push((query, Box::new(matching()?)));
                        return Ok(None);
                    }
                    let pinned = answers.iter().find(|(asked, _)| *asked == query);
                    let rows = pinned.and_then(|(_, rows)| rows.downcast_ref::<Vec<Versioned>>());
                    Ok(rows.map(|rows| {
                        rows.iter()
                            .filter(past)
                            .take(limit.get())
                            .cloned()
                            .collect()
                    }))
                }
                Fault::FencedMarkLeavesTheReads => {
                    let dead = self.dead.lock().unwrap_or_else(PoisonError::into_inner);
                    let rows = matching()?;
                    let live = |row: &&Versioned| !dead.contains(&row.record().key());
                    let page = rows.iter().filter(live).filter(past).take(limit.get());
                    Ok(Some(page.cloned().collect()))
                }
                _ => Ok(None),
            }
        }

        fn summarized(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            let pending = |event: &super::Event| event.status == EventStatus::Pending;
            let named = |event: &super::Event| match self.fault {
                Fault::SummaryFolds(fold) => {
                    fold.text(event.delivery_id.source().as_str()) == fold.text(source.as_str())
                }
                Fault::SummaryMatchesAKey => {
                    let id = &event.delivery_id;
                    id.source() == source || id.key().as_str() == source.as_str()
                }
                _ => event.delivery_id.source() == source,
            };
            let counted = |event: &super::Event| {
                named(event) && (pending(event) || self.fault == Fault::HandledInTheSummary)
            };
            let events = self.inner.scan(RecordKind::Event)?.into_iter();
            let most = if self.fault == Fault::SummaryReadsAThousand {
                1_000
            } else {
                usize::MAX
            };
            let events: Vec<super::Event> = events
                .filter_map(|row| match row.into_record() {
                    Record::Event(event) if counted(&event) => Some(event),
                    _ => None,
                })
                .take(most)
                .collect();
            let times = self.times.lock().unwrap_or_else(PoisonError::into_inner);
            let attempted = |event: &super::Event| {
                let kept = self.fault == Fault::SummaryKeepsARefusedTime;
                times.get(&Key::Event(event.id)).copied().filter(|_| kept)
            };
            let skipped = |at: &Timestamp| {
                self.fault == Fault::SummarySkipsATimeOfZero && at.as_millis() == 0
            };
            let at = |event: &super::Event| attempted(event).unwrap_or(event.created_at);
            let signed = self.fault == Fault::SummaryComparesSignedTimes;
            let order = |at: &Timestamp| (signed.then(|| at.as_millis().cast_signed()), *at);
            let timed = if self.fault == Fault::SummaryTimesAThousand {
                1_000
            } else {
                usize::MAX
            };
            let times = events.iter().take(timed).map(at).filter(|at| !skipped(at));
            let oldest = times.min_by_key(order);
            let count = if self.fault == Fault::SummaryCountsDeliveryIds {
                let ids: BTreeSet<&DeliveryId> =
                    events.iter().map(|event| &event.delivery_id).collect();
                ids.len()
            } else {
                events.len()
            };
            let summary = PendingSummary::new(count, oldest);
            Ok(summary.expect("a count and a time from one list"))
        }

        /// `remembered` answers `query` from the kept answers, or from `read`, and keeps the answer as the fault
        /// names: every miss, the last miss alone, or every hit.
        fn remembered<T: Clone + Send + 'static>(
            &self,
            query: String,
            empty: fn(&T) -> bool,
            read: impl FnOnce() -> Result<T, PortError>,
        ) -> Result<T, PortError> {
            let mut answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
            let kept = answers
                .iter()
                .find(|(asked, _)| *asked == query)
                .and_then(|(_, answer)| answer.downcast_ref::<T>());
            if let Some(answer) = kept {
                return Ok(answer.clone());
            }
            let answer = read()?;
            let keep = match self.fault {
                Fault::CachesMisses | Fault::CachesLastMiss => empty(&answer),
                Fault::CachesHits => !empty(&answer),
                Fault::DueContinuesFromItsFirstPage
                | Fault::DueContinuationDropsAMovedRecord
                | Fault::DueKeepsItsViewUntilAScan
                | Fault::WithKeepsFirstPagesUntilAScan
                | Fault::StoppedFreezesSourceKeysAtItsStop
                | Fault::StoppedKeepsItsFirstPendingPage
                | Fault::OtherKeepsItsFirstPendingPage => true,
                _ => false,
            };
            if self.fault == Fault::CachesLastMiss {
                answers.clear();
            }
            if keep {
                answers.push((query, Box::new(answer.clone())));
            }
            Ok(answer)
        }

        fn due_rows(&self, index: DueIndex, first: bool) -> Result<Vec<Versioned>, PortError> {
            let kind = index.kind();
            let query = format!("the rows of {index:?}");
            let kept = || self.remembered(query.clone(), Vec::is_empty, || self.inner.scan(kind));
            let pin = || {
                if first {
                    let mut answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
                    answers.retain(|(asked, _)| *asked != query);
                }
                kept()
            };
            match self.fault {
                Fault::DueTakesARefusedPut(_) => {
                    let taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
                    let read = |row: Versioned| match taken.get(&row.record().key()) {
                        Some(body) => Versioned::new(body.clone(), row.version()),
                        None => row,
                    };
                    Ok(self.inner.scan(kind)?.into_iter().map(read).collect())
                }
                Fault::DueKeepsItsViewUntilAScan => kept(),
                Fault::DueContinuesFromItsFirstPage => pin(),
                Fault::DueContinuationDropsAMovedRecord => {
                    let pinned = pin()?;
                    let was: BTreeMap<Key, Option<Timestamp>> = pinned
                        .iter()
                        .map(|row| (row.record().key(), index.time_of(row.record())))
                        .collect();
                    let mut rows = self.inner.scan(kind)?;
                    rows.retain(|row| {
                        let held = was.get(&row.record().key());
                        held.is_none_or(|held| *held == index.time_of(row.record()))
                    });
                    Ok(rows)
                }
                Fault::DueKeepsARecordThatLeft | Fault::DueKeepsAMovedRecordAtItsOldTime => {
                    let firsts = self.firsts.lock().unwrap_or_else(PoisonError::into_inner);
                    let firsts: BTreeMap<Key, &Record> = firsts
                        .iter()
                        .filter(|record| record.kind() == kind)
                        .map(|record| (record.key(), record))
                        .collect();
                    let left = self.fault == Fault::DueKeepsARecordThatLeft;
                    let rows = self.inner.scan(kind)?.into_iter();
                    Ok(rows
                        .map(|row| {
                            let Some(held) = firsts.get(&row.record().key()) else {
                                return row;
                            };
                            let stale = match (index.time_of(held), index.time_of(row.record())) {
                                (Some(_), None) => left,
                                (Some(was), Some(is)) => !left && first && was != is,
                                (None, _) => false,
                            };
                            if stale {
                                Versioned::new((*held).clone(), row.version())
                            } else {
                                row
                            }
                        })
                        .collect())
                }
                _ => self.inner.scan(kind),
            }
        }

        fn own_rows(&self) -> MutexGuard<'_, BTreeMap<Key, Versioned>> {
            self.own.lock().unwrap_or_else(PoisonError::into_inner)
        }

        /// When `bound_commit` returns `None`, `commit` passes the transaction to `first_suite_commit`.
        fn bound_commit(&self, transaction: &Transaction) -> Option<Result<(), CommitError>> {
            let top = self.inner.max_version();
            let conflict = |put: &Put| Some(Err(CommitError::Conflict(put.key())));
            let mut puts = transaction.puts.iter();
            match self.fault {
                Fault::Bound { holds, .. } => {
                    conflict(puts.find(|put| put.expect.next().is_none_or(|next| next > holds))?)
                }
                Fault::LandsOneUnderItsBound => {
                    let reaching = puts.find(|put| put.expect.next() == Some(top))?;
                    let outcome = self.inner.commit(transaction.clone());
                    if outcome.is_ok() {
                        let mut state = self.inner.lock();
                        let row = state.rows.get_mut(&reaching.key());
                        row.expect("the put landed").version = top - 1;
                    }
                    Some(outcome)
                }
                Fault::PastTheBoundAppliesTheRest => {
                    let past = puts.find(|put| put.expect.next().is_none())?;
                    let rest = transaction.puts.iter();
                    let rest = rest.filter(|put| put.expect.next().is_some());
                    let rest = Transaction {
                        guards: Vec::new(),
                        puts: rest.cloned().collect(),
                    };
                    let _ = self.inner.commit(rest);
                    conflict(past)
                }
                Fault::PastTheBoundStoresItsBody => {
                    let past = puts.find(|put| put.expect.next().is_none())?;
                    let row = Versioned::new(past.record.clone(), top);
                    self.inner.lock().rows.insert(past.key(), row);
                    conflict(past)
                }
                _ => None,
            }
        }

        /// `None` indicates that `first_suite_commit` leaves the transaction unhandled. A `Some` outcome returns from
        /// `commit` ahead of its bookkeeping: the `puts`, `firsts`, `left`, `times`, `dead`, `frozen` and `answers`
        /// logs.
        fn first_suite_commit(&self, transaction: &Transaction) -> Option<Result<(), CommitError>> {
            let held = |key: &Key| self.inner.get(key).ok().flatten();
            let (guards, puts) = (&transaction.guards, &transaction.puts);
            let commit = |guards: &[Guard], puts: &[Put]| {
                self.inner.commit(Transaction {
                    guards: guards.to_vec(),
                    puts: puts.to_vec(),
                })
            };
            match self.fault {
                Fault::AbsentLandsOnAHeldKey | Fault::VersionLandsAtAnyVersion => {
                    let absent = self.fault == Fault::AbsentLandsOnAHeldKey;
                    let landing = |put: &Put| {
                        let row =
                            held(&put.key()).filter(|_| absent == (put.expect == Expect::Absent));
                        let mut put = put.clone();
                        put.expect = row.map_or(put.expect, |row| Expect::Version(row.version()));
                        put
                    };
                    let puts: Vec<Put> = puts.iter().map(landing).collect();
                    Some(commit(guards, &puts))
                }
                Fault::FailedCheckAppliesThePuts => {
                    let outcome = commit(guards, puts);
                    let checked = |key: &Key| {
                        let check = |guard: &Guard| matches!(guard, Guard::Check(checked_key, _) if checked_key == key);
                        guards.iter().any(check)
                    };
                    if matches!(&outcome, Err(CommitError::Conflict(key)) if checked(key)) {
                        let _ = commit(&[], puts);
                    }
                    Some(outcome)
                }
                Fault::RefusedPutsScan
                | Fault::PendingTakesARefusedPut
                | Fault::PendingTakesARefusedPutOnEveryHandle => {
                    let outcome = commit(guards, puts);
                    if outcome.is_err() {
                        let mut ghosts = self.ghosts.lock().unwrap_or_else(PoisonError::into_inner);
                        ghosts.extend(puts.iter().map(|put| put.record.clone()));
                    }
                    Some(outcome)
                }
                Fault::ReadsOnlyItsOwnWrites => {
                    let rows = puts.iter().filter_map(|put| {
                        let row = Versioned::new(put.record.clone(), put.expect.next()?);
                        Some((put.key(), row))
                    });
                    let rows: Vec<(Key, Versioned)> = rows.collect();
                    let outcome = commit(guards, puts);
                    if outcome.is_ok() {
                        self.own_rows().extend(rows);
                    }
                    Some(outcome)
                }
                Fault::FenceComparesLow32Bits => {
                    let low = |guard: &Guard| {
                        let Guard::Fence(id, token) = guard else {
                            return guard.clone();
                        };
                        match held(&Key::Task(*id)).map(Versioned::into_record) {
                            Some(Record::Task(task))
                                if (task.fencing_token.get() ^ token.get()) << 32 == 0 =>
                            {
                                Guard::Fence(*id, task.fencing_token)
                            }
                            _ => guard.clone(),
                        }
                    };
                    Some(commit(&guards.iter().map(low).collect::<Vec<_>>(), puts))
                }
                Fault::UnfencedLoweringIsFenced => {
                    let fenced = guards.iter().any(|guard| matches!(guard, Guard::Fence(..)));
                    let lowered = |put: &Put| {
                        let row = held(&put.key())
                            .filter(|row| put.expect == Expect::Version(row.version()))?;
                        let (Record::Task(task), Record::Task(old)) = (&put.record, row.record())
                        else {
                            return None;
                        };
                        (task.fencing_token < old.fencing_token).then_some(task.id)
                    };
                    let task = puts.iter().find_map(lowered).filter(|_| !fenced)?;
                    Some(Err(CommitError::Fenced(task)))
                }
                Fault::LosesAWaitOfTheLargestDeadline => {
                    let largest = Timestamp::from_millis(u64::MAX);
                    let kept = |put: &&Put| !matches!(put.record(), Record::Wait(wait) if wait.deadline == largest);
                    let puts: Vec<Put> = puts.iter().filter(kept).cloned().collect();
                    Some(commit(guards, &puts))
                }
                Fault::OversizedCommitsInTwoParts if transaction.len() > TRANSACTION_BOUND => {
                    let (guard, put) = (guards.len() / 2, puts.len() / 2);
                    let first = commit(&guards[..guard], &puts[..put]);
                    Some(first.and_then(|()| commit(&guards[guard..], &puts[put..])))
                }
                Fault::PutComparesLow32Bits
                | Fault::CheckComparesLow32Bits
                | Fault::CheckPassesTheVersionBefore(_) => {
                    let passing = |key: &Key, expect: Expect| {
                        let (Expect::Version(asked), Some(row)) = (expect, held(key)) else {
                            return expect;
                        };
                        let version = row.version();
                        let passes = if let Fault::CheckPassesTheVersionBefore(kind) = self.fault {
                            row.record().kind() == kind && version > 2 && version - 1 == asked
                        } else {
                            (asked ^ version) << 32 == 0
                        };
                        if passes {
                            Expect::Version(version)
                        } else {
                            expect
                        }
                    };
                    if self.fault == Fault::PutComparesLow32Bits {
                        let put = |put: &Put| Put {
                            record: put.record.clone(),
                            expect: passing(&put.key(), put.expect),
                        };
                        return Some(commit(guards, &puts.iter().map(put).collect::<Vec<_>>()));
                    }
                    let guard = |guard: &Guard| match guard {
                        Guard::Check(key, expect) => {
                            Guard::Check(key.clone(), passing(key, *expect))
                        }
                        Guard::Fence(..) => guard.clone(),
                    };
                    Some(commit(&guards.iter().map(guard).collect::<Vec<_>>(), puts))
                }
                Fault::KeepsADeadlineOfMax | Fault::KeepsADeadlineOfZero => {
                    let max = self.fault == Fault::KeepsADeadlineOfMax;
                    let kept = Some(Timestamp::from_millis(if max { u64::MAX } else { 0 }));
                    let keeping = |put: &Put| {
                        let mut put = put.clone();
                        let old = held(&put.key()).map(Versioned::into_record);
                        if let (Record::Task(task), Some(Record::Task(old))) =
                            (&mut put.record, old)
                            && old.lease_expires_at == kept
                        {
                            task.lease_expires_at = kept;
                        }
                        put
                    };
                    Some(commit(
                        guards,
                        &puts.iter().map(keeping).collect::<Vec<_>>(),
                    ))
                }
                Fault::SettledHeldAsADouble => {
                    let rounding = |put: &Put| {
                        let mut put = put.clone();
                        if let Record::Spend(spend) = &mut put.record {
                            let double = spend.settled.billionths() as f64;
                            spend.settled = crate::records::Cost::from_billionths(double as u64);
                        }
                        put
                    };
                    Some(commit(
                        guards,
                        &puts.iter().map(rounding).collect::<Vec<_>>(),
                    ))
                }
                Fault::DropsTheEvidence(kind) => {
                    let dropping = |put: &Put| {
                        let mut put = put.clone();
                        match &mut put.record {
                            Record::Link(link) if kind == RecordKind::Link => link.evidence.clear(),
                            Record::Claim(claim) if kind == RecordKind::Claim => {
                                claim.evidence.clear();
                            }
                            _ => {}
                        }
                        put
                    };
                    Some(commit(
                        guards,
                        &puts.iter().map(dropping).collect::<Vec<_>>(),
                    ))
                }
                Fault::TaskKeepsItsFirst(kept) => {
                    let keeping = |put: &Put| {
                        let mut put = put.clone();
                        let old = held(&put.key()).map(Versioned::into_record);
                        if let (Record::Task(task), Some(Record::Task(old))) =
                            (&mut put.record, old)
                        {
                            match kept {
                                Kept::State => task.state = old.state,
                                Kept::Exposed => task.exposed = old.exposed,
                                Kept::ReadPrivate => task.read_private = old.read_private,
                                Kept::Woken => task.woken = old.woken,
                            }
                        }
                        put
                    };
                    Some(commit(
                        guards,
                        &puts.iter().map(keeping).collect::<Vec<_>>(),
                    ))
                }
                Fault::ConnectionLoses(lost) => {
                    let losing = |put: &Put| {
                        let mut put = put.clone();
                        if let Record::Connection(connection) = &mut put.record {
                            lost.strip(connection);
                        }
                        put
                    };
                    Some(commit(guards, &puts.iter().map(losing).collect::<Vec<_>>()))
                }
                Fault::DisputedClaimKeptAsVerified => {
                    let keeping = |put: &Put| {
                        let mut put = put.clone();
                        if let Record::Claim(claim) = &mut put.record
                            && claim.state == ClaimState::Disputed
                        {
                            claim.state = ClaimState::Verified;
                        }
                        put
                    };
                    Some(commit(
                        guards,
                        &puts.iter().map(keeping).collect::<Vec<_>>(),
                    ))
                }
                Fault::TaskKeepsItsFactsBesideItsState => {
                    let keeping = |put: &Put| {
                        let mut put = put.clone();
                        let old = held(&put.key()).map(Versioned::into_record);
                        if let (Record::Task(task), Some(Record::Task(old))) =
                            (&mut put.record, old)
                            && task.state == old.state
                        {
                            (task.exposed, task.read_private) = (old.exposed, old.read_private);
                        }
                        put
                    };
                    Some(commit(
                        guards,
                        &puts.iter().map(keeping).collect::<Vec<_>>(),
                    ))
                }
                Fault::TaskKeepsItsBitBesideItsState => {
                    let keeping = |put: &Put| {
                        let mut put = put.clone();
                        let old = held(&put.key()).map(Versioned::into_record);
                        if let (Record::Task(task), Some(Record::Task(old))) =
                            (&mut put.record, old)
                            && task.state == old.state
                        {
                            task.woken = old.woken;
                        }
                        put
                    };
                    Some(commit(
                        guards,
                        &puts.iter().map(keeping).collect::<Vec<_>>(),
                    ))
                }
                Fault::TaskWritesItsBitAloneOnce => {
                    let mut flipped = self.flipped.lock().unwrap_or_else(PoisonError::into_inner);
                    let mut first = Vec::new();
                    let mut keeping = |put: &Put| {
                        let mut put = put.clone();
                        let key = put.key();
                        let old = held(&key).map(Versioned::into_record);
                        if let (Record::Task(task), Some(Record::Task(old))) =
                            (&mut put.record, old)
                            && (task.state, task.exposed, task.read_private)
                                == (old.state, old.exposed, old.read_private)
                            && task.woken != old.woken
                        {
                            if flipped.contains(&key) {
                                task.woken = old.woken;
                            } else {
                                first.push(key);
                            }
                        }
                        put
                    };
                    let kept = puts.iter().map(&mut keeping).collect::<Vec<_>>();
                    let outcome = commit(guards, &kept);
                    if outcome.is_ok() {
                        flipped.extend(first);
                    }
                    Some(outcome)
                }
                Fault::KeepsTheLow63BitsOf(wide) => {
                    let low = |millis: u64| millis & (u64::MAX >> 1);
                    let cut = |at: Timestamp| Timestamp::from_millis(low(at.as_millis()));
                    let cutting = |put: &Put| {
                        let mut put = put.clone();
                        match (&mut put.record, wide) {
                            (Record::Scope(scope), Wide::PausedAt) => {
                                scope.paused_at = scope.paused_at.map(cut);
                            }
                            (Record::SourceCursor(cursor), Wide::FailedAt) => {
                                cursor.last_failure = cursor.last_failure.take().map(|failure| {
                                    IntakeFailure::new(cut(failure.at()), failure.reason().clone())
                                });
                            }
                            (Record::SourceCursor(cursor), Wide::PendingAfterMs) => {
                                cursor.pending_after_ms = low(cursor.pending_after_ms);
                            }
                            (Record::SourceCursor(cursor), Wide::PendingAlertAt) => {
                                cursor.pending_alert_at = cursor.pending_alert_at.map(cut);
                            }
                            _ => {}
                        }
                        put
                    };
                    Some(commit(
                        guards,
                        &puts.iter().map(cutting).collect::<Vec<_>>(),
                    ))
                }
                Fault::TradesTheStepTimes => {
                    let trading = |put: &Put| {
                        let mut put = put.clone();
                        if let Record::TraceEntry(entry) = &mut put.record {
                            std::mem::swap(&mut entry.started_at, &mut entry.ended_at);
                        }
                        put
                    };
                    Some(commit(
                        guards,
                        &puts.iter().map(trading).collect::<Vec<_>>(),
                    ))
                }
                Fault::KeepsItsStored(stood) => {
                    let keeping = |put: &Put| {
                        let mut put = put.clone();
                        let old = held(&put.key()).map(Versioned::into_record);
                        match (&mut put.record, old, stood) {
                            (Record::Scope(scope), Some(Record::Scope(old)), Stood::PausedAt) => {
                                scope.paused_at = old.paused_at;
                            }
                            (
                                Record::SourceCursor(cursor),
                                Some(Record::SourceCursor(old)),
                                Stood::PendingAfterMs,
                            ) => cursor.pending_after_ms = old.pending_after_ms,
                            (
                                Record::SourceCursor(cursor),
                                Some(Record::SourceCursor(old)),
                                Stood::PendingAlertAt,
                            ) => cursor.pending_alert_at = old.pending_alert_at,
                            _ => {}
                        }
                        put
                    };
                    Some(commit(
                        guards,
                        &puts.iter().map(keeping).collect::<Vec<_>>(),
                    ))
                }
                Fault::ScanInCommitOrder(kind) => {
                    let outcome = commit(guards, puts);
                    if outcome.is_ok() {
                        let mut inserted =
                            self.inserted.lock().unwrap_or_else(PoisonError::into_inner);
                        let order = inserted.len();
                        let rows = puts.iter().filter(|put| put.record.kind() == kind);
                        for put in rows {
                            inserted.entry(put.key()).or_insert(order);
                        }
                    }
                    Some(outcome)
                }
                _ => None,
            }
        }
    }

    impl RecordStore for Faulty<'_> {
        fn max_version(&self) -> u64 {
            match self.fault {
                Fault::Bound { states, .. } => states,
                _ => self.inner.max_version(),
            }
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            let now = self.inner.now()?;
            if !matches!(self.fault, Fault::LaggingClock | Fault::LaggingStoppedClock) {
                return Ok(now);
            }
            Ok(Timestamp::from_millis(now.as_millis().saturating_sub(1)))
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            let row = self.inner.get(key)?;
            if self.fault == Fault::GetChangesTheBodyOfAKey && self.stray.as_ref() == Some(key) {
                return Ok(row.map(|row| Versioned::new(touched(row.record()), row.version())));
            }
            match (self.fault, key) {
                (Fault::MintedTaskHoldsARow, Key::Task(id)) if row.is_none() => {
                    let mut task = Mint::new(Timestamp::from_millis(0), 0).task();
                    task.id = *id;
                    Ok(Some(Versioned::new(Record::Task(task), 1)))
                }
                (Fault::NotesReadAsAbsent, Key::Note(_)) => Ok(None),
                (Fault::GetHidesAKey, _) if self.stray.as_ref() == Some(key) => Ok(None),
                (Fault::ReadsOnlyItsOwnWrites, _) => Ok(self.own_rows().get(key).cloned()),
                _ => Ok(row),
            }
        }

        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            if matches!(
                self.fault,
                Fault::DueKeepsItsViewUntilAScan | Fault::WithKeepsFirstPagesUntilAScan
            ) {
                self.answers
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clear();
            }
            if self.fault == Fault::SourceKeepsRowsUntilAScan && kind == RecordKind::SourceCursor {
                self.sources
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clear();
            }
            let mut rows = self.inner.scan(kind)?;
            if let Fault::StoppedScanLeavesOutASubject {
                after_a_live_commit,
            } = self.fault
                && kind == RecordKind::Subject
                && !rows.is_empty()
            {
                let mut first = self
                    .first_subject_count
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let first = *first.get_or_insert(rows.len());
                if !after_a_live_commit || rows.len() > first {
                    rows.remove(0);
                }
            }
            if self.fault == Fault::SubjectScanOrdersByDraw {
                rows.sort_by_key(|row| match row.record().key() {
                    Key::Subject(id) => u128::from_be_bytes(id.to_bytes()) << 48,
                    _ => 0,
                });
            }
            if self.fault == Fault::RefusedPutsScan {
                let ghosts = self.ghosts.lock().unwrap_or_else(PoisonError::into_inner);
                let ghosts = ghosts.iter().filter(|record| record.kind() == kind);
                let ghosts = ghosts.map(|record| (record.key(), Versioned::new(record.clone(), 1)));
                let mut merged: BTreeMap<Key, Versioned> = ghosts.collect();
                merged.extend(rows.into_iter().map(|row| (row.record().key(), row)));
                rows = merged.into_values().collect();
            }
            if self.fault == Fault::CursorScanIgnoresCase {
                rows.sort_by_key(|row| match row.record().key() {
                    Key::SourceCursor(source) => source.as_str().to_lowercase(),
                    _ => String::new(),
                });
            }
            if self.fault == Fault::ReadsOnlyItsOwnWrites {
                let own = self.own_rows();
                let own = own.values().filter(|row| row.record().kind() == kind);
                rows = own.cloned().collect();
            }
            if self.fault == Fault::ScanInCommitOrder(kind) {
                let inserted = self.inserted.lock().unwrap_or_else(PoisonError::into_inner);
                let order = |row: &Versioned| inserted.get(&row.record().key()).copied();
                rows.sort_by_key(|row| order(row).unwrap_or(usize::MAX));
            }
            if self.fault == Fault::ScanStopsAtAThousand {
                rows.truncate(1_000);
            }
            Ok(rows)
        }

        fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            let entry = IndexEntry::Delivery(delivery.clone());
            if let Some(rows) = self.kept(&entry) {
                return Ok(rows.into_iter().next());
            }
            match self.fault {
                Fault::GreatestKeyOfADelivery => {
                    Ok(self.matching_events(&entry)?.into_iter().next_back())
                }
                Fault::LatestPutOfADelivery => {
                    let rows = self.matching_events(&entry)?;
                    let puts = self.puts.lock().unwrap_or_else(PoisonError::into_inner);
                    let order =
                        |row: &Versioned| puts.iter().rposition(|key| *key == row.record().key());
                    Ok(rows.into_iter().max_by_key(order))
                }
                Fault::LatestInsertOfADelivery => {
                    let rows = self.matching_events(&entry)?;
                    let puts = self.puts.lock().unwrap_or_else(PoisonError::into_inner);
                    let order =
                        |row: &Versioned| puts.iter().position(|key| *key == row.record().key());
                    Ok(rows.into_iter().max_by_key(order))
                }
                Fault::DeliveryFolds(fold) => {
                    let wanted = fold.id(delivery);
                    let mut rows = self.inner.scan(RecordKind::Event)?.into_iter();
                    Ok(rows.find(|row| match row.record() {
                        Record::Event(event) => fold.id(&event.delivery_id) == wanted,
                        _ => false,
                    }))
                }
                Fault::DeliveryMatchesAKeyPrefix => {
                    let mut rows = self.inner.scan(RecordKind::Event)?.into_iter();
                    Ok(rows.find(|row| match row.record() {
                        Record::Event(event) => {
                            let (held, asked) = (&event.delivery_id, delivery);
                            held.source() == asked.source()
                                && held.key().as_str().starts_with(asked.key().as_str())
                        }
                        _ => false,
                    }))
                }
                Fault::DeliveryMissesATaskBoundEvent => {
                    let found = self.inner.event_by_delivery(delivery)?;
                    Ok(found.filter(|row| match row.record() {
                        Record::Event(event) => event.task.is_none(),
                        _ => true,
                    }))
                }
                Fault::DeliveryForgetsAMovedKey => {
                    let left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
                    if left.contains(delivery) {
                        return Ok(None);
                    }
                    self.inner.event_by_delivery(delivery)
                }
                Fault::OldestOfADelivery => {
                    let rows = self.matching_events(&entry)?.into_iter();
                    Ok(rows.min_by_key(|row| match row.record() {
                        Record::Event(event) => event.created_at,
                        _ => Timestamp::from_millis(u64::MAX),
                    }))
                }
                _ if self.caches() => {
                    let query = format!("delivery {delivery:?}");
                    self.remembered(query, Option::is_none, || {
                        self.inner.event_by_delivery(delivery)
                    })
                }
                _ => self.inner.event_by_delivery(delivery),
            }
        }

        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            if let Some(rows) = self.kept(&IndexEntry::PendingSource(source.clone())) {
                let times = rows.iter().filter_map(|row| match row.record() {
                    Record::Event(event) => Some(event.created_at),
                    _ => None,
                });
                let summary = PendingSummary::new(rows.len(), times.min());
                return Ok(summary.expect("a count and a time from one list"));
            }
            if self.caches() {
                let query = format!("summary {source:?}");
                let empty = |summary: &PendingSummary| summary.count() == 0;
                return self.remembered(query, empty, || self.inner.pending_event_summary(source));
            }
            match self.fault {
                Fault::HandledInTheSummary
                | Fault::SummaryFolds(_)
                | Fault::SummaryMatchesAKey
                | Fault::SummaryCountsDeliveryIds
                | Fault::SummarySkipsATimeOfZero
                | Fault::SummaryReadsAThousand
                | Fault::SummaryTimesAThousand
                | Fault::SummaryComparesSignedTimes
                | Fault::SummaryKeepsARefusedTime => self.summarized(source),
                _ => self.inner.pending_event_summary(source),
            }
        }

        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            if let Some(page) = self.stray_page(RecordKind::Event, limit)? {
                return Ok(page);
            }
            let entry = IndexEntry::PendingCorrelation(correlation);
            if let Some(page) = self.kept_page(&entry, after.map(Key::Event), limit) {
                return Ok(page);
            }
            let odd = self.odd_page(&entry, RecordKind::Event, after.map(Key::Event), limit)?;
            if let Some(page) = odd {
                return Ok(page);
            }
            if self.caches() {
                let query = format!("correlation {correlation:?} {after:?} {limit:?}");
                return self.remembered(query, Vec::is_empty, || {
                    self.inner
                        .pending_events_by_correlation(correlation, after, limit)
                });
            }
            if matches!(
                self.fault,
                Fault::CorrelationReadsABoundTask
                    | Fault::CorrelationReadsAnEventOfItsId
                    | Fault::CorrelationKeepsAClaimedHandledEvent
            ) {
                let wanted = correlation.to_bytes();
                let bound = |event: &super::Event| {
                    let other = match self.fault {
                        Fault::CorrelationReadsABoundTask => event.task.map(TaskId::to_bytes),
                        Fault::CorrelationReadsAnEventOfItsId => Some(event.id.to_bytes()),
                        _ => None,
                    };
                    event.correlation_id == Some(correlation) || other == Some(wanted)
                };
                let keeps = self.fault == Fault::CorrelationKeepsAClaimedHandledEvent;
                let live = |event: &super::Event| {
                    event.status == EventStatus::Pending || (keeps && event.task.is_some())
                };
                let rows = self.inner.scan(RecordKind::Event)?.into_iter();
                let rows = rows.filter(|row| match row.record() {
                    Record::Event(event) => {
                        live(event) && bound(event) && after.is_none_or(|after| event.id > after)
                    }
                    _ => false,
                });
                return Ok(rows.take(limit.get()).collect());
            }
            if self.fault == Fault::PagesLimitBeforeState {
                let entry = IndexEntry::PendingCorrelation(correlation);
                let rows = self.inner.scan(RecordKind::Event)?.into_iter();
                let rows = rows.filter(|row| match row.record() {
                    Record::Event(event) => {
                        event.correlation_id == Some(correlation)
                            && after.is_none_or(|after| event.id > after)
                    }
                    _ => false,
                });
                let rows = rows.take(limit.get());
                return Ok(rows
                    .filter(|row| index_entries(row.record()).contains(&entry))
                    .collect());
            }
            let after = after.filter(|_| !self.ignores_after(limit));
            if self.fault == Fault::CorrelationHalvesAPageUnderTheLargestLimit
                && limit != PageLimit::MAX
            {
                let rows = self
                    .inner
                    .pending_events_by_correlation(correlation, after, limit)?;
                return Ok(rows.into_iter().take(PAGE_BOUND / 2).collect());
            }
            self.inner
                .pending_events_by_correlation(correlation, after, limit)
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            if let Some(page) = self.stray_page(RecordKind::Wait, limit)? {
                return Ok(page);
            }
            let entry = IndexEntry::OpenWaitTask(task);
            if let Some(page) = self.kept_page(&entry, after.map(Key::Wait), limit) {
                return Ok(page);
            }
            let odd = self.odd_page(&entry, RecordKind::Wait, after.map(Key::Wait), limit)?;
            if let Some(page) = odd {
                return Ok(page);
            }
            if self.caches() {
                let query = format!("task {task:?} {after:?} {limit:?}");
                return self.remembered(query, Vec::is_empty, || {
                    self.inner.open_waits_of_task(task, after, limit)
                });
            }
            if matches!(
                self.fault,
                Fault::OpenWaitsReadAWaitOfItsId | Fault::OpenWaitsForgetATimedOutWait
            ) {
                let dead = self.dead.lock().unwrap_or_else(PoisonError::into_inner);
                let of_id = self.fault == Fault::OpenWaitsReadAWaitOfItsId;
                let rows = self.inner.scan(RecordKind::Wait)?.into_iter();
                let rows = rows.filter(|row| match row.record() {
                    Record::Wait(wait) => {
                        let named = wait.task == task
                            || (of_id && wait.correlation_id.to_bytes() == task.to_bytes());
                        named
                            && wait.state == WaitState::Open
                            && !dead.contains(&row.record().key())
                            && after.is_none_or(|after| wait.correlation_id > after)
                    }
                    _ => false,
                });
                return Ok(rows.take(limit.get()).collect());
            }
            if !matches!(
                self.fault,
                Fault::OpenWaitsIgnoreState | Fault::PagesLimitBeforeState
            ) {
                let after = after.filter(|_| !self.ignores_after(limit));
                return self.inner.open_waits_of_task(task, after, limit);
            }
            let rows = self.inner.scan(RecordKind::Wait)?.into_iter();
            let rows = rows.filter(|row| match row.record() {
                Record::Wait(wait) => {
                    wait.task == task && after.is_none_or(|after| wait.correlation_id > after)
                }
                _ => false,
            });
            let rows = rows.take(limit.get());
            let open = |row: &Versioned| {
                self.fault == Fault::OpenWaitsIgnoreState
                    || index_entries(row.record()).contains(&IndexEntry::OpenWaitTask(task))
            };
            Ok(rows.filter(open).collect())
        }

        fn records_with(
            &self,
            entry: &IndexEntry,
            after: Option<&Key>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            let landed = matches!(
                entry,
                IndexEntry::Delivery(_)
                    | IndexEntry::PendingSource(_)
                    | IndexEntry::PendingCorrelation(_)
                    | IndexEntry::OpenWaitTask(_)
            );
            match (self.fault, after) {
                (Fault::WithEndsPastAnUnstoredKey, Some(key))
                    if matches!(entry, IndexEntry::PendingSource(_))
                        && self.inner.get(key)?.is_none() =>
                {
                    return Ok(Vec::new());
                }
                (Fault::WithEndsPastALeftEvent, Some(key))
                    if matches!(entry, IndexEntry::PendingSource(_))
                        && matches!(
                            self.inner.get(key)?.map(Versioned::into_record),
                            Some(Record::Event(event)) if event.status != EventStatus::Pending
                        ) =>
                {
                    return Ok(Vec::new());
                }
                (Fault::WithHalvesAPendingPageUnderTheLargestLimit, _)
                    if matches!(entry, IndexEntry::PendingSource(_)) && limit != PageLimit::MAX =>
                {
                    let rows = self.inner.records_with(entry, after, limit)?;
                    return Ok(rows.into_iter().take(PAGE_BOUND / 2).collect());
                }
                (Fault::StoppedLosesTheNewReads, _) if *entry != IndexEntry::Source => {
                    return Ok(Vec::new());
                }
                (
                    Fault::SourceKeepsRowsUntilAScan
                    | Fault::SourceKeepsARowWhoseFailureAloneChanged
                    | Fault::StoppedKeepsSourceBodies,
                    _,
                ) if *entry == IndexEntry::Source => {
                    let rows = self.inner.records_with(entry, after, limit)?;
                    let mut kept = self.sources.lock().unwrap_or_else(PoisonError::into_inner);
                    let held = |row: Versioned| {
                        let key = row.record().key();
                        let same = |old: &Versioned| match (old.record(), row.record()) {
                            (Record::SourceCursor(old), Record::SourceCursor(new)) => {
                                (old.position, old.checked_at) == (new.position, new.checked_at)
                            }
                            _ => false,
                        };
                        let keep = match self.fault {
                            Fault::SourceKeepsARowWhoseFailureAloneChanged => {
                                kept.get(&key).is_some_and(same)
                            }
                            _ => kept.contains_key(&key),
                        };
                        if !keep {
                            kept.insert(key.clone(), row);
                        }
                        kept[&key].clone()
                    };
                    return Ok(rows.into_iter().map(held).collect());
                }
                (Fault::SourceLosesAChangeOfOnly(lone), _) if *entry == IndexEntry::Source => {
                    let rows = self.inner.records_with(entry, after, limit)?;
                    let mut kept = self.sources.lock().unwrap_or_else(PoisonError::into_inner);
                    let held = |row: Versioned| {
                        let key = row.record().key();
                        let lost = |old: &Versioned| lone.alone_changed(old.record(), row.record());
                        if !kept.get(&key).is_some_and(lost) {
                            kept.insert(key.clone(), row);
                        }
                        kept[&key].clone()
                    };
                    return Ok(rows.into_iter().map(held).collect());
                }
                (Fault::SourceHalvesAPageUnderTheLargestLimit, _)
                    if *entry == IndexEntry::Source && limit != PageLimit::MAX =>
                {
                    let rows = self.inner.records_with(entry, after, limit)?;
                    return Ok(rows.into_iter().take(PAGE_BOUND / 2).collect());
                }
                (Fault::StoppedReadsAPositionOnceItsPeerHas, _) if *entry == IndexEntry::Source => {
                    let rows = self.inner.records_with(entry, after, limit)?;
                    let Some(peer) = self.peer else {
                        let mut kept = self.sources.lock().unwrap_or_else(PoisonError::into_inner);
                        kept.extend(rows.iter().map(|row| (row.record().key(), row.clone())));
                        return Ok(rows);
                    };
                    let kept = peer.sources.lock().unwrap_or_else(PoisonError::into_inner);
                    let read = |row: Versioned| {
                        let behind = |old: &&Versioned| {
                            Lone::Position.alone_changed(old.record(), row.record())
                        };
                        let old = kept.get(&row.record().key()).filter(behind).cloned();
                        old.unwrap_or(row)
                    };
                    return Ok(rows.into_iter().map(read).collect());
                }
                (Fault::StoppedEndsSourceAtItsFirstPage, Some(_))
                    if *entry == IndexEntry::Source =>
                {
                    return Ok(Vec::new());
                }
                (Fault::StoppedEndsSourceAtTheLargestLimit, Some(_))
                    if *entry == IndexEntry::Source && limit == PageLimit::MAX =>
                {
                    return Ok(Vec::new());
                }
                (Fault::StoppedFreezesSourceKeysAtItsStop, _) if *entry == IndexEntry::Source => {
                    assert!(
                        *self.stopped.lock().unwrap_or_else(PoisonError::into_inner),
                        "the stopped reader has observed a refusal"
                    );
                    let query = format!("Source keys after {after:?} at {}", limit.get());
                    let keys = self.remembered(query, Vec::is_empty, || {
                        let rows = self.inner.records_with(entry, after, limit)?;
                        Ok(rows
                            .iter()
                            .map(|row| row.record().key())
                            .collect::<Vec<Key>>())
                    })?;
                    let mut rows = Vec::new();
                    for key in keys {
                        rows.extend(self.inner.get(&key)?);
                    }
                    return Ok(rows);
                }
                (Fault::WithKeepsFirstPagesUntilAScan, None) => {
                    let query = format!("first page of {entry:?} at {}", limit.get());
                    let read = || self.inner.records_with(entry, None, limit);
                    return self.remembered(query, Vec::is_empty, read);
                }
                (Fault::WithDropsLandedEntries, _) if landed => return Ok(Vec::new()),
                (Fault::SourceIgnoresTheCursor, _) if *entry == IndexEntry::Source => {
                    return self.inner.records_with(entry, None, limit);
                }
                (Fault::SourceRequiresAStoredBound, Some(key @ Key::SourceCursor(_)))
                    if *entry == IndexEntry::Source && self.inner.get(key)?.is_none() =>
                {
                    return Ok(Vec::new());
                }
                (Fault::SourceDropsAFailedCursor, _) if *entry == IndexEntry::Source => {
                    let rows = self.inner.records_with(entry, after, limit)?.into_iter();
                    let sound = |row: &Versioned| !matches!(row.record(), Record::SourceCursor(cursor) if cursor.last_failure.is_some());
                    return Ok(rows.filter(sound).collect());
                }
                (Fault::WithLeavesOutAKey | Fault::WithReturnsAnotherVersionOfAKey, _) => {
                    let rows = self.inner.records_with(entry, after, limit)?.into_iter();
                    let aimed = |row: &Versioned| {
                        let key = row.record().key();
                        self.stray.as_ref().is_some_and(|stray| key == *stray)
                    };
                    if self.fault == Fault::WithLeavesOutAKey {
                        return Ok(rows.filter(|row| !aimed(row)).collect());
                    }
                    let later = |row: Versioned| {
                        let gain = u64::from(aimed(&row));
                        Versioned::new(row.record().clone(), row.version() + gain)
                    };
                    return Ok(rows.map(later).collect());
                }
                (Fault::WithKeepsItsFirstPage | Fault::WithHidesARowBesideALeave, None)
                    if !landed =>
                {
                    return self.first_page(entry, limit);
                }
                (Fault::WithCapsATimeEntryAtOnePage, _)
                    if matches!(
                        entry,
                        IndexEntry::ClaimableFrom(_)
                            | IndexEntry::OpenWaitDeadline(_)
                            | IndexEntry::AtRestartBound(_)
                    ) =>
                {
                    let rows = self.inner.records_with(entry, None, PageLimit::MAX)?;
                    let past = |row: &Versioned| after.is_none_or(|key| row.record().key() > *key);
                    let rows = rows.into_iter().filter(past);
                    return Ok(rows.take(limit.get()).collect());
                }
                (Fault::WithReadsPastALaterKindCursor, Some(after))
                    if after.kind() > entry.kind() =>
                {
                    return self.inner.records_with(entry, None, limit);
                }
                (Fault::WithComparesKeyBytes, Some(after)) if after.kind() != entry.kind() => {
                    let rows = self.inner.scan(entry.kind())?.into_iter();
                    let past = |row: &Versioned| row.record().key().to_bytes() > after.to_bytes();
                    let held = |row: &Versioned| index_entries(row.record()).contains(entry);
                    return Ok(rows.filter(past).filter(held).take(limit.get()).collect());
                }
                _ => {}
            }
            if !matches!(
                self.fault,
                Fault::WithReadsResultOfAClaimedClaim
                    | Fault::WithReadsThroughATime
                    | Fault::WithTakesATaskOneGrantBelowTheBound
                    | Fault::WithKeepsAStaleEntry
                    | Fault::WithKeepsARefusedEntry
                    | Fault::WithDropsAMovedOperation
                    | Fault::ChildOfLeavesOutALeasedRunningChild
                    | Fault::ChildOfHoldsTheParent
            ) {
                return self.inner.records_with(entry, after, limit);
            }
            let stale = self.stale.lock().unwrap_or_else(PoisonError::into_inner);
            let refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
            let held = |row: &Versioned| {
                let record = row.record();
                let holds = index_entries(record).contains(entry);
                match (self.fault, entry, record) {
                    (
                        Fault::WithReadsResultOfAClaimedClaim,
                        IndexEntry::ResultOf(subject),
                        Record::Claim(claim),
                    ) => claim.subject == *subject,
                    (Fault::WithReadsThroughATime, IndexEntry::ClaimableFrom(at), _) => {
                        DueIndex::ClaimableFrom
                            .time_of(record)
                            .is_some_and(|time| time <= *at)
                    }
                    (Fault::WithReadsThroughATime, IndexEntry::OpenWaitDeadline(at), _) => {
                        DueIndex::OpenWaitDeadline
                            .time_of(record)
                            .is_some_and(|time| time <= *at)
                    }
                    (Fault::WithReadsThroughATime, IndexEntry::AtRestartBound(at), _) => {
                        DueIndex::AtRestartBound
                            .time_of(record)
                            .is_some_and(|time| time <= *at)
                    }
                    (
                        Fault::WithTakesATaskOneGrantBelowTheBound,
                        IndexEntry::AtRestartBound(at),
                        Record::Task(task),
                    ) => {
                        let claimable = DueIndex::ClaimableFrom.time_of(record) == Some(*at);
                        let below = crate::verbs::RESTART_BOUND.checked_sub(1);
                        holds || (claimable && below == Some(task.grants_since_step))
                    }
                    (Fault::WithKeepsAStaleEntry, _, _) => stale
                        .get(&record.key())
                        .map_or(holds, |entries| entries.contains(entry)),
                    (Fault::WithDropsAMovedOperation, IndexEntry::OperationTask(_), _) => {
                        let first = stale.get(&record.key());
                        holds && first.is_none_or(|entries| entries.contains(entry))
                    }
                    (
                        Fault::ChildOfLeavesOutALeasedRunningChild,
                        IndexEntry::ChildOf(_),
                        Record::Task(task),
                    ) => {
                        holds && !(task.state == TaskState::Running && task.lease_holder.is_some())
                    }
                    (
                        Fault::ChildOfHoldsTheParent,
                        IndexEntry::ChildOf(parent),
                        Record::Task(task),
                    ) => holds || task.id == *parent,
                    (Fault::WithKeepsARefusedEntry, _, _) if !landed => {
                        let kept = |(key, entries): &(Key, Vec<IndexEntry>)| {
                            *key == record.key() && entries.contains(entry)
                        };
                        holds || refused.iter().any(kept)
                    }
                    _ => holds,
                }
            };
            let rows = self.inner.scan(entry.kind())?.into_iter();
            let rows = rows.filter(|row| after.is_none_or(|after| row.record().key() > *after));
            Ok(rows.filter(held).take(limit.get()).collect())
        }

        fn pending_of(
            &self,
            source: &SourceId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<PendingEvent>, PortError> {
            match self.fault {
                Fault::StoppedKeepsItsFirstPendingPage | Fault::OtherKeepsItsFirstPendingPage => {
                    let query = format!("pending_of {source:?} {after:?} {}", limit.get());
                    let read = || self.inner.pending_of(source, after, limit);
                    self.remembered(query, Vec::is_empty, read)
                }
                Fault::PendingKeepsItsFirstFields => {
                    let page = self.inner.pending_of(source, after, limit)?;
                    let mut first = self
                        .first_rows
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    let kept = page
                        .into_iter()
                        .map(|row| *first.entry(row.id).or_insert(row));
                    Ok(kept.collect())
                }
                Fault::PendingSortsDownward
                | Fault::PendingKeepsTheCursorRow
                | Fault::PendingPassesTheLimit
                | Fault::PendingLosesTheTask
                | Fault::PendingLosesTheCorrelation
                | Fault::PendingRepeatsTheFirstCorrelation
                | Fault::PendingTakesTheFirstCompartment
                | Fault::PendingKeepsEveryStatusPastACursor
                | Fault::PendingKeepsEveryStatusPastACursorAtTheLargestLimit
                | Fault::PendingRepeatsItsFirstRow
                | Fault::PendingKeepsEveryStatusOnAFirstPage
                | Fault::PendingAddsAnotherSource
                | Fault::PendingFoldsTheSourceCase
                | Fault::PendingLosesATaskWithNoCorrelation
                | Fault::PendingMatchesASourcePrefix
                | Fault::PendingKeepsItsFirstSource
                | Fault::PendingTakesARefusedPut
                | Fault::PendingTakesARefusedPutOnEveryHandle => {
                    self.wrong_pending_rows(source, after, limit)
                }
                _ => Defaulted::new(self).pending_of(source, after, limit),
            }
        }

        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            let kind = index.kind();
            match self.fault {
                Fault::StoppedLosesTheDueRead => return Ok(Vec::new()),
                Fault::DueFirstPageLeavesOutItsLeastRow if after.is_none() => {
                    let page = self.inner.records_due(index, through, after, limit)?;
                    return Ok(page.into_iter().skip(1).collect());
                }
                Fault::StoppedRefusesTheDueRead => {
                    return Err(PortError::new(PortErrorKind::Unavailable, "stopped"));
                }
                Fault::StoppedReadsThroughAsExclusive => {
                    let Some(before) = through.as_millis().checked_sub(1) else {
                        return Ok(Vec::new());
                    };
                    let before = Timestamp::from_millis(before);
                    return self.inner.records_due(index, before, after, limit);
                }
                Fault::StoppedReadsOnlyThrough(only) if only == index => {
                    if after.is_some_and(|(at, _)| *at > through) {
                        return Ok(Vec::new());
                    }
                    let entry = super::due_entry(index, through);
                    let after = after.filter(|(at, _)| *at == through).map(|(_, key)| key);
                    return self.inner.records_with(&entry, after, limit);
                }
                Fault::DueNeedsAStoredPair => {
                    if let Some((at, key)) = after
                        && key.kind() == kind
                        && self
                            .inner
                            .get(key)?
                            .and_then(|row| index.time_of(row.record()))
                            != Some(*at)
                    {
                        return Ok(Vec::new());
                    }
                }
                _ => {}
            }
            if !matches!(
                self.fault,
                Fault::DueOrdersByKey
                    | Fault::DueReadsTheClock
                    | Fault::DueRepeatsTheCursorRow
                    | Fault::DueClaimableAtTheExpiry
                    | Fault::DueComparesKeyBytesAcrossKinds
                    | Fault::DueKeepsARecordThatLeft
                    | Fault::DueKeepsAMovedRecordAtItsOldTime
                    | Fault::DueContinuesFromItsFirstPage
                    | Fault::DueContinuationDropsAMovedRecord
                    | Fault::DueKeepsItsViewUntilAScan
                    | Fault::DueTakesARefusedPut(_)
                    | Fault::DueLeavesOutTasksCreatedPastThrough
            ) {
                return self.inner.records_due(index, through, after, limit);
            }
            let rows = self.due_rows(index, after.is_none())?;
            let through = if self.fault == Fault::DueReadsTheClock {
                through.min(self.inner.now()?)
            } else {
                through
            };
            let time = |record: &Record| match record {
                Record::Task(task)
                    if self.fault == Fault::DueClaimableAtTheExpiry
                        && matches!(task.state, TaskState::Pending | TaskState::Running) =>
                {
                    Some(task.lease_expires_at.unwrap_or(task.created_at))
                }
                _ => index.time_of(record),
            };
            let repeats = self.fault == Fault::DueRepeatsTheCursorRow;
            let bytes = self.fault == Fault::DueComparesKeyBytesAcrossKinds;
            let created_past = |row: &Versioned| {
                self.fault == Fault::DueLeavesOutTasksCreatedPastThrough
                    && matches!(row.record(), Record::Task(task) if task.created_at > through)
            };
            let past = |pair: &(Timestamp, Key)| {
                after.is_none_or(|after| {
                    if bytes && after.1.kind() != kind {
                        (pair.0, pair.1.to_bytes()) > (after.0, after.1.to_bytes())
                    } else {
                        pair > after || (repeats && pair == after)
                    }
                })
            };
            let mut rows: Vec<((Timestamp, Key), Versioned)> = rows
                .into_iter()
                .filter_map(|row| Some(((time(row.record())?, row.record().key()), row)))
                .filter(|((at, _), _)| *at <= through)
                .filter(|(_, row)| !created_past(row))
                .filter(|(pair, _)| past(pair))
                .collect();
            if self.fault != Fault::DueOrdersByKey {
                rows.sort_by(|(one, _), (two, _)| one.cmp(two));
            }
            Ok(rows
                .into_iter()
                .take(limit.get())
                .map(|(_, row)| row)
                .collect())
        }

        fn task_row(&self, task: TaskId) -> Result<Option<TaskRow>, PortError> {
            let row = Defaulted::new(self).task_row(task)?;
            Ok(row.filter(|_| !matches!(self.fault, Fault::TaskRowLosesTheRow)))
        }

        fn due_tasks(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Result<Vec<(Timestamp, TaskRow)>, PortError> {
            let (most, late) = (PageLimit::MAX, Timestamp::from_millis(u64::MAX));
            let (through, limit) = match self.fault {
                Fault::DueTasksPassesItsLimit => (through, most),
                Fault::DueTasksPassesItsTime => (late, limit),
                _ => (through, limit),
            };
            let page = Defaulted::new(self).due_tasks(index, through, after, limit);
            match self.fault {
                Fault::DueTasksTakesAnIndexOfWaits => Ok(page.unwrap_or_default()),
                _ => page,
            }
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            if let Some(outcome) = self.bound_commit(&transaction) {
                return outcome;
            }
            if let Some(outcome) = self.first_suite_commit(&transaction) {
                return outcome;
            }
            let keys: Vec<Key> = transaction.puts().iter().map(Put::key).collect();
            if self.fault == Fault::StoppedLandsAPutOfAnEvent
                && let [Key::Event(_)] = keys[..]
            {
                let landed = self.inner.worker().commit(transaction);
                return landed.map_err(|_| CommitError::Unavailable);
            }
            if self.fault == Fault::StoppedJudgesAFence
                && keys.is_empty()
                && let [super::Guard::Fence(task, _)] = transaction.guards()
            {
                return Err(CommitError::Fenced(*task));
            }
            let transaction = if self.fault == Fault::NormalizesSchema {
                let puts = transaction.puts.iter().map(|put| Put {
                    record: with_schema(&put.record, put.record.kind().level()),
                    expect: put.expect,
                });
                Transaction {
                    guards: transaction.guards.clone(),
                    puts: puts.collect(),
                }
            } else {
                transaction
            };
            let length = |put: &Put| super::encode(&put.record).map(|body| body.len());
            if self.fault == Fault::RefusesABodyAtTheBound
                && transaction
                    .puts
                    .iter()
                    .any(|put| length(put) == Ok(MAX_BODY_LEN))
            {
                return Err(CommitError::Invalid);
            }
            if let Fault::RefusesAStored(third) = self.fault {
                let refused = |put: &Put| match (&put.record, third) {
                    (Record::Event(event), Third::InternalOrigin) => {
                        event.delivered_by == DeliveredBy::Internal
                    }
                    (Record::TraceEntry(entry), Third::LegacyCause) => entry.cause == Cause::Legacy,
                    (Record::TraceEntry(entry), Third::CompletedOutcome) => {
                        entry.outcome == Some(Outcome::Completed)
                    }
                    (Record::Wait(wait), Third::TimedOutWait) => wait.state == WaitState::TimedOut,
                    (Record::Operation(operation), Third::UnknownOperation) => {
                        operation.state == OperationState::Unknown
                    }
                    (Record::Link(link), Third::AgentOrigin) => link.origin == Origin::Agent,
                    _ => false,
                };
                if transaction.puts.iter().any(refused) {
                    return Err(CommitError::Invalid);
                }
            }
            let oversized = |put: &Put| super::encode(&put.record) == Err(FormError::TooLarge);
            if self.fault == Fault::SizesOnlyInserts
                && transaction
                    .puts
                    .iter()
                    .any(|put| put.expect != Expect::Absent && oversized(put))
            {
                return Ok(());
            }
            if self.fault == Fault::JudgesGuardsBeforeSize && transaction.puts.iter().any(oversized)
            {
                let guards = Transaction {
                    guards: transaction.guards.clone(),
                    puts: Vec::new(),
                };
                self.inner.commit(guards)?;
            }
            let kept: Option<fn(&Put) -> bool> = match self.fault {
                Fault::OversizedAppliesTheRest => {
                    Some(|put| !matches!(super::encode(&put.record), Err(FormError::TooLarge)))
                }
                Fault::InvalidAppliesTheRest => Some(|put| {
                    !matches!(
                        super::encode(&put.record),
                        Err(FormError::NotCurrent { .. })
                    )
                }),
                _ => None,
            };
            if let Some(kept) = kept
                && !transaction.puts.iter().all(kept)
            {
                let rest = Transaction {
                    guards: Vec::new(),
                    puts: transaction
                        .puts
                        .iter()
                        .filter(|put| kept(put))
                        .cloned()
                        .collect(),
                };
                let _ = self.inner.commit(rest);
                return Err(CommitError::Invalid);
            }
            let marks: Vec<Key> = transaction
                .puts()
                .iter()
                .filter(|put| matches!(put.record(), Record::Event(event) if event.status == EventStatus::Handled))
                .map(Put::key)
                .collect();
            let entries = |record: &Record| index_entries(record);
            let fresh: Vec<Record> = transaction
                .puts()
                .iter()
                .filter(|put| {
                    let held = self.inner.get(&put.key()).ok().flatten();
                    held.is_none_or(|held| entries(held.record()) != entries(put.record()))
                })
                .map(|put| put.record().clone())
                .collect();
            let mut moved = Vec::new();
            for put in transaction.puts() {
                let event = match put.record() {
                    Record::Event(event) => event,
                    Record::Wait(wait) if wait.state == WaitState::TimedOut => {
                        let timed_out = self.fault == Fault::OpenWaitsForgetATimedOutWait;
                        let mut dead = self.dead.lock().unwrap_or_else(PoisonError::into_inner);
                        dead.extend(timed_out.then(|| put.key()));
                        continue;
                    }
                    _ => continue,
                };
                self.times
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(put.key(), event.created_at);
                let held = self.inner.get(&put.key()).ok().flatten();
                match held.map(Versioned::into_record) {
                    Some(Record::Event(held)) if held.delivery_id != event.delivery_id => {
                        moved.push(held.delivery_id);
                    }
                    _ => {}
                }
            }
            let stored: Vec<Record> = transaction
                .puts()
                .iter()
                .map(|put| put.record().clone())
                .collect();
            let outcome = self.inner.commit(transaction);
            if let Fault::DueTakesARefusedPut(index) = self.fault {
                let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
                for record in &stored {
                    taken.remove(&record.key());
                    if outcome.is_ok() {
                        continue;
                    }
                    let held = self.inner.get(&record.key()).ok().flatten();
                    let was = held.and_then(|held| index.time_of(held.record()));
                    let now = index.time_of(record);
                    if was.is_some() && now.is_some() && was != now {
                        taken.insert(record.key(), record.clone());
                    }
                }
            }
            if self.fault == Fault::SourceUpdateDropsAnotherCursor && outcome.is_ok() {
                for record in &stored {
                    if let Record::SourceCursor(_) = record {
                        let key = record.key();
                        let mut state = self.inner.lock();
                        if state.rows[&key].version() > 1
                            && let Some(other) = state
                                .rows
                                .keys()
                                .rev()
                                .find(|k| **k != key && k.kind() == RecordKind::SourceCursor)
                                .cloned()
                        {
                            state.rows.remove(&other);
                        }
                    }
                }
            }
            if self.fault == Fault::WithKeepsARefusedEntry
                && outcome.is_err()
                && outcome != Err(CommitError::Unavailable)
            {
                let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
                refused.extend(stored.iter().map(|put| (put.key(), index_entries(put))));
            }
            if self.fault == Fault::StoppedWritesAnotherSubject
                && outcome == Err(CommitError::Unavailable)
            {
                let other = Record::Subject(Mint::new(Timestamp::from_millis(1_000), 98).subject());
                let put = Transaction::new().put(other, Expect::Absent);
                let _ = self.inner.worker().commit(put);
            }
            if self.fault == Fault::FreezesAtARefusal {
                let rows = || {
                    let mut rows = self.inner.scan(RecordKind::Event).unwrap_or_default();
                    rows.extend(self.inner.scan(RecordKind::Wait).unwrap_or_default());
                    rows
                };
                let mut frozen = self.frozen.lock().unwrap_or_else(PoisonError::into_inner);
                *frozen = outcome.is_err().then(rows);
            }
            if outcome == Err(CommitError::Unavailable) {
                *self.stopped.lock().unwrap_or_else(PoisonError::into_inner) = true;
            }
            if self.fault == Fault::FencedMarkLeavesTheReads
                && matches!(outcome, Err(CommitError::Fenced(_)))
            {
                let mut dead = self.dead.lock().unwrap_or_else(PoisonError::into_inner);
                dead.extend(marks);
            }
            outcome?;
            let mut stale = self.stale.lock().unwrap_or_else(PoisonError::into_inner);
            for record in &stored {
                stale
                    .entry(record.key())
                    .or_insert_with(|| index_entries(record));
            }
            drop(stale);
            let mut firsts = self.firsts.lock().unwrap_or_else(PoisonError::into_inner);
            firsts.retain(|held| fresh.iter().all(|record| record.key() != held.key()));
            firsts.extend(fresh);
            drop(firsts);
            self.left
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend(moved);
            self.answers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
            let mut puts = self.puts.lock().unwrap_or_else(PoisonError::into_inner);
            puts.extend(keys);
            Ok(())
        }
    }

    /// `Defaulted` uses the `RecordStore` default implementation of `pending_of`.
    struct Defaulted<'a> {
        inner: &'a dyn RecordStore,
        planted: Option<Record>,
        failure: Option<PortError>,
    }

    impl<'a> Defaulted<'a> {
        const fn new(inner: &'a dyn RecordStore) -> Self {
            Self {
                inner,
                planted: None,
                failure: None,
            }
        }
    }

    impl RecordStore for Defaulted<'_> {
        fn max_version(&self) -> u64 {
            self.inner.max_version()
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            self.inner.now()
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            self.failure
                .clone()
                .map_or_else(|| self.inner.get(key), Err)
        }

        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            self.inner.scan(kind)
        }

        fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            self.inner.event_by_delivery(delivery)
        }

        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            self.inner.pending_event_summary(source)
        }

        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner
                .pending_events_by_correlation(correlation, after, limit)
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.open_waits_of_task(task, after, limit)
        }

        fn records_with(
            &self,
            entry: &IndexEntry,
            after: Option<&Key>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            if let Some(failure) = &self.failure {
                return Err(failure.clone());
            }
            let mut page = self.inner.records_with(entry, after, limit)?;
            if let Some(record) = &self.planted {
                page.insert(page.len() / 2, Versioned::new(record.clone(), 1));
            }
            Ok(page)
        }

        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            if let Some(failure) = &self.failure {
                return Err(failure.clone());
            }
            let mut page = self.inner.records_due(index, through, after, limit)?;
            page.extend(self.planted.clone().map(|record| Versioned::new(record, 1)));
            Ok(page)
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            self.inner.commit(transaction)
        }
    }

    fn run_faulty(fault: Fault) {
        let inner = InMemoryRecordStore::new();
        inner.set(Timestamp::from_millis(1_000));
        let (worker, stopped) = (inner.worker(), inner.worker());
        stopped.kill_after(0);
        match fault {
            Fault::LaggingClock
            | Fault::CachesMisses
            | Fault::CachesLastMiss
            | Fault::CachesHits
            | Fault::DeliveryFolds(_)
            | Fault::DeliveryMatchesAKeyPrefix
            | Fault::SourceUpdateDropsAnotherCursor
            | Fault::DeliveryMissesATaskBoundEvent
            | Fault::OtherKeepsItsFirstPendingPage => {
                conformance_indexed(&inner, &Faulty::new(&worker, fault), &stopped, 1);
            }
            Fault::LaggingStoppedClock
            | Fault::StoppedLosesTheNewReads
            | Fault::StoppedLosesTheDueRead
            | Fault::StoppedRefusesTheDueRead
            | Fault::StoppedReadsThroughAsExclusive
            | Fault::StoppedReadsOnlyThrough(_)
            | Fault::StoppedJudgesAFence
            | Fault::StoppedWritesAnotherSubject
            | Fault::StoppedLandsAPutOfAnEvent
            | Fault::StoppedScanLeavesOutASubject { .. }
            | Fault::StoppedKeepsSourceBodies
            | Fault::StoppedEndsSourceAtItsFirstPage
            | Fault::StoppedEndsSourceAtTheLargestLimit
            | Fault::StoppedFreezesSourceKeysAtItsStop
            | Fault::SourceHalvesAPageUnderTheLargestLimit
            | Fault::StoppedKeepsItsFirstPendingPage => {
                conformance_indexed(&inner, &worker, &Faulty::new(&stopped, fault), 1);
            }
            Fault::StoppedReadsAPositionOnceItsPeerHas => {
                let live = Faulty::new(&inner, fault);
                let halted = Faulty {
                    peer: Some(&live),
                    ..Faulty::new(&stopped, fault)
                };
                conformance_indexed(&live, &worker, &halted, 1);
            }
            Fault::PendingTakesARefusedPutOnEveryHandle => {
                let live = Faulty::new(&inner, fault);
                let other = Faulty {
                    peer: Some(&live),
                    ..Faulty::new(&worker, fault)
                };
                let halted = Faulty {
                    peer: Some(&live),
                    ..Faulty::new(&stopped, fault)
                };
                conformance_indexed(&live, &other, &halted, 1);
            }
            _ => conformance_indexed(&Faulty::new(&inner, fault), &worker, &stopped, 1),
        }
    }

    fn run_first_faulty(fault: Fault) {
        let inner = InMemoryRecordStore::new();
        inner.set(Timestamp::from_millis(1_000));
        let worker = inner.worker();
        match fault {
            Fault::LaggingClock | Fault::ReadsOnlyItsOwnWrites => {
                conformance(&inner, &Faulty::new(&worker, fault), 1);
            }
            _ => conformance(&Faulty::new(&inner, fault), &worker, 1),
        }
    }

    const SIGNED: u64 = i64::MAX as u64;

    fn run_bound_faulty(fault: Fault) {
        let inner = InMemoryRecordStore::new();
        inner.set(Timestamp::from_millis(1_000));
        let plant = |key: &Key, version| {
            let rule = "the fixture route finds the row the suite stored";
            assert!(inner.set_version(key, version), "{rule}");
        };
        conformance_max_version(&Faulty::new(&inner, fault), &plant, 1);
    }

    #[test]
    #[should_panic(expected = "a minted key holds nothing")]
    fn the_first_suite_catches_a_row_on_a_minted_key() {
        run_first_faulty(Fault::MintedTaskHoldsARow);
    }

    #[test]
    #[should_panic(expected = "Absent conflicts on a held key")]
    fn the_first_suite_catches_an_absent_put_on_a_held_key() {
        run_first_faulty(Fault::AbsentLandsOnAHeldKey);
    }

    #[test]
    #[should_panic(expected = "Version(1) conflicts on version 2")]
    fn the_first_suite_catches_a_put_at_a_stale_version() {
        run_first_faulty(Fault::VersionLandsAtAnyVersion);
    }

    #[test]
    #[should_panic(expected = "a failed check stops the put")]
    fn the_first_suite_catches_puts_beside_a_failed_check() {
        run_first_faulty(Fault::FailedCheckAppliesThePuts);
    }

    #[test]
    #[should_panic(expected = "a failing check: a failed commit applies nothing")]
    fn the_first_suite_catches_a_refused_put_in_a_scan() {
        run_first_faulty(Fault::RefusedPutsScan);
    }

    #[test]
    #[should_panic(expected = "each Note landed")]
    fn the_first_suite_catches_a_kind_that_reads_as_absent() {
        run_first_faulty(Fault::NotesReadAsAbsent);
    }

    #[test]
    #[should_panic(expected = "against token 2")]
    fn the_first_suite_catches_a_fence_of_the_low_32_bits() {
        run_first_faulty(Fault::FenceComparesLow32Bits);
    }

    #[test]
    #[should_panic(expected = "an unfenced put replaces the token, holder and deadline of a lease")]
    fn the_first_suite_catches_a_fenced_unfenced_put() {
        run_first_faulty(Fault::UnfencedLoweringIsFenced);
    }

    #[test]
    #[should_panic(expected = "a scan of SourceCursor returns each key once, in key order")]
    // Rules that call `scan` share this panic text. Only the scan rule uses cursors whose byte order differs from
    // their case-insensitive order.
    fn the_first_suite_catches_a_cursor_scan_that_ignores_case() {
        run_first_faulty(Fault::CursorScanIgnoresCase);
    }

    #[test]
    #[should_panic(expected = "the other handle scans the first handle's write")]
    fn the_first_suite_catches_a_handle_that_reads_its_own_writes_only() {
        run_first_faulty(Fault::ReadsOnlyItsOwnWrites);
    }

    #[test]
    fn the_own_writes_fault_reads_its_own_version_after_a_peer_update() {
        let inner = InMemoryRecordStore::new();
        let faulty = Faulty::new(&inner, Fault::ReadsOnlyItsOwnWrites);
        let mut mint = Mint::new(Timestamp::from_millis(0), 0);
        let task = mint.task();
        let own = Record::Task(task.clone());
        let peer = Record::Subject(mint.subject());
        let moved = super::with_token(&task, 5);
        faulty
            .commit(Transaction::new().put(own.clone(), Expect::Absent))
            .unwrap();
        inner
            .commit(Transaction::new().put(moved.clone(), Expect::Version(1)))
            .unwrap();
        inner
            .commit(Transaction::new().put(peer.clone(), Expect::Absent))
            .unwrap();
        let row = Versioned::new(own.clone(), 1);
        assert_eq!(faulty.get(&own.key()).unwrap(), Some(row.clone()));
        assert_eq!(faulty.scan(RecordKind::Task).unwrap(), vec![row]);
        assert_eq!(faulty.get(&peer.key()).unwrap(), None);
        assert_eq!(faulty.scan(RecordKind::Subject).unwrap(), Vec::new());
        assert_eq!(
            inner.get(&own.key()).unwrap(),
            Some(Versioned::new(moved, 2))
        );
    }

    #[test]
    #[should_panic(expected = "more than the bound of guards and puts is invalid")]
    fn the_first_suite_catches_a_transaction_over_the_bound_in_two_parts() {
        run_first_faulty(Fault::OversizedCommitsInTwoParts);
    }

    #[test]
    #[should_panic(expected = "now never goes back across handles")]
    fn the_first_suite_catches_a_lagging_peer_clock() {
        run_first_faulty(Fault::LaggingClock);
    }

    #[test]
    #[should_panic(expected = "Version(4294967298) conflicts on version 2")]
    fn the_first_suite_catches_a_put_that_compares_low_32_bits() {
        run_first_faulty(Fault::PutComparesLow32Bits);
    }

    #[test]
    #[should_panic(expected = "a check under Version(4294967297) fails on version 1")]
    fn the_first_suite_catches_a_check_that_compares_low_32_bits() {
        run_first_faulty(Fault::CheckComparesLow32Bits);
    }

    #[test]
    #[should_panic(expected = "a scan of SourceCursor returns each key once, in key order")]
    // Rules that call `scan` share this panic text. Only the mixed-kinds rule commits a cursor whose key lies
    // below a cursor that an earlier commit of the same handle inserted.
    fn the_first_suite_catches_a_cursor_scan_in_commit_order() {
        run_first_faulty(Fault::ScanInCommitOrder(RecordKind::SourceCursor));
    }

    #[test]
    #[should_panic(expected = "a scan of Note returns each key once, in key order")]
    fn the_first_suite_catches_a_note_scan_in_commit_order() {
        run_first_faulty(Fault::ScanInCommitOrder(RecordKind::Note));
    }

    #[test]
    #[should_panic(expected = "Version(2) conflicts on a Connection in any state")]
    fn the_first_suite_catches_a_check_that_passes_the_version_before_on_a_connection() {
        run_first_faulty(Fault::CheckPassesTheVersionBefore(RecordKind::Connection));
    }

    #[test]
    #[should_panic(expected = "Version(2) conflicts on a Claim in any state")]
    fn the_first_suite_catches_a_check_that_passes_the_version_before_on_a_claim() {
        run_first_faulty(Fault::CheckPassesTheVersionBefore(RecordKind::Claim));
    }

    #[test]
    #[should_panic(expected = "the put landed")]
    // Two rules share this panic text. Only the unfenced-put rule replaces a held lease deadline of u64::MAX.
    fn the_first_suite_catches_a_kept_deadline_of_max() {
        run_first_faulty(Fault::KeepsADeadlineOfMax);
    }

    #[test]
    #[should_panic(expected = "the put landed")]
    // Two rules share this panic text. Only the unfenced-put rule replaces a held lease deadline of 0.
    fn the_first_suite_catches_a_kept_deadline_of_zero() {
        run_first_faulty(Fault::KeepsADeadlineOfZero);
    }

    /// `Fault::SettledHeldAsADouble` models a store with an `f64` column for `settled`. When `settled` equals
    /// `u64::MAX - 1`, the `f64` cast rounds it to 2^64. The cast back saturates to `u64::MAX`, changing the
    /// stored value. A `settled` of `u64::MAX` returns from the two casts unchanged.
    #[test]
    #[should_panic(expected = "each Spend landed")]
    fn the_first_suite_catches_a_settled_sum_held_as_a_double() {
        run_first_faulty(Fault::SettledHeldAsADouble);
    }

    #[test]
    #[should_panic(expected = "a Event lands in a state its fixtures leave out")]
    fn the_first_suite_catches_a_store_that_refuses_an_internal_origin() {
        run_first_faulty(Fault::RefusesAStored(Third::InternalOrigin));
    }

    #[test]
    #[should_panic(expected = "a TraceEntry lands in a state its fixtures leave out")]
    fn the_first_suite_catches_a_store_that_refuses_a_legacy_cause() {
        run_first_faulty(Fault::RefusesAStored(Third::LegacyCause));
    }

    #[test]
    #[should_panic(expected = "a TraceEntry lands in a state its fixtures leave out")]
    fn the_first_suite_catches_a_store_that_refuses_a_completed_outcome() {
        run_first_faulty(Fault::RefusesAStored(Third::CompletedOutcome));
    }

    #[test]
    fn the_first_suite_catches_a_store_that_loses_a_put_of_its_fixtures() {
        let cases = [
            (
                Fault::DropsTheEvidence(RecordKind::Link),
                "each Link landed",
            ),
            (
                Fault::DropsTheEvidence(RecordKind::Claim),
                "each Claim landed",
            ),
            (
                Fault::RefusesAStored(Third::TimedOutWait),
                "a Wait lands in a state its fixtures leave out",
            ),
            (
                Fault::RefusesAStored(Third::UnknownOperation),
                "a Operation lands in a state its fixtures leave out",
            ),
            (
                Fault::RefusesAStored(Third::AgentOrigin),
                "a Link lands in a state its fixtures leave out",
            ),
        ];
        for (fault, rule) in cases {
            let Err(refusal) = std::panic::catch_unwind(|| run_first_faulty(fault)) else {
                panic!("the first suite refuses the store of {fault:?}");
            };
            let text = refusal
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            assert!(
                text.contains(rule),
                "the refusal of {fault:?} names the rule: {text}"
            );
        }
    }

    /// Under `Fault::TaskKeepsItsFirst`, updates to a held task preserve the selected field's first stored value.
    #[test]
    #[should_panic(expected = "a Task keeps the state it was put in")]
    fn the_first_suite_catches_a_task_that_keeps_its_first_state() {
        run_first_faulty(Fault::TaskKeepsItsFirst(Kept::State));
    }

    #[test]
    #[should_panic(expected = "a Task keeps the state it was put in")]
    fn the_first_suite_catches_a_task_that_keeps_its_first_exposed() {
        run_first_faulty(Fault::TaskKeepsItsFirst(Kept::Exposed));
    }

    #[test]
    #[should_panic(expected = "a Task keeps the state it was put in")]
    fn the_first_suite_catches_a_task_that_keeps_its_first_read_private() {
        run_first_faulty(Fault::TaskKeepsItsFirst(Kept::ReadPrivate));
    }

    /// Under `Fault::KeepsTheLow63BitsOf`, a put stores the selected field without bit 63, as a store that
    /// holds the number signed would. The full fixture of the field's kind sets that bit, and each expected
    /// text is the cut field of the row the suite read back.
    #[test]
    #[should_panic(expected = "paused_at: Some(Timestamp(9223372036854775805))")]
    fn the_first_suite_catches_a_pause_time_cut_to_63_bits() {
        run_first_faulty(Fault::KeepsTheLow63BitsOf(Wide::PausedAt));
    }

    #[test]
    #[should_panic(expected = "IntakeFailure { at: Timestamp(9223372036854775806)")]
    fn the_first_suite_catches_a_failure_time_cut_to_63_bits() {
        run_first_faulty(Fault::KeepsTheLow63BitsOf(Wide::FailedAt));
    }

    #[test]
    #[should_panic(expected = "pending_after_ms: 9223372036854775804,")]
    fn the_first_suite_catches_an_old_work_threshold_cut_to_63_bits() {
        run_first_faulty(Fault::KeepsTheLow63BitsOf(Wide::PendingAfterMs));
    }

    #[test]
    #[should_panic(expected = "pending_alert_at: Some(Timestamp(9223372036854775803))")]
    fn the_first_suite_catches_an_old_work_onset_cut_to_63_bits() {
        run_first_faulty(Fault::KeepsTheLow63BitsOf(Wide::PendingAlertAt));
    }

    #[test]
    #[should_panic(expected = "started_at: Some(Timestamp(18446744073709551615))")]
    fn the_first_suite_catches_a_store_that_trades_a_step_s_two_times() {
        run_first_faulty(Fault::TradesTheStepTimes);
    }

    /// Under `Fault::KeepsItsStored`, a put on a held key stores the selected field as the held row has it.
    #[test]
    #[should_panic(expected = "Scope stores the changed record at version 2")]
    fn the_first_suite_catches_a_pause_time_kept_from_the_held_row() {
        run_first_faulty(Fault::KeepsItsStored(Stood::PausedAt));
    }

    #[test]
    #[should_panic(expected = "SourceCursor stores the changed record at version 2")]
    fn the_first_suite_catches_an_old_work_threshold_kept_from_the_held_row() {
        run_first_faulty(Fault::KeepsItsStored(Stood::PendingAfterMs));
    }

    #[test]
    #[should_panic(expected = "SourceCursor stores the changed record at version 2")]
    fn the_first_suite_catches_an_old_work_onset_kept_from_the_held_row() {
        run_first_faulty(Fault::KeepsItsStored(Stood::PendingAlertAt));
    }

    #[test]
    #[should_panic(expected = "a Task keeps the facts of a put that leaves its state")]
    fn the_first_suite_catches_a_task_that_keeps_its_facts_beside_its_state() {
        run_first_faulty(Fault::TaskKeepsItsFactsBesideItsState);
    }

    #[test]
    #[should_panic(expected = "a Task keeps the state it was put in")]
    fn the_first_suite_catches_a_task_that_keeps_its_first_woken() {
        run_first_faulty(Fault::TaskKeepsItsFirst(Kept::Woken));
    }

    #[test]
    #[should_panic(expected = "a Task keeps the facts of a put that leaves its state")]
    fn the_first_suite_catches_a_task_that_keeps_its_bit_beside_its_state() {
        run_first_faulty(Fault::TaskKeepsItsBitBesideItsState);
    }

    /// For each task key, `Fault::TaskWritesItsBitAloneOnce` permits the first successfully committed change to
    /// `woken` that preserves `state`, `exposed`, and `read_private`, and stores the held `woken` in each later
    /// such put.
    #[test]
    #[should_panic(expected = "a Task keeps the facts of a put that leaves its state")]
    fn the_first_suite_catches_a_task_whose_bit_a_put_changes_alone_once() {
        run_first_faulty(Fault::TaskWritesItsBitAloneOnce);
    }

    #[test]
    #[should_panic(expected = "a Claim keeps the state it was put in")]
    fn the_first_suite_catches_a_disputed_claim_kept_as_verified() {
        run_first_faulty(Fault::DisputedClaimKeptAsVerified);
    }

    /// `Fault::ConnectionLoses` strips the selected value from the `Connection` on a put.
    #[test]
    #[should_panic(expected = "a Connection keeps the state it was put in")]
    fn the_first_suite_catches_a_revoked_connection_kept_as_suspended() {
        let states = (ConnectionState::Revoked, ConnectionState::Suspended);
        run_first_faulty(Fault::ConnectionLoses(Lost::State(states.0, states.1)));
    }

    #[test]
    #[should_panic(expected = "a Connection keeps the state it was put in")]
    fn the_first_suite_catches_a_suspended_connection_kept_as_admitted() {
        let states = (ConnectionState::Suspended, ConnectionState::Admitted);
        run_first_faulty(Fault::ConnectionLoses(Lost::State(states.0, states.1)));
    }

    #[test]
    #[should_panic(expected = "-\")], state: Proposed, scope")]
    fn the_first_suite_catches_an_admitted_connection_kept_as_proposed() {
        let states = (ConnectionState::Admitted, ConnectionState::Proposed);
        run_first_faulty(Fault::ConnectionLoses(Lost::State(states.0, states.1)));
    }

    #[test]
    #[should_panic(expected = "credentials: [], state: Admitted")]
    fn the_first_suite_catches_a_proposed_connection_kept_as_admitted() {
        let states = (ConnectionState::Proposed, ConnectionState::Admitted);
        run_first_faulty(Fault::ConnectionLoses(Lost::State(states.0, states.1)));
    }

    #[test]
    #[should_panic(expected = "definition: None, credentials: [CredentialRef(\"credential-b-")]
    fn the_first_suite_catches_a_connection_stored_without_its_definition() {
        run_first_faulty(Fault::ConnectionLoses(Lost::Definition));
    }

    #[test]
    #[should_panic(
        expected = "CredentialRef(\"credential-a-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx-\")], state"
    )]
    fn the_first_suite_catches_a_connection_stored_without_a_repeated_credential() {
        run_first_faulty(Fault::ConnectionLoses(Lost::Repeat));
    }

    #[test]
    #[should_panic(expected = "credentials: [CredentialRef(\"credential-a-")]
    fn the_first_suite_catches_a_connection_stored_with_sorted_credentials() {
        run_first_faulty(Fault::ConnectionLoses(Lost::Order));
    }

    #[test]
    #[should_panic(expected = "x\"), connector_version: ConnectorVersion(\"version-")]
    fn the_first_suite_catches_a_connector_name_cut_below_its_bound() {
        run_first_faulty(Fault::ConnectionLoses(Lost::ConnectorBound));
    }

    #[test]
    #[should_panic(expected = "x\"), manifest: ContentHash(")]
    fn the_first_suite_catches_a_connector_version_cut_below_its_bound() {
        run_first_faulty(Fault::ConnectionLoses(Lost::VersionBound));
    }

    #[test]
    #[should_panic(expected = "x\"), CredentialRef(\"credential-a-")]
    fn the_first_suite_catches_a_credential_reference_cut_below_its_bound() {
        run_first_faulty(Fault::ConnectionLoses(Lost::CredentialBound));
    }

    #[test]
    #[should_panic(expected = "a scan returns every row of its kind, past a page of 1,000 rows")]
    fn the_first_suite_catches_a_scan_that_stops_at_a_thousand_rows() {
        run_first_faulty(Fault::ScanStopsAtAThousand);
    }

    #[test]
    fn the_version_suite_passes_a_store_that_holds_the_range_it_states() {
        for bound in [0, 1, 2, 3, SIGNED, u64::MAX] {
            run_bound_faulty(Fault::Bound {
                states: bound,
                holds: bound,
            });
        }
    }

    #[test]
    #[should_panic(expected = "the put one under the bound the store states lands")]
    fn the_version_suite_catches_a_bound_above_what_the_store_holds() {
        run_bound_faulty(Fault::Bound {
            states: u64::MAX,
            holds: SIGNED,
        });
    }

    #[test]
    #[should_panic(expected = "the put one under the bound the store states lands")]
    fn the_version_suite_catches_a_refusal_one_version_under_the_bound() {
        run_bound_faulty(Fault::Bound {
            states: u64::MAX,
            holds: u64::MAX - 1,
        });
    }

    #[test]
    #[should_panic(
        expected = "a put that carries a version past the bound the store states conflicts"
    )]
    fn the_version_suite_catches_a_bound_of_zero_over_a_store_that_commits() {
        run_bound_faulty(Fault::Bound {
            states: 0,
            holds: u64::MAX,
        });
    }

    #[test]
    #[should_panic(
        expected = "a put that carries a version past the bound the store states conflicts"
    )]
    fn the_version_suite_catches_a_put_past_a_bound_under_what_the_store_holds() {
        run_bound_faulty(Fault::Bound {
            states: SIGNED,
            holds: u64::MAX,
        });
    }

    #[test]
    #[should_panic(expected = "the store holds a record at the bound it states")]
    fn the_version_suite_catches_a_put_that_lands_one_under_the_bound() {
        run_bound_faulty(Fault::LandsOneUnderItsBound);
    }

    #[test]
    #[should_panic(expected = "a put refused past the bound stores nothing beside it")]
    fn the_version_suite_catches_a_put_stored_beside_the_refused_one() {
        run_bound_faulty(Fault::PastTheBoundAppliesTheRest);
    }

    #[test]
    #[should_panic(expected = "a put refused past the bound leaves the row as it stood")]
    fn the_version_suite_catches_a_refused_put_that_stores_its_body() {
        run_bound_faulty(Fault::PastTheBoundStoresItsBody);
    }

    #[test]
    #[should_panic(
        expected = "the fixture route plants the row one under the bound the store states"
    )]
    fn the_version_suite_catches_a_fixture_route_that_plants_nothing() {
        conformance_max_version(&InMemoryRecordStore::new(), &|_, _| (), 1);
    }

    #[test]
    fn set_version_answers_whether_the_row_stands() {
        let store = InMemoryRecordStore::new();
        let record = Record::Subject(Mint::new(Timestamp::from_millis(1), 1).subject());
        let key = record.key();
        assert!(!store.set_version(&key, 7), "an absent key holds no row");
        assert_eq!(store.get(&key), Ok(None), "the absent key stays absent");
        put_new(&store, &record);
        for version in [7, u64::MAX - 1] {
            assert!(store.worker().set_version(&key, version));
            holds(&store, &record, version, "the row reads at the set version");
        }
        let rule = "a version under the row's leaves the row as it stands";
        assert!(!store.set_version(&key, u64::MAX - 2), "{rule}");
        holds(&store, &record, u64::MAX - 1, rule);
    }

    #[test]
    #[should_panic(expected = "of two events with one delivery id the least key is returned")]
    fn the_second_suite_catches_the_greatest_key_of_a_delivery() {
        run_faulty(Fault::GreatestKeyOfADelivery);
    }

    #[test]
    #[should_panic(expected = "after a put of the greater key the least key is returned")]
    fn the_second_suite_catches_the_latest_put_of_a_delivery() {
        run_faulty(Fault::LatestPutOfADelivery);
    }

    #[test]
    #[should_panic(expected = "after a later insert of a greater key the least key is returned")]
    fn the_second_suite_catches_the_latest_insert_of_a_delivery() {
        run_faulty(Fault::LatestInsertOfADelivery);
    }

    #[test]
    #[should_panic(expected = "pending events with their least created_at")]
    fn the_second_suite_catches_a_handled_event_in_the_summary() {
        run_faulty(Fault::HandledInTheSummary);
    }

    #[test]
    #[should_panic(expected = "keys past `after`")]
    fn the_second_suite_catches_pages_that_ignore_after() {
        run_faulty(Fault::PagesIgnoreAfter);
    }

    #[test]
    #[should_panic(expected = "open waits of a task come in key order")]
    fn the_second_suite_catches_settled_waits_in_their_read() {
        run_faulty(Fault::OpenWaitsIgnoreState);
    }

    #[test]
    #[should_panic(expected = "is invalid, also beside a guard")]
    fn the_second_suite_catches_a_store_that_normalizes_the_schema_version() {
        run_faulty(Fault::NormalizesSchema);
    }

    #[test]
    #[should_panic(expected = "a record whose body is MAX_BODY_LEN bytes lands")]
    fn the_second_suite_catches_a_store_that_refuses_a_body_at_the_bound() {
        run_faulty(Fault::RefusesABodyAtTheBound);
    }

    #[test]
    #[should_panic(expected = "a transaction with an oversized body applies none of its puts")]
    fn the_second_suite_catches_an_oversized_put_that_applies_the_rest() {
        run_faulty(Fault::OversizedAppliesTheRest);
    }

    #[test]
    #[should_panic(
        expected = "a matching update whose body is a byte past MAX_BODY_LEN is invalid"
    )]
    fn the_second_suite_catches_a_store_that_sizes_only_inserts() {
        run_faulty(Fault::SizesOnlyInserts);
    }

    #[test]
    #[should_panic(expected = "an oversized body is Invalid ahead of a failing check")]
    fn the_second_suite_catches_a_store_that_judges_guards_before_the_size() {
        run_faulty(Fault::JudgesGuardsBeforeSize);
    }

    #[test]
    #[should_panic(expected = "not earlier than the first")]
    fn the_second_suite_catches_a_clock_behind_a_commit() {
        run_faulty(Fault::LaggingClock);
    }

    #[test]
    #[should_panic(expected = "now on the stopped handle after a live commit is not earlier")]
    fn the_second_suite_catches_a_stopped_clock_behind_a_live_commit() {
        run_faulty(Fault::LaggingStoppedClock);
    }

    #[test]
    #[should_panic(expected = "the other handle reads each match after a commit through the first")]
    fn the_second_suite_catches_a_handle_that_keeps_its_misses() {
        run_faulty(Fault::CachesMisses);
    }

    #[test]
    #[should_panic(expected = "the other handle reads each match after a commit through the first")]
    fn the_second_suite_catches_a_handle_that_keeps_its_last_miss() {
        run_faulty(Fault::CachesLastMiss);
    }

    #[test]
    #[should_panic(
        expected = "a record whose indexed value changes leaves the read of its old value"
    )]
    fn the_second_suite_catches_a_handle_that_keeps_its_hits() {
        run_faulty(Fault::CachesHits);
    }

    #[test]
    #[should_panic(expected = "keys past `after`")]
    fn the_second_suite_catches_pages_of_one_that_ignore_after() {
        run_faulty(Fault::PagesIgnoreAfterAtLimitOne);
    }

    #[test]
    #[should_panic(expected = "pending events of a correlation id come in key order")]
    fn the_second_suite_catches_a_limit_taken_before_the_state_filter() {
        run_faulty(Fault::PagesLimitBeforeState);
    }

    #[test]
    fn the_second_suite_writes_no_row_that_a_page_returns_from_outside_its_fixture() {
        for kind in [RecordKind::Event, RecordKind::Wait] {
            let inner = InMemoryRecordStore::new();
            inner.set(Timestamp::from_millis(1_000));
            let mut mint = Mint::new(Timestamp::from_millis(1_000), 99);
            let task = mint.task().id;
            let stray = if kind == RecordKind::Event {
                Record::Event(mint.event())
            } else {
                Record::Wait(wait_of(&mut mint, task, WaitState::Open))
            };
            let put = Transaction::new().put(stray.clone(), Expect::Absent);
            assert_eq!(inner.commit(put), Ok(()), "the stray row lands");
            let (worker, stopped) = (inner.worker(), inner.worker());
            stopped.kill_after(0);
            let store = Faulty::with_stray(&inner, stray.key());
            let call = AssertUnwindSafe(|| conformance_indexed(&store, &worker, &stopped, 1));
            let refusal = std::panic::catch_unwind(call).expect_err("a stray row is refused");
            let text = refusal
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            assert!(
                text.contains("returns only the fixture's records"),
                "the refusal names the rule: {text}"
            );
            let row = Some(Versioned::new(stray.clone(), 1));
            let rule = "the stray row keeps its record and version";
            assert_eq!(inner.get(&stray.key()), Ok(row), "{rule}");
        }
    }

    #[test]
    #[should_panic(expected = "refuses every commit with Unavailable")]
    fn the_second_suite_catches_a_stopped_handle_that_commits() {
        let store = InMemoryRecordStore::new();
        conformance_indexed(&store, &store.worker(), &store.worker(), 1);
    }

    fn refusal_of(fault: Fault) -> String {
        let refusal = std::panic::catch_unwind(|| run_faulty(fault));
        let refusal = refusal.expect_err("the suite refuses the faulty store");
        refusal
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default()
    }

    #[test]
    fn the_second_suite_catches_a_store_that_folds_its_texts() {
        let unknown = "an unknown delivery id finds no event";
        let last_byte = "differs from a stored one in the last byte of a text finds no event";
        let joined = "joins to a stored id's text around one character finds no event";
        let twin = "the bytes of an accent or its last byte, or that is a stored delivery key";
        let cases = [
            (Fault::DeliveryFolds(Fold::LeadingSpace), unknown),
            (Fault::DeliveryFolds(Fold::TrailingNul), unknown),
            (Fault::DeliveryFolds(Fold::Composed), unknown),
            (Fault::DeliveryFolds(Fold::Cut), last_byte),
            (Fault::DeliveryFolds(Fold::UpToNul), unknown),
            (Fault::DeliveryFolds(Fold::JoinedBy('\0')), joined),
            (Fault::DeliveryFolds(Fold::JoinedBy(':')), joined),
            (Fault::DeliveryFolds(Fold::JoinedBy(' ')), joined),
            (Fault::DeliveryFolds(Fold::EitherOrder), unknown),
            (Fault::SummaryFolds(Fold::LeadingSpace), twin),
            (Fault::SummaryFolds(Fold::TrailingNul), twin),
            (Fault::SummaryFolds(Fold::Composed), twin),
            (Fault::SummaryFolds(Fold::Cut), twin),
            (Fault::SummaryFolds(Fold::UpToNul), twin),
            (Fault::SummaryMatchesAKey, twin),
        ];
        for (fault, rule) in cases {
            let text = refusal_of(fault);
            assert!(
                text.contains(rule),
                "the refusal of {fault:?} names the rule: {text}"
            );
        }
    }

    #[test]
    #[should_panic(
        expected = "once the least key leaves a delivery id the next key of that id is returned"
    )]
    fn the_second_suite_catches_a_delivery_id_forgotten_with_its_least_key() {
        run_faulty(Fault::DeliveryForgetsAMovedKey);
    }

    #[test]
    fn the_second_suite_catches_a_summary_that_miscounts_one_delivery_id() {
        let rule = "two pending events of one delivery id with a least created_at of 0";
        let crowd = "the summary counts past 1,000 pending events";
        for (fault, rule) in [
            (Fault::SummaryCountsDeliveryIds, rule),
            (Fault::SummarySkipsATimeOfZero, rule),
            (Fault::SummaryReadsAThousand, crowd),
            (Fault::SummaryTimesAThousand, crowd),
        ] {
            let text = refusal_of(fault);
            assert!(
                text.contains(rule),
                "the refusal of {fault:?} names the rule: {text}"
            );
        }
    }

    #[test]
    #[should_panic(expected = "a refused put leaves the summary's count and time as they were")]
    fn the_second_suite_catches_a_summary_that_keeps_a_refused_time() {
        run_faulty(Fault::SummaryKeepsARefusedTime);
    }

    #[test]
    fn the_second_suite_catches_a_paged_read_that_matches_another_column() {
        let cases = [
            (
                Fault::CorrelationReadsABoundTask,
                "pending events of a correlation id come in key order",
            ),
            (
                Fault::CorrelationReadsAnEventOfItsId,
                "pending events of a correlation id come in key order",
            ),
            (
                Fault::OpenWaitsReadAWaitOfItsId,
                "open waits of a task come in key order",
            ),
        ];
        for (fault, rule) in cases {
            let text = refusal_of(fault);
            assert!(
                text.contains(rule),
                "the refusal of {fault:?} names the rule: {text}"
            );
        }
    }

    #[test]
    #[should_panic(expected = "a wait put Open again from each settled state joins its read")]
    fn the_second_suite_catches_a_timed_out_wait_that_stays_out_of_its_read() {
        run_faulty(Fault::OpenWaitsForgetATimedOutWait);
    }

    #[test]
    #[should_panic(
        expected = "the read holds the records that were not settled, and no settled one"
    )]
    fn the_second_suite_catches_a_settled_page_tail_that_stays_in_its_read() {
        run_faulty(Fault::CorrelationKeepsAClaimedHandledEvent);
    }

    #[test]
    fn the_second_suite_catches_a_handle_that_reads_the_state_at_its_refused_commit() {
        let rule =
            "a handle whose last commit was refused reads a later commit of the other handle";
        for first in [true, false] {
            let inner = InMemoryRecordStore::new();
            inner.set(Timestamp::from_millis(1_000));
            let (worker, stopped) = (inner.worker(), inner.worker());
            stopped.kill_after(0);
            let call = AssertUnwindSafe(|| {
                if first {
                    let store = Faulty::new(&inner, Fault::FreezesAtARefusal);
                    conformance_indexed(&store, &worker, &stopped, 1);
                } else {
                    let other = Faulty::new(&worker, Fault::FreezesAtARefusal);
                    conformance_indexed(&inner, &other, &stopped, 1);
                }
            });
            let refusal = std::panic::catch_unwind(call).expect_err("a kept state is refused");
            let text = refusal
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            assert!(
                text.contains(rule),
                "the refusal names the rule, with the faulty handle first ({first}): {text}"
            );
        }
    }

    #[test]
    fn the_second_suite_catches_a_fault_that_one_rule_alone_judges() {
        let cases = [
            (
                Fault::OldestOfADelivery,
                "of two events with one delivery id the least key is returned",
            ),
            (
                Fault::DeliveryMatchesAKeyPrefix,
                "lacks the last character of a stored text finds no event",
            ),
            (
                Fault::DeliveryMissesATaskBoundEvent,
                "an event is found by its delivery id through the other handle after a commit",
            ),
            (
                Fault::StoppedJudgesAFence,
                "the stopped handle refuses every commit with Unavailable",
            ),
            (
                Fault::StoppedWritesAnotherSubject,
                "a commit the stopped handle refuses applies nothing",
            ),
            (
                Fault::StoppedScanLeavesOutASubject {
                    after_a_live_commit: false,
                },
                "the stopped handle's whole scan of Subject equals the live handle's before the live write",
            ),
            (
                Fault::StoppedScanLeavesOutASubject {
                    after_a_live_commit: true,
                },
                "the stopped handle's whole scan of Subject equals the live handle's after the live write",
            ),
            (
                Fault::SummaryComparesSignedTimes,
                "the summary of a source that extends another's name leaves the other's events out",
            ),
            (
                Fault::PagesLeaveOutOldIds(RecordKind::Event),
                "pending events of a correlation id come in key order",
            ),
            (
                Fault::PagesLeaveOutOldIds(RecordKind::Wait),
                "open waits of a task come in key order",
            ),
            (
                Fault::PagesReturnAnEarlierBody,
                "pending events of a correlation id come in key order",
            ),
            (
                Fault::PagesPinTheirFirstPage,
                "a continuation page leaves out a match the other handle settled after the first page",
            ),
            (
                Fault::FencedMarkLeavesTheReads,
                "an event whose mark was refused keeps its reads",
            ),
            (
                Fault::InvalidAppliesTheRest,
                "an invalid transaction applies nothing",
            ),
            (
                Fault::SubjectScanOrdersByDraw,
                "a scan of Subject returns each key once, in key order",
            ),
            (
                Fault::CorrelationHalvesAPageUnderTheLargestLimit,
                "pages of 33, each last record settled before the next page, hold every record once",
            ),
            (
                Fault::StoppedReadsThroughAsExclusive,
                "the stopped handle answers every read as the live handle does",
            ),
            (
                Fault::StoppedReadsOnlyThrough(DueIndex::ClaimableFrom),
                "the stopped handle's whole due walk equals the live handle's: ClaimableFrom",
            ),
            (
                Fault::StoppedReadsOnlyThrough(DueIndex::OpenWaitDeadline),
                "the stopped handle's whole due walk equals the live handle's: OpenWaitDeadline",
            ),
            (
                Fault::StoppedReadsOnlyThrough(DueIndex::AtRestartBound),
                "the stopped handle's whole due walk equals the live handle's: AtRestartBound",
            ),
        ];
        for (fault, rule) in cases {
            let text = refusal_of(fault);
            assert!(
                text.contains(rule),
                "the refusal of {fault:?} names the rule: {text}"
            );
        }
    }

    #[test]
    fn the_second_suite_catches_a_wrong_read_of_a_task_s_row_or_page() {
        for (fault, rule) in [
            (Fault::DueTasksPassesItsLimit, "due_tasks pairs the page"),
            (Fault::DueTasksPassesItsTime, "due_tasks pairs the page"),
            (Fault::DueTasksTakesAnIndexOfWaits, "an index of waits"),
            (Fault::TaskRowLosesTheRow, "task_row answers the row of get"),
        ] {
            let text = refusal_of(fault);
            assert!(text.contains(rule), "{fault:?}: {text}");
        }
    }

    #[test]
    fn the_second_suite_catches_a_wrong_pending_of() {
        let cases = [
            (Fault::PendingSortsDownward, PENDING_ORDER),
            (Fault::PendingKeepsTheCursorRow, PENDING_CURSOR),
            (Fault::WithEndsPastAnUnstoredKey, PENDING_CURSOR),
            (Fault::PendingPassesTheLimit, PENDING_LIMIT),
            (
                Fault::WithHalvesAPendingPageUnderTheLargestLimit,
                PENDING_LIMIT,
            ),
            (Fault::PendingLosesTheTask, PENDING_TASK),
            (Fault::PendingLosesTheCorrelation, PENDING_CORRELATION),
            (Fault::PendingTakesTheFirstCompartment, PENDING_COMPARTMENT),
            (Fault::PendingKeepsEveryStatusPastACursor, PENDING_LEFT),
            (Fault::PendingAddsAnotherSource, PENDING_EQUAL),
            (Fault::StoppedKeepsItsFirstPendingPage, PENDING_HANDLES),
            (Fault::WithEndsPastALeftEvent, PENDING_CURSOR),
            (Fault::PendingTakesARefusedPut, PENDING_HANDLES),
            (Fault::PendingKeepsEveryStatusOnAFirstPage, PENDING_EQUAL),
            (Fault::PendingTakesARefusedPutOnEveryHandle, PENDING_HANDLES),
            (Fault::OtherKeepsItsFirstPendingPage, PENDING_HANDLES),
            (Fault::PendingFoldsTheSourceCase, PENDING_EQUAL),
            (Fault::PendingKeepsItsFirstFields, PENDING_TASK),
            (Fault::PendingLosesATaskWithNoCorrelation, PENDING_TASK),
            (Fault::PendingMatchesASourcePrefix, PENDING_EQUAL),
            (Fault::PendingKeepsItsFirstSource, PENDING_EQUAL),
            (
                Fault::PendingRepeatsTheFirstCorrelation,
                PENDING_CORRELATION,
            ),
        ];
        for (fault, rule) in cases {
            let text = refusal_of(fault);
            assert!(
                text.contains(rule),
                "the refusal of {fault:?} names the rule: {text}"
            );
        }
    }

    #[test]
    #[should_panic(expected = "pending events of a source: a page holds its events in key order")]
    fn the_second_suite_catches_a_pending_page_that_repeats_its_first_row() {
        run_faulty(Fault::PendingRepeatsItsFirstRow);
    }

    #[test]
    #[should_panic(expected = "an event marked Handled between two pages is in no later page")]
    fn the_second_suite_catches_a_handled_event_in_a_later_page_of_the_largest_limit() {
        run_faulty(Fault::PendingKeepsEveryStatusPastACursorAtTheLargestLimit);
    }

    #[test]
    #[should_panic(expected = "the stopped handle refuses the put back with Unavailable")]
    fn the_second_suite_catches_a_stopped_handle_that_lands_a_put_of_an_event() {
        run_faulty(Fault::StoppedLandsAPutOfAnEvent);
    }

    #[test]
    fn the_default_pending_of_refuses_a_row_outside_its_entry() {
        let store = InMemoryRecordStore::new();
        let mut mint = Mint::new(Timestamp::from_millis(1_000), 1);
        let source = SourceId::new(&mint.text()).expect("a valid source");
        let mut of_source = || {
            let mut event = mint.event();
            event.delivery_id = delivery(source.as_str(), &mint.text());
            event
        };
        let mut events: Vec<super::Event> = (0..3).map(|_| of_source()).collect();
        let mut handled = of_source();
        handled.status = EventStatus::Handled;
        for event in &events {
            put_new(&store, &Record::Event(event.clone()));
        }
        events.sort_by_key(|event| event.id);
        let read = |planted, failure| {
            let defaulted = Defaulted {
                inner: &store,
                planted,
                failure,
            };
            defaulted.pending_of(&source, None, PageLimit::MAX)
        };
        let rows = events.iter().map(PendingEvent::of).collect();
        let rule = "the default body answers a page inside the entry as its rows";
        assert_eq!(read(None, None), Ok(rows), "{rule}");
        let failure = PortError::new(PortErrorKind::Unavailable, "records_with fails");
        let rule = "the default body answers the failure of records_with as it stands";
        assert_eq!(read(None, Some(failure.clone())), Err(failure), "{rule}");
        let outside = [
            Record::Event(mint.event()),
            Record::Event(handled),
            Record::Task(mint.task()),
        ];
        for planted in outside {
            let kind = read(Some(planted), None).map_err(|error| error.kind());
            let rule = "the default body fails a page that holds a row outside the entry";
            assert_eq!(kind, Err(PortErrorKind::OutcomeUnknown), "{rule}");
        }
    }

    #[test]
    fn the_default_task_reads_hand_on_a_failure_and_refuse_a_row_outside_the_index() {
        let (store, at) = (InMemoryRecordStore::new(), Timestamp::from_millis(1_000));
        let mut mint = Mint::new(at, 1);
        let page = |store: &dyn RecordStore, index| {
            let all = Timestamp::from_millis(u64::MAX);
            store.due_tasks(index, all, None, PageLimit::MAX)
        };
        let (task, mut waiting) = (mint.task(), mint.task());
        put_new(&store, &Record::Task(task.clone()));
        let over = |planted, failure| Defaulted {
            inner: &store,
            planted,
            failure,
        };
        let failure = PortError::new(PortErrorKind::Unavailable, "a read fails");
        let failing = over(None, Some(failure.clone()));
        let waits = page(&failing, DueIndex::OpenWaitDeadline).map_err(|error| error.kind());
        assert_eq!(waits, Err(PortErrorKind::Refused), "ahead of any read");
        assert_eq!(failing.task_row(task.id), Err(failure.clone()));
        let claimable = DueIndex::ClaimableFrom;
        assert_eq!(page(&failing, claimable), Err(failure));
        waiting.state = TaskState::Waiting;
        let outside = over(Some(Record::Task(waiting)), None);
        let outside = page(&outside, claimable).map_err(|error| error.kind());
        assert_eq!(outside, Err(PortErrorKind::OutcomeUnknown));
    }

    #[test]
    fn the_second_suite_catches_a_wrong_indexed_or_due_read() {
        let children =
            "children of a task come in key order and equal a filter of scan through index_entries";
        let cases = [
            (Fault::ChildOfLeavesOutALeasedRunningChild, children),
            (Fault::ChildOfHoldsTheParent, children),
            (
                Fault::DueTakesARefusedPut(DueIndex::ClaimableFrom),
                "tasks claimable from a time: a refused commit changes no indexed read",
            ),
            (
                Fault::DueTakesARefusedPut(DueIndex::OpenWaitDeadline),
                "open waits due at a time: a refused commit changes no indexed read",
            ),
            (
                Fault::DueTakesARefusedPut(DueIndex::AtRestartBound),
                "tasks at the restart bound from a time: a refused commit changes no indexed read",
            ),
            (
                Fault::WithDropsAMovedOperation,
                "operations of a task: a record that moves is read under its new entry after that commit",
            ),
            (
                Fault::DueLeavesOutTasksCreatedPastThrough,
                "claimable tasks: a walk through 1099511627777 in pages of 64 equals a filter of scan in time order",
            ),
        ];
        for (fault, rule) in cases {
            let text = refusal_of(fault);
            assert!(
                text.contains(rule),
                "the refusal of {fault:?} names the rule: {text}"
            );
        }
    }

    #[test]
    fn the_second_suite_catches_a_live_due_read_of_one_time_alone_at_the_restart_bound() {
        let inner = InMemoryRecordStore::new();
        inner.set(Timestamp::from_millis(1_000));
        let (worker, stopped) = (inner.worker(), inner.worker());
        stopped.kill_after(0);
        let fault = Fault::StoppedReadsOnlyThrough(DueIndex::AtRestartBound);
        let live = Faulty::new(&inner, fault);
        let call = AssertUnwindSafe(|| conformance_indexed(&live, &worker, &stopped, 1));
        let refusal = std::panic::catch_unwind(call).expect_err("the suite refuses the store");
        let text = refusal
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        let rule = "tasks at the restart bound: a walk through 1099511627775 in pages of 64 equals a filter of scan in time order";
        assert!(text.contains(rule), "the refusal names the rule: {text}");
    }

    #[test]
    #[should_panic(
        expected = "results of a finding come in key order and equal a filter of scan through index_entries"
    )]
    fn the_second_suite_catches_a_result_read_that_holds_a_claimed_claim() {
        run_faulty(Fault::WithReadsResultOfAClaimedClaim);
    }

    #[test]
    #[should_panic(
        expected = "records_with over a time entry returns the records at exactly that time"
    )]
    fn the_second_suite_catches_a_time_entry_read_through_its_time() {
        run_faulty(Fault::WithReadsThroughATime);
    }

    #[test]
    #[should_panic(
        expected = "tasks at the restart bound: records_with over a time entry returns the records at exactly that time, in key order"
    )]
    fn the_second_suite_catches_a_read_at_the_restart_bound_that_takes_a_task_one_grant_below_it() {
        run_faulty(Fault::WithTakesATaskOneGrantBelowTheBound);
    }

    #[test]
    #[should_panic(expected = "a cursor of an earlier kind starts at the first match")]
    fn the_second_suite_catches_a_cursor_compared_by_key_bytes_across_kinds() {
        run_faulty(Fault::WithComparesKeyBytes);
    }

    #[test]
    #[should_panic(expected = "a cursor of a later kind returns no record")]
    fn the_second_suite_catches_a_page_past_a_cursor_of_a_later_kind() {
        run_faulty(Fault::WithReadsPastALaterKindCursor);
    }

    #[test]
    #[should_panic(expected = "records_with over a landed entry agrees with its paged read")]
    fn the_second_suite_catches_records_with_that_drops_the_landed_entries() {
        run_faulty(Fault::WithDropsLandedEntries);
    }

    #[test]
    #[should_panic(
        expected = "the read holds the records that were not settled, and no settled one"
    )]
    fn the_second_suite_catches_a_put_that_leaves_an_index_entry_stale() {
        run_faulty(Fault::WithKeepsAStaleEntry);
    }

    #[test]
    #[should_panic(
        expected = "tasks claimable from a time come in key order and equal a filter of scan through index_entries"
    )]
    fn the_second_suite_catches_a_time_entry_that_ends_after_one_page() {
        run_faulty(Fault::WithCapsATimeEntryAtOnePage);
    }

    #[test]
    #[should_panic(expected = "a refused commit changes no indexed read")]
    fn the_second_suite_catches_a_refused_put_that_keeps_its_index_entry() {
        run_faulty(Fault::WithKeepsARefusedEntry);
    }

    #[test]
    #[should_panic(expected = "a record leaves the read in the commit that changes its entry")]
    fn the_second_suite_catches_a_first_page_kept_across_another_handles_commit() {
        run_faulty(Fault::WithKeepsItsFirstPage);
    }

    #[test]
    #[should_panic(expected = "the other records stay in the read when one leaves")]
    fn the_second_suite_catches_a_row_hidden_while_another_is_out_of_its_entry() {
        run_faulty(Fault::WithHidesARowBesideALeave);
    }

    #[test]
    #[should_panic(expected = "keys past `after`")]
    fn the_second_suite_catches_a_source_read_that_ignores_its_cursor() {
        run_faulty(Fault::SourceIgnoresTheCursor);
    }

    #[test]
    #[should_panic(expected = "Source: each page of 1 equals the same slice of a filter of scan")]
    fn the_second_suite_catches_a_source_read_that_drops_a_failed_cursor() {
        run_faulty(Fault::SourceDropsAFailedCursor);
    }

    #[test]
    #[should_panic(expected = "Source: an unstored source key bounds the page")]
    fn source_rules_reject_a_required_stored_bound() {
        run_faulty(Fault::SourceRequiresAStoredBound);
    }

    #[test]
    #[should_panic(expected = "Source: a cursor update preserves every other source row")]
    fn source_rules_reject_an_update_that_drops_another_cursor() {
        run_faulty(Fault::SourceUpdateDropsAnotherCursor);
    }

    #[test]
    #[should_panic(expected = "Source: an unstored source key bounds the page")]
    fn source_rules_reject_a_stored_cursor_that_a_read_by_key_hides() {
        let store = InMemoryRecordStore::new();
        let (worker, stopped) = (store.worker(), store.worker());
        stopped.kill_after(0);
        let zero = Timestamp::from_millis(0);
        // `source_holds_its_rules` draws `SOURCE_CURSORS` cursors and then its stem, and `ahead` repeats those draws.
        let mut ahead = Mint::new(zero, 1);
        for _ in 0..super::SOURCE_CURSORS {
            ahead.record(RecordKind::SourceCursor, false);
        }
        let stem = ahead.ascii();
        let unstored = super::source_id(&format!("{stem}aZ!"));
        let Record::SourceCursor(mut cursor) = ahead.record(RecordKind::SourceCursor, false) else {
            unreachable!("the builder builds a cursor")
        };
        cursor.source = unstored;
        let hidden = Record::SourceCursor(cursor);
        put_new(&store, &hidden);
        let faulty = Faulty {
            stray: Some(hidden.key()),
            ..Faulty::new(&store, Fault::GetHidesAKey)
        };
        let rule = "the read by key hides the stored cursor";
        assert_eq!(faulty.get(&hidden.key()), Ok(None), "{rule}");
        source_holds_its_rules(&faulty, &worker, &stopped, &mut Mint::new(zero, 1));
        let drawn = Key::SourceCursor(super::source_id(&format!("{stem}aZ~")));
        let rule = "`ahead` repeats the draws that `source_holds_its_rules` makes up to its stem";
        assert!(matches!(store.get(&drawn), Ok(Some(_))), "{rule}");
    }

    #[test]
    #[should_panic(expected = "keeps it in the read, read before any scan")]
    fn the_second_suite_catches_source_rows_kept_until_a_scan() {
        run_faulty(Fault::SourceKeepsRowsUntilAScan);
    }

    #[test]
    #[should_panic(expected = "keeps it in the read, read before any scan")]
    fn the_second_suite_catches_a_source_row_that_loses_a_change_of_its_failure_alone() {
        run_faulty(Fault::SourceKeepsARowWhoseFailureAloneChanged);
    }

    #[test]
    #[should_panic(
        expected = "Source: after a put, the stopped handle pages the changed cursor as the live handle does"
    )]
    fn the_second_suite_catches_a_stopped_handle_that_keeps_its_source_rows() {
        run_faulty(Fault::StoppedKeepsSourceBodies);
    }

    #[test]
    #[should_panic(
        expected = "Source: the stopped handle pages the cursors as the live handle does"
    )]
    fn the_second_suite_catches_a_stopped_handle_that_ends_source_at_its_first_page() {
        run_faulty(Fault::StoppedEndsSourceAtItsFirstPage);
    }

    #[test]
    #[should_panic(
        expected = "Source: after a put, the stopped handle's pages at the largest limit equal the live handle's"
    )]
    fn the_second_suite_catches_a_stopped_handle_that_ends_source_at_the_largest_limit() {
        run_faulty(Fault::StoppedEndsSourceAtTheLargestLimit);
    }

    #[test]
    #[should_panic(
        expected = "Source: after a new cursor lands, the stopped handle pages it as the live handle does"
    )]
    fn the_second_suite_catches_a_stopped_handle_that_freezes_its_source_keys_at_its_stop() {
        run_faulty(Fault::StoppedFreezesSourceKeysAtItsStop);
    }

    /// The first of the three puts on the changed cursor moves its position alone.
    #[test]
    #[should_panic(expected = "keeps it in the read, read before any scan")]
    fn the_second_suite_catches_a_source_row_that_loses_a_change_of_its_position_alone() {
        run_faulty(Fault::SourceLosesAChangeOfOnly(Lone::Position));
    }

    /// The second of the three puts sets the cursor's check alone.
    #[test]
    #[should_panic(expected = "keeps it in the read, read before any scan")]
    fn the_second_suite_catches_a_source_row_that_loses_a_change_of_its_check_alone() {
        run_faulty(Fault::SourceLosesAChangeOfOnly(Lone::Check));
    }

    /// The third of the three puts gives a failure to a cursor that held none, so the row before it and the
    /// row behind it differ in the failure.
    #[test]
    #[should_panic(expected = "keeps it in the read, read before any scan")]
    fn the_second_suite_catches_a_source_row_that_loses_the_first_failure_of_its_cursor() {
        run_faulty(Fault::SourceLosesAChangeOfOnly(Lone::Failure));
    }

    /// The stopped handle's walks take a limit of more than half the page bound and under the largest.
    #[test]
    #[should_panic(
        expected = "Source: the stopped handle pages the cursors as the live handle does"
    )]
    fn the_second_suite_catches_a_stopped_handle_that_cuts_a_source_page_to_half_the_bound() {
        run_faulty(Fault::SourceHalvesAPageUnderTheLargestLimit);
    }

    /// The slices rule walks one limit of more than half the page bound and under the largest.
    #[test]
    #[should_panic(expected = "Source: each page of 33 equals the same slice of a filter of scan")]
    fn source_slices_reject_a_page_under_the_largest_limit_cut_to_half_the_bound() {
        let inner = InMemoryRecordStore::new();
        let mut mint = Mint::new(Timestamp::from_millis(0), 1);
        for _ in 0..=PAGE_BOUND / 2 {
            put_new(&inner, &mint.record(RecordKind::SourceCursor, false));
        }
        let expected = scan(&inner, RecordKind::SourceCursor);
        let store = Faulty::new(&inner, Fault::SourceHalvesAPageUnderTheLargestLimit);
        source_pages_are_slices(&store, &PagedRead::With(IndexEntry::Source), &expected);
    }

    /// The stopped handle reads first behind the put that moves the cursor's position.
    #[test]
    #[should_panic(
        expected = "Source: after a put, the stopped handle pages the changed cursor as the live handle does"
    )]
    fn the_second_suite_catches_a_stopped_handle_that_reads_a_position_once_the_live_handle_has() {
        run_faulty(Fault::StoppedReadsAPositionOnceItsPeerHas);
    }

    /// The source rule's fixture on a scratch store: four cursors past a full page, a failure on every third,
    /// one cursor committed between two pages, and one failure set by the last of the three puts.
    #[test]
    fn the_source_fixture_stores_the_bound_plus_four_cursors_and_a_failure_on_every_third() {
        let store = InMemoryRecordStore::new();
        let (worker, stopped) = (store.worker(), store.worker());
        stopped.kill_after(0);
        let mut mint = Mint::new(Timestamp::from_millis(0), 1);
        source_holds_its_rules(&store, &worker, &stopped, &mut mint);
        let cursors = scan(&store, RecordKind::SourceCursor);
        assert_eq!(cursors.len(), PAGE_BOUND + 4 + 1);
        let failed = |row: &&Versioned| match row.record() {
            Record::SourceCursor(cursor) => cursor.last_failure.is_some(),
            _ => false,
        };
        let failed = cursors.iter().filter(failed).count();
        assert_eq!(failed, (PAGE_BOUND + 4).div_ceil(3) + 1);
    }

    #[test]
    fn indexed_fixture_accepts_a_stored_zero_task_id() {
        let store = InMemoryRecordStore::new();
        let stopped = store.worker();
        stopped.kill_after(0);
        let mut mint = Mint::new(Timestamp::from_millis(0), 0);
        let mut task = mint.task();
        task.id = TaskId::from_bytes([0; 16]);
        let record = Record::Task(task);
        put_new(&store, &record);
        conformance_indexed(&store, &store.worker(), &stopped, 1);
        holds(&store, &record, 1, "the existing task stays unchanged");
    }

    #[test]
    fn indexed_fixture_accepts_a_stored_source_name_of_the_largest_length() {
        let store = InMemoryRecordStore::new();
        let stopped = store.worker();
        stopped.kill_after(0);
        let mut mint = Mint::new(Timestamp::from_millis(0), 0);
        let Record::SourceCursor(mut cursor) = mint.record(RecordKind::SourceCursor, false) else {
            unreachable!("the builder builds a cursor")
        };
        cursor.source = super::source_id(&"\u{10ffff}".repeat(64));
        let record = Record::SourceCursor(cursor);
        put_new(&store, &record);
        conformance_indexed(&store, &store.worker(), &stopped, 1);
        holds(&store, &record, 1, "the existing cursor stays unchanged");
    }

    #[test]
    fn indexed_fixture_preserves_matches_across_colliding_runs() {
        let store = InMemoryRecordStore::new();
        let (worker, stopped) = (store.worker(), store.worker());
        stopped.kill_after(0);
        conformance_indexed(&store, &worker, &stopped, 1);
        let existing: Vec<_> = [RecordKind::Task, RecordKind::Wait]
            .into_iter()
            .flat_map(|kind| scan(&store, kind))
            .collect();
        conformance_indexed(&store, &worker, &stopped, 1 + (1 << 22));
        for row in existing {
            holds(
                &store,
                row.record(),
                row.version(),
                "prior rows stay unchanged",
            );
        }
    }

    #[test]
    fn indexed_fixture_stores_the_bound_plus_four_matches() {
        let store = InMemoryRecordStore::new();
        let mut mint = Mint::new(Timestamp::from_millis(0), 1);
        for read in equal_reads(&mut mint)
            .into_iter()
            .chain(exact_time_reads(&store, &mut mint))
        {
            let selector = PagedRead::With(read.entry.clone());
            equal_read_holds_its_rules(&store, &store.worker(), read, mint.task().id);
            assert_eq!(filtered_scan(&store, &selector).len(), PAGE_BOUND + 4);
        }
    }

    fn run_leave_rule(fault: Fault, place: fn(usize) -> usize) {
        let inner = InMemoryRecordStore::new();
        inner.set(Timestamp::from_millis(1_000));
        let worker = inner.worker();
        let mut mint = Mint::new(Timestamp::from_millis(1_000), 1);
        let EqualRead {
            name,
            entry,
            candidates,
            misses,
        } = waits_of_a_task(&mut mint);
        let others: Vec<Record> = misses.iter().map(|(record, _)| record.clone()).collect();
        let foreign = others
            .iter()
            .map(Record::key)
            .find(|key| key.kind() == entry.kind())
            .expect("a miss of the entry's kind");
        let paged = land_paged(&inner, PagedRead::With(entry), candidates, &others, foreign);
        let key = paged.rows[place(paged.rows.len())].record().key();
        let faulty = Faulty {
            stray: Some(key),
            ..Faulty::new(&inner, fault)
        };
        leaves_in_the_commit_that_changes_it(&faulty, &worker, &paged, name);
    }

    #[test]
    fn the_leave_rule_passes_the_in_memory_store() {
        run_leave_rule(Fault::WithKeepsARefusedEntry, |rows| rows / 2);
    }

    #[test]
    #[should_panic(expected = "the read holds every fixture record before one leaves")]
    fn the_second_suite_catches_a_walk_that_leaves_out_a_fixture_record() {
        run_leave_rule(Fault::WithLeavesOutAKey, |_| 0);
    }

    #[test]
    #[should_panic(expected = "the read by key returns the fixture's middle record")]
    fn the_second_suite_catches_a_read_by_key_that_returns_another_body() {
        run_leave_rule(Fault::GetChangesTheBodyOfAKey, |rows| rows / 2);
    }

    #[test]
    #[should_panic(expected = "the read holds the fixture's middle record at its stored version")]
    fn the_second_suite_catches_a_walk_that_returns_another_version_of_a_record() {
        run_leave_rule(Fault::WithReturnsAnotherVersionOfAKey, |rows| rows / 2);
    }

    fn waits_with_a_miss_on(place: usize) -> EqualRead {
        let mut mint = Mint::new(Timestamp::from_millis(1_000), 1);
        let mut read = waits_of_a_task(&mut mint);
        read.candidates.sort_by_key(Record::key);
        let mut miss = read.candidates[place].clone();
        if let Record::Wait(wait) = &mut miss {
            wait.task = super::nobody();
        }
        read.misses = vec![(miss, "a wait of another task on a match's key")];
        read
    }

    fn land_a_miss_on(place: usize) {
        let store = InMemoryRecordStore::new();
        let read = waits_with_a_miss_on(place);
        let others = [read.misses[0].0.clone()];
        let (entry, foreign) = (PagedRead::With(read.entry), others[0].key());
        land_paged(&store, entry, read.candidates, &others, foreign);
    }

    fn judge_a_miss_on(place: usize) {
        let store = InMemoryRecordStore::new();
        let read = waits_with_a_miss_on(place);
        equal_read_holds_its_rules(&store, &store.worker(), read, super::nobody());
    }

    #[test]
    #[should_panic(expected = "record of the read's kind lies inside the first full page")]
    fn a_paged_fixture_refuses_a_miss_on_its_first_match() {
        land_a_miss_on(0);
    }

    #[test]
    #[should_panic(expected = "record of the read's kind lies inside the first full page")]
    fn a_paged_fixture_refuses_a_miss_on_the_last_match_of_its_first_page() {
        // `land_paged` removes the candidate at index 1 as `gap`, so index `PAGE_BOUND` of the sorted candidates is index
        // `PAGE_BOUND - 1` of `matching`, the last match of the first full page.
        land_a_miss_on(PAGE_BOUND);
    }

    #[test]
    #[should_panic(expected = "a miss of the entry's kind between two matches")]
    fn an_equality_fixture_refuses_a_miss_on_its_first_match() {
        judge_a_miss_on(0);
    }

    #[test]
    #[should_panic(expected = "a miss of the entry's kind between two matches")]
    fn an_equality_fixture_refuses_a_miss_on_its_last_match() {
        judge_a_miss_on(super::EQUALITY_CANDIDATES - 2);
    }

    #[test]
    #[should_panic(
        expected = "open waits by deadline: a record at or before `through` is returned"
    )]
    fn the_second_suite_catches_a_store_that_loses_a_wait_of_the_largest_deadline() {
        run_faulty(Fault::LosesAWaitOfTheLargestDeadline);
    }

    #[test]
    #[should_panic(
        expected = "a record whose time stays returns once in a walk across another commit"
    )]
    fn a_due_walk_across_a_commit_catches_a_first_page_without_its_least_row() {
        let inner = InMemoryRecordStore::new();
        let mut mint = Mint::new(Timestamp::from_millis(1_000), 1);
        let due = super::due_fixture(&mut mint, DueIndex::OpenWaitDeadline);
        super::lands(&inner, super::put_all(&due.matches), "the matches land");
        let store = Faulty::new(&inner, Fault::DueFirstPageLeavesOutItsLeastRow);
        let (other, matches) = (inner.worker(), &due.matches);
        super::due_walk_crosses_a_commit(&store, &other, due.index, due.name, matches);
    }

    #[test]
    #[should_panic(
        expected = "a page of a due read holds pairs past `after`, in time order and then key order"
    )]
    fn the_second_suite_catches_a_time_read_ordered_by_key() {
        run_faulty(Fault::DueOrdersByKey);
    }

    #[test]
    #[should_panic(expected = "equals a filter of scan in time order")]
    fn the_second_suite_catches_a_time_read_that_consults_the_store_clock() {
        run_faulty(Fault::DueReadsTheClock);
    }

    #[test]
    #[should_panic(expected = "a due cursor of another kind follows Key's order within its time")]
    fn the_second_suite_catches_a_due_cursor_compared_by_key_bytes_across_kinds() {
        run_faulty(Fault::DueComparesKeyBytesAcrossKinds);
    }

    #[test]
    #[should_panic(expected = "a page after a pair that was never stored starts at the next pair")]
    fn the_second_suite_catches_a_due_read_that_needs_a_stored_pair() {
        run_faulty(Fault::DueNeedsAStoredPair);
    }

    #[test]
    #[should_panic(expected = "a record that leaves the index in a commit is left out after it")]
    fn the_second_suite_catches_a_due_read_that_keeps_a_record_that_left() {
        run_faulty(Fault::DueKeepsARecordThatLeft);
    }

    #[test]
    #[should_panic(expected = "a record whose time moves is read at its new time after the commit")]
    fn the_second_suite_catches_a_due_read_that_keeps_a_moved_record_at_its_old_time() {
        run_faulty(Fault::DueKeepsAMovedRecordAtItsOldTime);
    }

    #[test]
    #[should_panic(
        expected = "a continuation after another handle's commit returns each record as that commit left it"
    )]
    fn the_second_suite_catches_a_due_continuation_from_the_state_of_its_first_page() {
        run_faulty(Fault::DueContinuesFromItsFirstPage);
    }

    #[test]
    #[should_panic(
        expected = "a continuation after another handle's commit equals a filter of scan past its cursor"
    )]
    fn the_second_suite_catches_a_due_continuation_that_drops_a_moved_record() {
        run_faulty(Fault::DueContinuationDropsAMovedRecord);
    }

    #[test]
    #[should_panic(
        expected = "a continuation after another handle's commit returns each record as that commit left it"
    )]
    fn the_second_suite_catches_a_due_read_from_a_view_that_a_scan_refreshes() {
        run_faulty(Fault::DueKeepsItsViewUntilAScan);
    }

    #[test]
    #[should_panic(expected = "a record leaves the read in the commit that changes its entry")]
    fn the_second_suite_catches_first_pages_kept_until_a_scan() {
        run_faulty(Fault::WithKeepsFirstPagesUntilAScan);
    }

    #[test]
    #[should_panic(expected = "the stopped handle answers every read as the live handle does")]
    fn the_second_suite_catches_a_stopped_handle_that_answers_no_due_read() {
        run_faulty(Fault::StoppedLosesTheDueRead);
    }

    #[test]
    #[should_panic(expected = "a due read answers")]
    fn the_second_suite_catches_a_stopped_handle_that_refuses_a_due_read() {
        run_faulty(Fault::StoppedRefusesTheDueRead);
    }

    #[test]
    #[should_panic(
        expected = "a due read's cursor is exclusive: the cursor's pair is not returned again"
    )]
    fn the_second_suite_catches_a_cursor_that_repeats_a_row() {
        run_faulty(Fault::DueRepeatsTheCursorRow);
    }

    #[test]
    #[should_panic(expected = "a due read returns no record past `through`")]
    fn the_second_suite_catches_claimable_from_stored_at_the_expiry() {
        run_faulty(Fault::DueClaimableAtTheExpiry);
    }

    #[test]
    #[should_panic(expected = "the stopped handle answers every read as the live handle does")]
    fn the_second_suite_catches_a_stopped_handle_that_answers_no_indexed_read() {
        run_faulty(Fault::StoppedLosesTheNewReads);
    }

    #[test]
    fn the_in_memory_source_read_holds_the_cursor_of_the_least_name() {
        let store = InMemoryRecordStore::new();
        let zero = Timestamp::from_millis(0);
        let mut mint = Mint::new(zero, 1);
        let mut cursor = |name: &str| {
            let Record::SourceCursor(mut cursor) = mint.record(RecordKind::SourceCursor, false)
            else {
                unreachable!("the builder builds a cursor")
            };
            cursor.source = super::source_id(name);
            Record::SourceCursor(cursor)
        };
        let (least, next) = (cursor("\0"), cursor("a"));
        let scope = mint.record(RecordKind::Scope, false);
        let landed = [&least, &next, &scope]
            .into_iter()
            .fold(Transaction::new(), |all, record| {
                all.put(record.clone(), Expect::Absent)
            });
        assert_eq!(store.commit(landed), Ok(()), "the cursors and a scope land");
        let rows = [Versioned::new(least.clone(), 1), Versioned::new(next, 1)];
        let (earlier, later) = super::cursors_of_other_kinds();
        let limit = PageLimit::MAX;
        let read = |after: Option<&Key>| store.records_with(&IndexEntry::Source, after, limit);
        let rule =
            "a first page and the page behind a cursor of an earlier kind start at the least name";
        for after in [None, Some(&earlier), Some(&scope.key())] {
            assert_eq!(read(after), Ok(rows.to_vec()), "{rule}: after {after:?}");
        }
        let rule = "the page behind the least name holds the cursors past it";
        assert_eq!(read(Some(&least.key())), Ok(rows[1..].to_vec()), "{rule}");
        let rule = "the page behind a cursor of a later kind holds none";
        assert_eq!(read(Some(&later)), Ok(Vec::new()), "{rule}");
    }

    #[test]
    fn the_in_memory_reads_start_at_the_least_key_of_their_kind() {
        let store = InMemoryRecordStore::new();
        let zero = Timestamp::from_millis(0);
        let mut mint = Mint::new(zero, 1);
        let least = CorrelationId::mint(zero, 0).expect("an id time inside the id range");
        let task = mint.task().id;
        let mut event = mint.event();
        event.id = EventId::mint(zero, 0).expect("an id time inside the id range");
        event.correlation_id = Some(least);
        let mut wait = wait_of(&mut mint, task, WaitState::Open);
        wait.correlation_id = least;
        let (pending, open) = (Record::Event(event.clone()), Record::Wait(wait));
        let both = Transaction::new()
            .put(pending.clone(), Expect::Absent)
            .put(open.clone(), Expect::Absent);
        assert_eq!(store.commit(both), Ok(()), "the least keys land");
        let (pending, open) = (Versioned::new(pending, 1), Versioned::new(open, 1));
        let limit = PageLimit::MAX;
        let rule = "a read finds the record under the least key of its kind";
        let found = store.event_by_delivery(&event.delivery_id);
        assert_eq!(found, Ok(Some(pending.clone())), "{rule}");
        let summary = store.pending_event_summary(event.delivery_id.source());
        assert_eq!(
            summary,
            Ok(PendingSummary {
                count: 1,
                oldest: Some(zero)
            }),
            "{rule}"
        );
        let events = store.pending_events_by_correlation(least, None, limit);
        assert_eq!(events, Ok(vec![pending]), "{rule}");
        let waits = store.open_waits_of_task(task, None, limit);
        assert_eq!(waits, Ok(vec![open]), "{rule}");
    }
}
