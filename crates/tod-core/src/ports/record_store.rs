//! The kernel reads and commits every record through `RecordStore`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Bound;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{
    Alias, Authority, Budget, CancelRule, Claim, ClaimId, ClaimState, CommitId, CompartmentId,
    ContentHash, CorrelationId, Cost, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event,
    EventId, EventKind, EventStatus, EvidenceRef, FencingToken, GoalVersion, InstructionVersion,
    IntakeFailure, Key, Link, LinkId, LinkKind, Locator, ModelVersion, Note, NoteId, Operation,
    OperationId, OperationState, Origin, PayloadRef, Position, Receipt, RunId, SchemaVersion,
    Scope, ScopeId, Serves, SourceCursor, SourceId, Statement, Subject, SubjectId, SubjectKind,
    Task, TaskId, TaskState, TextError, Timestamp, TraceEntry, TraceId, TraceKind, Trigger, Wait,
    WaitState, WorkerId,
};

/// The most guards and puts that one transaction holds, counted together.
pub const TRANSACTION_BOUND: usize = 64;

/// The most records one page of a paged read returns.
pub const PAGE_BOUND: usize = TRANSACTION_BOUND;

/// A commit that returns `Ok(())` on one handle is visible to every later read and commit on every handle of the
/// same store. Readings of `now` on one handle never decrease. After a commit returns `Ok(())`, every `now` call
/// that starts later, on any handle, returns at least every reading the committing handle took before the commit.
/// A store that outlives its process makes a commit visible to any read or later commit judgment, and returns
/// `Ok(())` for it, only once the whole commit survives a restart of that store.
///
/// Each indexed read returns exactly the records of its kind whose [`index_entries`] hold the wanted entry. Its
/// answer comes from one committed state that holds every commit completed, on any handle, before the read was
/// called. The store checks a later transaction's guards against the state at commit time. A paged read returns
/// the matching records whose key is greater than `after`, in key order, at most `limit` of them. `after` may
/// name a record that has left the read. A page shorter than its limit is the last one, and a caller asks for the
/// next page by passing the last key it got as `after`.
pub trait RecordStore: Send + Sync {
    /// The store clock returns nondecreasing timestamps. The kernel uses that clock for every timestamp it
    /// stores.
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

    /// [`IndexEntry::PendingCorrelation`] indexes `Pending` events by `correlation_id`.
    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError>;

    /// [`IndexEntry::OpenWaitTask`] indexes `Open` waits by `task`. A wait's key is its correlation id, which
    /// `after` names.
    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError>;

    /// `commit` judges the transaction and applies its puts in one atomic step against every other commit, so each
    /// guard and put expectation still holds when the puts land. An available store returns
    /// [`CommitError::Invalid`] when [`Transaction::is_valid`] returns `false` or when a put's record holds a
    /// `schema_version` other than the one the record constructors stamp, [`SchemaVersion::INITIAL`], then judges
    /// the guards in list order, then each put's expectation in list order, against the state before the commit,
    /// and returns the first failure. Each put stores the version [`Expect::next`] gives, so a put under `Version(u64::MAX)`
    /// conflicts even when its key holds that version. [`CommitError::Unavailable`] takes precedence over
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
}

impl RecordKind {
    /// `ALL` holds every kind in [`Key`] order.
    pub const ALL: [Self; 11] = [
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

/// The state a guard or a put requires of its key before the commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Expect {
    Absent,
    Version(u64),
}

impl Expect {
    /// `version` is the key's stored version, or `None` when the key is absent.
    #[must_use]
    pub const fn holds(self, version: Option<u64>) -> bool {
        match (self, version) {
            (Self::Absent, None) => true,
            (Self::Version(expected), Some(held)) => expected == held,
            _ => false,
        }
    }

    /// A put under `Absent` stores version 1. Under `Version(n)` with `n < u64::MAX`, it stores `n + 1`. At
    /// `Version(u64::MAX)`, `next` returns `None`.
    #[must_use]
    pub const fn next(self) -> Option<u64> {
        match self {
            Self::Absent => Some(1),
            Self::Version(version) => version.checked_add(1),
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
    /// A check or a put found its key in an unexpected state, or a put under `Version(u64::MAX)` found no later
    /// version to store.
    Conflict(Key),
    /// The fenced task is absent or holds a different fencing token.
    Fenced(TaskId),
    /// [`Transaction::is_valid`] returned `false`, or a put's record holds a `schema_version` other than
    /// the one the record constructors stamp, [`SchemaVersion::INITIAL`].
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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum IndexEntry {
    /// Every event holds its delivery entry; `Handled` events retain theirs.
    Delivery(DeliveryId),
    /// Only a `Pending` event holds a source entry.
    PendingSource(SourceId),
    /// Only a `Pending` event that carries a correlation id holds a correlation entry.
    PendingCorrelation(CorrelationId),
    /// Only an `Open` wait holds a task entry.
    OpenWaitTask(TaskId),
}

/// Indexed reads use `index_entries` to determine which records match.
#[must_use]
pub fn index_entries(record: &Record) -> Vec<IndexEntry> {
    match record {
        Record::Event(event) => {
            let mut entries = vec![IndexEntry::Delivery(event.delivery_id.clone())];
            if event.status == EventStatus::Pending {
                let source = event.delivery_id.source().clone();
                entries.push(IndexEntry::PendingSource(source));
                entries.extend(event.correlation_id.map(IndexEntry::PendingCorrelation));
            }
            entries
        }
        Record::Wait(wait) if wait.state == WaitState::Open => {
            vec![IndexEntry::OpenWaitTask(wait.task)]
        }
        Record::Wait(_)
        | Record::Scope(_)
        | Record::Task(_)
        | Record::Operation(_)
        | Record::TraceEntry(_)
        | Record::Subject(_)
        | Record::Link(_)
        | Record::Claim(_)
        | Record::SourceCursor(_)
        | Record::Note(_) => Vec::new(),
    }
}

fn schema_version(record: &Record) -> SchemaVersion {
    match record {
        Record::Scope(record) => record.schema_version,
        Record::Event(record) => record.schema_version,
        Record::Task(record) => record.schema_version,
        Record::Wait(record) => record.schema_version,
        Record::Operation(record) => record.schema_version,
        Record::TraceEntry(record) => record.schema_version,
        Record::Subject(record) => record.schema_version,
        Record::Link(record) => record.schema_version,
        Record::Claim(record) => record.schema_version,
        Record::SourceCursor(record) => record.schema_version,
        Record::Note(record) => record.schema_version,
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

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One lock covers the whole read, so its rows come from one state.
    fn indexed(&self, entry: &IndexEntry, after: Option<Key>, limit: usize) -> Vec<Versioned> {
        let state = self.lock();
        let start = after.map_or(Bound::Unbounded, Bound::Excluded);
        let rows = state.rows.range((start, Bound::Unbounded));
        let rows = rows.filter(|(_, row)| index_entries(row.record()).contains(entry));
        rows.take(limit).map(|(_, row)| row.clone()).collect()
    }
}

impl RecordStore for InMemoryRecordStore {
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
        let entry = IndexEntry::Delivery(delivery.clone());
        Ok(self.indexed(&entry, None, 1).pop())
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        let entry = IndexEntry::PendingSource(source.clone());
        let state = self.lock();
        let rows = state.rows.values();
        let rows = rows.filter(|row| index_entries(row.record()).contains(&entry));
        let times: Vec<Timestamp> = rows
            .filter_map(|row| match row.record() {
                Record::Event(event) => Some(event.created_at),
                _ => None,
            })
            .collect();
        let oldest = times.iter().min().copied();
        Ok(PendingSummary {
            count: times.len(),
            oldest,
        })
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

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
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
        for (key, row) in judge(&state.rows, transaction)? {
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
    if !transaction.is_valid() {
        return Err(CommitError::Invalid);
    }
    let known = |put: &Put| schema_version(&put.record) == SchemaVersion::INITIAL;
    if !transaction.puts.iter().all(known) {
        return Err(CommitError::Invalid);
    }
    let version = |key: &Key| rows.get(key).map(Versioned::version);
    for guard in &transaction.guards {
        match guard {
            Guard::Check(key, expect) => {
                if !expect.holds(version(key)) {
                    return Err(CommitError::Conflict(key.clone()));
                }
            }
            Guard::Fence(task, token) => {
                let row = rows.get(&Key::Task(*task)).map(Versioned::record);
                if !matches!(row, Some(Record::Task(held)) if held.fencing_token == *token) {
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
    /// Lists that repeat an entry out of sorted order expose a dropped entry, a changed order and a set.
    /// Texts at their length bound expose a cut text: those of 256 bytes hold ASCII alone, so they also
    /// hold 256 characters. Upper case and `É` expose case folding and a narrower character set. A space at
    /// each end, a line break and, in the statement, a NUL expose trimming and a text cut at a control
    /// character.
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
                    Record::Operation(_) | Record::SourceCursor(_) => return None,
                }
                Some(record)
            })
            .collect()
    }
}

/// `touched` preserves the record key while changing `created_at`.
fn touched(record: &Record) -> Record {
    let mut record = record.clone();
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
    };
    *created_at = Timestamp::from_millis(created_at.as_millis().wrapping_add(1));
    record
}

fn states_the_fixtures_leave_out(record: &Record) -> Vec<Record> {
    match record.clone() {
        Record::Task(task) => [TaskState::Waiting, TaskState::Done, TaskState::Cancelled]
            .map(|state| {
                Record::Task(Task {
                    state,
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
        assert_eq!(siblings.len(), 9, "nine kinds are keyed by an id");
        if reversed {
            siblings.reverse();
        }
        for (index, record) in siblings.iter().enumerate() {
            for later in &siblings[index..] {
                let rule = "a key is empty beside rows of other kinds with the same id bits";
                absent(store, later, rule);
                scans_none(store, later, rule);
            }
            put_new(store, record);
        }
        for record in &siblings {
            let rule = "a row keeps its record beside rows of other kinds with the same id bits";
            holds(store, record, 1, rule);
            scans(store, record, 1, rule);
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
    let over = [
        (put_all(&puts_only), &puts_only),
        (
            checks(Transaction::new(), TRANSACTION_BOUND + 1),
            &Vec::new(),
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

/// `other` is a second handle over the same records as `store`, and `stopped` a third handle over them that
/// refuses every commit. The suite mints every key, source, delivery key, correlation id and task id it reads by
/// from `store`'s clock and `run`, as [`conformance`] does. Callers use a unique `run` for each call across both
/// suites on the same store. `conformance_indexed` writes only under the minted keys, leaves its rows in the
/// store, and runs on one thread.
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
    let rule = "the store, the other handle and the stopped handle are three objects";
    assert!(distinct, "{rule}");
    let mut mint = Mint::new(store.now().expect("now answers"), run);
    event_found_by_delivery(store, other, &mut mint);
    least_key_wins_one_delivery(store, &mut mint);
    pending_summary_counts_one_source(store, &mut mint);
    let events = correlation_fixture(store, &mut mint);
    let waits = task_fixture(store, &mut mint);
    pending_events_come_in_key_order(store, &events);
    open_waits_come_in_key_order(store, &waits);
    settled_records_leave_their_reads(store, &mut mint);
    pages_hold_each_record_once(store, [&events, &waits]);
    unknown_schema_version_is_invalid(store, &mut mint);
    scan_orders_ids_of_two_times(store, &mut mint);
    now_after_a_commit_on_another_handle(store, other, &mut mint);
    stopped_handle_refuses_commits(store, stopped, &mut mint);
}

fn delivery(source: &str, key: &str) -> DeliveryId {
    let source = SourceId::new(source).expect("a valid source");
    DeliveryId::new(source, DeliveryKey::new(key).expect("a valid key"))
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

fn page_limit(limit: usize) -> PageLimit {
    PageLimit::new(limit).expect("a limit from 1 to the page bound")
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
    };
    *schema_version = version;
    record
}

fn wait_of(mint: &mut Mint, task: TaskId, state: WaitState) -> Wait {
    let id = CorrelationId::mint(mint.ids, mint.draw()).expect("an id time inside the id range");
    let (trigger, cancel) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let (scope, compartment, at) = (mint.scope, mint.compartment, mint.at);
    let mut wait = Wait::new(id, task, trigger, at, cancel, scope, compartment, at);
    wait.state = state;
    wait
}

struct Deliveries {
    stem: String,
    tail: String,
    shared: String,
    events: Vec<Event>,
}

/// The ids `("ab", "c")` and `("a", "bc")` join to one text, and the last two events share one delivery key
/// under the sources ending in `"ab"` and `"a"`. Each source includes the minted stem, and each key includes the
/// minted tail.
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
    let events = events.to_vec();
    Deliveries {
        stem,
        tail,
        shared,
        events,
    }
}

fn event_found_by_delivery(store: &dyn RecordStore, other: &dyn RecordStore, mint: &mut Mint) {
    let Deliveries {
        stem,
        tail,
        shared,
        events,
    } = delivery_fixture(mint);
    let records: Vec<Record> = events.iter().cloned().map(Record::Event).collect();
    lands(store, put_all(&records), "the delivery read's events land");
    for (event, record) in events.iter().zip(&records) {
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
        delivery(&mint.text(), &mint.text()),
    ];
    for delivery in &unknown {
        let rule = "an unknown delivery id finds no event";
        assert_eq!(by_delivery(other, delivery), None, "{rule}");
    }
}

fn least_key_wins_one_delivery(store: &dyn RecordStore, mint: &mut Mint) {
    let shared = delivery(&mint.text(), &mint.text());
    let mut events = [mint.event(), mint.event(), mint.event()];
    events.sort_by_key(|event| event.id);
    let [low, high, highest] = events.map(|mut event| {
        event.delivery_id = shared.clone();
        Record::Event(event)
    });
    put_new(store, &high);
    let rule = "the one event of a delivery id is found";
    let found = Some(Versioned::new(high.clone(), 1));
    assert_eq!(by_delivery(store, &shared), found, "{rule}");
    let rule = "the commit that stores a second event of one delivery id applies";
    lands(store, put(&low, Expect::Absent), rule);
    holds(store, &low, 1, rule);
    holds(
        store,
        &high,
        1,
        "the first event of the delivery id keeps its row",
    );
    let least = Some(Versioned::new(low, 1));
    let rule = "of two events with one delivery id the least key is returned";
    assert_eq!(by_delivery(store, &shared), least, "{rule}");
    let Record::Event(mut handled) = high else {
        unreachable!("the fixture holds events")
    };
    handled.status = EventStatus::Handled;
    let handled = Record::Event(handled);
    lands(
        store,
        put(&handled, Expect::Version(1)),
        "the greater key is put again",
    );
    let rule = "after a put of the greater key the least key is returned";
    assert_eq!(by_delivery(store, &shared), least, "{rule}");
    put_new(store, &highest);
    let rule = "after a third event of the delivery id the least key is returned";
    assert_eq!(by_delivery(store, &shared), least, "{rule}");
}

/// The first source's least-key pending event is newer than its oldest pending event, and its handled event is
/// older than both, which checks that the summary takes the minimum `created_at` among pending events of the
/// requested source. The second source's name starts with the first one's, which checks exact source matching.
fn summary_fixture(mint: &mut Mint) -> (SourceId, SourceId, Vec<Record>) {
    let source = mint.text();
    let extended = format!("{source}a");
    let plan = [
        (&source, EventStatus::Pending, 7_000),
        (&source, EventStatus::Pending, 3_000),
        (&source, EventStatus::Handled, 1_000),
        (&extended, EventStatus::Pending, 500),
        (&extended, EventStatus::Pending, 9_000),
    ];
    let mut events: Vec<Event> = plan.iter().map(|_| mint.event()).collect();
    events.sort_by_key(|event| event.id);
    let records = events
        .into_iter()
        .zip(plan)
        .map(|(mut event, (source, status, millis))| {
            event.delivery_id = delivery(source, &mint.text());
            event.status = status;
            event.created_at = Timestamp::from_millis(millis);
            Record::Event(event)
        })
        .collect();
    let source_id = |text: &str| SourceId::new(text).expect("a valid source");
    (source_id(&source), source_id(&extended), records)
}

fn pending_summary_counts_one_source(store: &dyn RecordStore, mint: &mut Mint) {
    let (source, extended, records) = summary_fixture(mint);
    let quiet = SourceId::new(&mint.text()).expect("a valid source");
    let rule = "a source with no event has a count of 0 and no time";
    assert_eq!(summary(store, &source), summary_of(0, None), "{rule}");
    lands(store, put_all(&records), "the summary's events land");
    let rule = "the summary counts one source's pending events with their least created_at";
    assert_eq!(
        summary(store, &source),
        summary_of(2, Some(3_000)),
        "{rule}"
    );
    let rule = "the summary of a source that extends another's name leaves the other's events out";
    assert_eq!(
        summary(store, &extended),
        summary_of(2, Some(500)),
        "{rule}"
    );
    let rule = "a source with no pending event has a count of 0 and no time";
    assert_eq!(summary(store, &quiet), summary_of(0, None), "{rule}");
}

#[derive(Clone, Copy)]
enum PagedRead {
    Correlation(CorrelationId),
    Task(TaskId),
}

impl PagedRead {
    const fn kind(self) -> RecordKind {
        match self {
            Self::Correlation(_) => RecordKind::Event,
            Self::Task(_) => RecordKind::Wait,
        }
    }

    const fn entry(self) -> IndexEntry {
        match self {
            Self::Correlation(id) => IndexEntry::PendingCorrelation(id),
            Self::Task(task) => IndexEntry::OpenWaitTask(task),
        }
    }

    #[track_caller]
    fn page(
        self,
        store: &dyn RecordStore,
        after: Option<&Record>,
        limit: PageLimit,
    ) -> Vec<Versioned> {
        let page = match (self, after) {
            (Self::Correlation(id), None) => store.pending_events_by_correlation(id, None, limit),
            (Self::Correlation(id), Some(Record::Event(event))) => {
                store.pending_events_by_correlation(id, Some(event.id), limit)
            }
            (Self::Task(task), None) => store.open_waits_of_task(task, None, limit),
            (Self::Task(task), Some(Record::Wait(wait))) => {
                store.open_waits_of_task(task, Some(wait.correlation_id), limit)
            }
            (_, Some(record)) => panic!("a paged read returned a {:?}", record.kind()),
        };
        page.expect("a paged read answers")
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

    fn reopened(record: &Record) -> Record {
        match record.clone() {
            Record::Event(event) => Record::Event(Event {
                status: EventStatus::Pending,
                ..event
            }),
            Record::Wait(wait) => Record::Wait(Wait {
                state: WaitState::Open,
                ..wait
            }),
            other => unreachable!(
                "a paged read holds events or waits, not a {:?}",
                other.kind()
            ),
        }
    }
}

/// One paged read's fixture: the records that match, sorted by key.
struct Paged {
    read: PagedRead,
    matching: Vec<Record>,
}

/// The fixture writes matching records out of key order alongside nonmatching records, and puts the middle
/// matching record a second time, so the read returns one record at store version 2.
fn land_paged(
    store: &dyn RecordStore,
    read: PagedRead,
    mut matching: Vec<Record>,
    others: &[Record],
) -> Paged {
    assert_eq!(
        matching.len(),
        PAGE_BOUND + 2,
        "the bound plus two records match"
    );
    matching.sort_by_key(Record::key);
    let mut order: Vec<&Record> = others.iter().chain(matching.iter().rev()).collect();
    let third = order.len() / 3;
    order.rotate_left(third);
    for batch in order.chunks(TRANSACTION_BOUND) {
        lands(
            store,
            put_all(batch.iter().copied()),
            "a paged read's fixture lands",
        );
    }
    let again = &matching[PAGE_BOUND / 2];
    lands(
        store,
        put(again, Expect::Version(1)),
        "a matching record is put a second time",
    );
    Paged { read, matching }
}

/// The fixture mints a nonmatching record after every eighth match, placing nonmatching keys both within a page
/// and between pages.
fn correlation_fixture(store: &dyn RecordStore, mint: &mut Mint) -> Paged {
    let mut correlation =
        || CorrelationId::mint(mint.ids, mint.draw()).expect("an id time inside the id range");
    let (id, elsewhere) = (correlation(), correlation());
    let source = mint.text();
    let (mut matching, mut others) = (Vec::new(), Vec::new());
    for index in 0..PAGE_BOUND + 2 {
        let mut event = mint.event();
        event.delivery_id = delivery(&source, &mint.text());
        event.correlation_id = Some(id);
        matching.push(Record::Event(event));
        if index % 8 == 3 {
            let mut miss = mint.event();
            match index / 8 % 3 {
                0 => (miss.correlation_id, miss.status) = (Some(id), EventStatus::Handled),
                1 => miss.correlation_id = Some(elsewhere),
                _ => {}
            }
            others.push(Record::Event(miss));
        }
    }
    let other_task = mint.task().id;
    let mut wait = wait_of(mint, other_task, WaitState::Open);
    wait.correlation_id = id;
    others.push(Record::Wait(wait));
    let paged = land_paged(store, PagedRead::Correlation(id), matching, &others);
    let source = SourceId::new(&source).expect("a valid source");
    let rule = "the summary counts past a page of pending events";
    let past = summary_of(PAGE_BOUND + 2, Some(mint.at.as_millis()));
    assert_eq!(summary(store, &source), past, "{rule}");
    paged
}

/// The fixture mints a nonmatching record after every eighth match, placing nonmatching keys both within a page
/// and between pages.
fn task_fixture(store: &dyn RecordStore, mint: &mut Mint) -> Paged {
    let task = mint.task();
    let other_task = mint.task().id;
    let misses = [
        WaitState::Completed,
        WaitState::TimedOut,
        WaitState::Cancelled,
    ];
    let (mut matching, mut others) = (Vec::new(), Vec::new());
    for index in 0..PAGE_BOUND + 2 {
        matching.push(Record::Wait(wait_of(mint, task.id, WaitState::Open)));
        if index % 8 == 3 {
            let miss = match index / 8 % 4 {
                3 => wait_of(mint, other_task, WaitState::Open),
                state => wait_of(mint, task.id, misses[state]),
            };
            others.push(Record::Wait(miss));
        }
    }
    let mut bound = mint.event();
    bound.task = Some(task.id);
    others.extend([Record::Event(bound), Record::Task(task.clone())]);
    land_paged(store, PagedRead::Task(task.id), matching, &others)
}

#[track_caller]
fn filtered_scan(store: &dyn RecordStore, read: PagedRead) -> Vec<Versioned> {
    let entry = read.entry();
    let rows = scan(store, read.kind()).into_iter();
    rows.filter(|row| index_entries(row.record()).contains(&entry))
        .collect()
}

/// With `settle`, the test checks that pagination resumes after the cursor record leaves the read.
/// `read_in_pages` returns the rows read and each settled record with the version its settling stored.
#[track_caller]
fn read_in_pages(
    store: &dyn RecordStore,
    read: PagedRead,
    limit: PageLimit,
    settle: bool,
) -> (Vec<Versioned>, Vec<Versioned>) {
    let (mut rows, mut settled) = (Vec::new(), Vec::new());
    let mut last: Option<Record> = None;
    for _ in 0..=4 * PAGE_BOUND {
        let page = read.page(store, last.as_ref(), limit);
        assert!(page.len() <= limit.get(), "a page holds at most its limit");
        let after = last.iter().map(Record::key);
        let keys: Vec<Key> = after
            .chain(page.iter().map(|row| row.record().key()))
            .collect();
        let rule = "a page holds keys past `after`, in key order";
        assert!(keys.windows(2).all(|pair| pair[0] < pair[1]), "{rule}");
        rows.extend(page.iter().cloned());
        let Some(tail) = page.last().filter(|_| page.len() == limit.get()) else {
            return (rows, settled);
        };
        if settle {
            let done = PagedRead::settled(tail.record());
            let rule = "the last record of a page is settled before the next page";
            lands(store, put(&done, Expect::Version(tail.version())), rule);
            settled.push(Versioned::new(done, tail.version() + 1));
        }
        last = Some(tail.record().clone());
    }
    panic!("a paged read ends with a page shorter than its limit");
}

fn reopen(store: &dyn RecordStore, settled: Vec<Versioned>) {
    for row in settled {
        let back = PagedRead::reopened(row.record());
        let rule = "a settled record moves back into the read";
        lands(store, put(&back, Expect::Version(row.version())), rule);
    }
}

#[track_caller]
fn fixture_matches(rows: &[Versioned], paged: &Paged, rule: &str) {
    let keys: Vec<Key> = rows.iter().map(|row| row.record().key()).collect();
    let fixture: Vec<Key> = paged.matching.iter().map(Record::key).collect();
    assert_eq!(keys, fixture, "{rule}");
}

#[track_caller]
fn paged_read_equals_its_filter(store: &dyn RecordStore, paged: &Paged, name: &str) {
    let expected = filtered_scan(store, paged.read);
    let rule =
        format!("{name}: a filter of scan through index_entries holds the fixture's records");
    fixture_matches(&expected, paged, &rule);
    let second = expected.iter().filter(|row| row.version() == 2).count();
    assert_eq!(
        second, 1,
        "{name}: one record of the read stands at store version 2"
    );
    let (rows, _) = read_in_pages(store, paged.read, PageLimit::MAX, false);
    let rule = format!("{name} come in key order and equal a filter of scan through index_entries");
    assert_eq!(rows, expected, "{rule}");
}

fn pending_events_come_in_key_order(store: &dyn RecordStore, events: &Paged) {
    paged_read_equals_its_filter(store, events, "pending events of a correlation id");
}

fn open_waits_come_in_key_order(store: &dyn RecordStore, waits: &Paged) {
    paged_read_equals_its_filter(store, waits, "open waits of a task");
}

fn pages_hold_each_record_once(store: &dyn RecordStore, fixtures: [&Paged; 2]) {
    for paged in fixtures {
        for limit in [1, 2, PAGE_BOUND] {
            let expected = filtered_scan(store, paged.read);
            let (rows, settled) = read_in_pages(store, paged.read, page_limit(limit), true);
            let rule = format!(
                "pages of {limit}, each last record settled before the next page, hold every record once"
            );
            assert_eq!(rows, expected, "{rule}");
            reopen(store, settled);
            let (rows, _) = read_in_pages(store, paged.read, PageLimit::MAX, false);
            fixture_matches(
                &rows,
                paged,
                "every settled record moves back into the read",
            );
        }
    }
}

fn settled_records_leave_their_reads(store: &dyn RecordStore, mint: &mut Mint) {
    let correlation =
        CorrelationId::mint(mint.ids, mint.draw()).expect("an id time inside the id range");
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
    let failing = put(&handled, Expect::Version(1)).fence(missing, FencingToken::INITIAL);
    let rule = "a fenced mark of an event is refused";
    refused(store, failing, CommitError::Fenced(missing), rule);
    let rule = "an event whose mark was refused keeps its reads";
    assert_eq!(summary(store, source), one, "{rule}");
    assert_eq!(read.page(store, None, limit), rows, "{rule}");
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
        let open = records[index + 1..]
            .iter()
            .map(|wait| Versioned::new(wait.clone(), 1));
        let rule =
            format!("a wait settled as {state:?} leaves its read in the commit that settles it");
        assert_eq!(
            read.page(store, None, limit),
            open.collect::<Vec<_>>(),
            "{rule}"
        );
    }
}

fn unknown_schema_version_is_invalid(store: &dyn RecordStore, mint: &mut Mint) {
    let held = Record::Subject(mint.subject());
    put_new(store, &held);
    let missing = mint.task().id;
    let later = SchemaVersion::INITIAL
        .successor()
        .expect("a later schema version");
    let largest = SchemaVersion::new(u64::MAX).expect("a valid schema version");
    for kind in RecordKind::ALL {
        let record = mint.record(kind, false);
        for version in [later, largest] {
            let stamped = with_schema(&record, version);
            let fresh = Record::Task(mint.task());
            let cases = [
                put(&stamped, Expect::Absent),
                put_all([&fresh, &stamped]),
                put(&stamped, Expect::Absent).check(held.key(), Expect::Absent),
                put(&stamped, Expect::Absent).fence(missing, FencingToken::INITIAL),
                put(&fresh, Expect::Absent).put(stamped.clone(), Expect::Version(7)),
            ];
            for transaction in cases {
                let rule = format!(
                    "a put of a {kind:?} at {version:?} is invalid, also beside a guard that would fail"
                );
                refused(store, transaction, CommitError::Invalid, &rule);
                for record in [&stamped, &fresh] {
                    absent(store, record, "an invalid transaction applies nothing");
                    scans_none(store, record, "an invalid transaction applies nothing");
                }
            }
        }
    }
    let raised = with_schema(&held, later);
    let rule = "a put that raises a held record's schema version is invalid";
    refused(
        store,
        put(&raised, Expect::Version(1)),
        CommitError::Invalid,
        rule,
    );
    holds(
        store,
        &held,
        1,
        "an invalid transaction leaves the held record unchanged",
    );
}

fn scan_orders_ids_of_two_times(store: &dyn RecordStore, mint: &mut Mint) {
    let later = mint.ids.as_millis().max(1);
    let (earlier, later) = (
        Timestamp::from_millis(later - 1),
        Timestamp::from_millis(later),
    );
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
        assert!(
            early.key() < late.key(),
            "an id of an earlier time sorts first"
        );
        put_new(store, &late);
        put_new(store, &early);
        let rows = scan(store, late.kind());
        let place = |record: &Record| rows.iter().position(|row| row.record() == record);
        let rule = "a scan returns key order for ids minted at two times, the later one put first";
        let (early_place, late_place) = (place(&early), place(&late));
        assert!(early_place.is_some() && late_place.is_some(), "{rule}");
        assert!(early_place < late_place, "{rule}");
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

fn every_read(
    handle: &dyn RecordStore,
    held: &Key,
    event: &Event,
    task: TaskId,
) -> impl PartialEq + fmt::Debug + use<> {
    let correlation = event
        .correlation_id
        .expect("the fixture's event carries a correlation id");
    let limit = PageLimit::MAX;
    (
        handle.get(held),
        handle.scan(held.kind()),
        handle.event_by_delivery(&event.delivery_id),
        handle.pending_event_summary(event.delivery_id.source()),
        handle.pending_events_by_correlation(correlation, None, limit),
        handle.open_waits_of_task(task, None, limit),
    )
}

fn stopped_handle_refuses_commits(
    store: &dyn RecordStore,
    stopped: &dyn RecordStore,
    mint: &mut Mint,
) {
    let task = mint.task().id;
    let mut event = mint.event();
    event.delivery_id = delivery(&mint.text(), &mint.text());
    event.correlation_id =
        Some(CorrelationId::mint(mint.ids, mint.draw()).expect("an id time inside the id range"));
    let open = wait_of(mint, task, WaitState::Open);
    let wait = Record::Wait(open.clone());
    let held_subject = mint.subject();
    let held = Record::Subject(held_subject.clone());
    let fixture = [Record::Event(event.clone()), wait.clone(), held.clone()];
    lands(
        store,
        put_all(&fixture),
        "the live handle commits the stopped handle's fixture",
    );
    let rule = "the stopped handle reads the fixture's summary";
    let one = summary_of(1, Some(mint.at.as_millis()));
    assert_eq!(summary(stopped, event.delivery_id.source()), one, "{rule}");
    let before = every_read(store, &held.key(), &event, task);
    let rule = "the stopped handle answers every read as the live handle does";
    assert_eq!(
        every_read(stopped, &held.key(), &event, task),
        before,
        "{rule}"
    );
    assert!(stopped.now().is_ok(), "the stopped handle reads the clock");
    let fresh = Record::Subject(mint.subject());
    let missing = mint.task().id;
    let later = SchemaVersion::INITIAL
        .successor()
        .expect("a later schema version");
    let refusals = [
        Transaction::new(),
        Transaction::new().check(held.key(), Expect::Version(1)),
        put(&fresh, Expect::Absent),
        put(&with_alias(&held_subject, "stopped"), Expect::Version(1)),
        put(&wait, Expect::Version(1)).check(held.key(), Expect::Version(1)),
        put(&fresh, Expect::Absent).fence(missing, FencingToken::INITIAL),
        put(&with_schema(&fresh, later), Expect::Absent),
    ];
    for transaction in refusals {
        let rule = "the stopped handle refuses every commit with Unavailable";
        refused(stopped, transaction, CommitError::Unavailable, rule);
        let rule = "a commit the stopped handle refuses applies nothing";
        absent(store, &fresh, rule);
        assert_eq!(
            every_read(store, &held.key(), &event, task),
            before,
            "{rule}"
        );
    }
    let settled = Record::Wait(Wait {
        state: WaitState::Cancelled,
        ..open
    });
    let transaction = put(&fresh, Expect::Absent).put(settled, Expect::Version(1));
    lands(
        store,
        transaction,
        "the live handle commits beside the stopped handle",
    );
    let rule = "the stopped handle reads a later commit of the live handle";
    holds(stopped, &fresh, 1, rule);
    let open = stopped.open_waits_of_task(task, None, PageLimit::MAX);
    assert_eq!(open, Ok(Vec::new()), "{rule}");
    let live = every_read(store, &held.key(), &event, task);
    assert_eq!(
        every_read(stopped, &held.key(), &event, task),
        live,
        "{rule}"
    );
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::panic::AssertUnwindSafe;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, PoisonError};

    use super::{
        CommitError, Expect, InMemoryRecordStore, IndexEntry, Key, Mint, PAGE_BOUND, PageLimit,
        PendingSummary, Put, Record, RecordKind, RecordStore, Transaction, Versioned, conformance,
        conformance_indexed, index_entries, judge, with_schema,
    };
    use crate::port_error::PortError;
    use crate::records::{
        CorrelationId, DeliveryId, EventId, EventStatus, SchemaVersion, SourceId, TaskId,
        Timestamp, WaitState,
    };

    /// Across both handles, `now` returns 1,001 ms for the first `drop_at` calls and 1,000 ms after them.
    struct Scripted<'a> {
        inner: &'a InMemoryRecordStore,
        calls: &'a AtomicUsize,
        drop_at: usize,
    }

    impl RecordStore for Scripted<'_> {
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
        for refused in [0, 65] {
            assert_eq!(
                PageLimit::new(refused),
                None,
                "a limit of {refused} is refused"
            );
        }
        for accepted in [1, 64] {
            let limit = PageLimit::new(accepted).map(PageLimit::get);
            assert_eq!(limit, Some(accepted), "a limit of {accepted} is kept");
        }
    }

    #[test]
    fn a_pending_summary_pairs_a_count_with_a_time() {
        let at = Timestamp::from_millis(7);
        let rule = "a positive count with no time is refused";
        assert_eq!(PendingSummary::new(3, None), None, "{rule}");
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
        let Record::Event(plain) = mint.record(RecordKind::Event, false) else {
            unreachable!("the builder builds an event")
        };
        let correlation = CorrelationId::mint(mint.ids, 9).expect("an id time inside the id range");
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
        let mut fixture = vec![
            (Record::Event(plain.clone()), vec![delivery(), source()]),
            (
                Record::Event(correlated),
                vec![
                    delivery(),
                    source(),
                    IndexEntry::PendingCorrelation(correlation),
                ],
            ),
            (Record::Event(handled), vec![delivery()]),
        ];
        let Record::Wait(open) = mint.record(RecordKind::Wait, false) else {
            unreachable!("the builder builds a wait")
        };
        assert_eq!(open.state, WaitState::Open, "the builder's wait is open");
        fixture.push((
            Record::Wait(open.clone()),
            vec![IndexEntry::OpenWaitTask(open.task)],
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
            fixture.push((Record::Wait(settled), Vec::new()));
        }
        let others = RecordKind::ALL
            .into_iter()
            .filter(|kind| !matches!(kind, RecordKind::Event | RecordKind::Wait));
        for kind in others {
            for full in [false, true] {
                fixture.push((mint.record(kind, full), Vec::new()));
            }
        }
        fixture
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
                text.contains("three objects"),
                "the refusal names the rule: {text}"
            );
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Fault {
        GreatestKeyOfADelivery,
        LatestPutOfADelivery,
        HandledInTheSummary,
        PagesIgnoreAfter,
        OpenWaitsIgnoreState,
        NormalizesSchema,
        LaggingClock,
    }

    /// Each `Fault` injects a `RecordStore` contract violation for `conformance_indexed` to detect.
    struct Faulty<'a> {
        inner: &'a InMemoryRecordStore,
        fault: Fault,
        puts: Mutex<Vec<Key>>,
    }

    impl Faulty<'_> {
        fn matching_events(&self, entry: &IndexEntry) -> Result<Vec<Versioned>, PortError> {
            let rows = self.inner.scan(RecordKind::Event)?.into_iter();
            Ok(rows
                .filter(|row| index_entries(row.record()).contains(entry))
                .collect())
        }
    }

    impl RecordStore for Faulty<'_> {
        fn now(&self) -> Result<Timestamp, PortError> {
            let now = self.inner.now()?;
            if self.fault != Fault::LaggingClock {
                return Ok(now);
            }
            Ok(Timestamp::from_millis(now.as_millis().saturating_sub(1)))
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            self.inner.get(key)
        }

        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            self.inner.scan(kind)
        }

        fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            let rows = self.matching_events(&IndexEntry::Delivery(delivery.clone()))?;
            match self.fault {
                Fault::GreatestKeyOfADelivery => Ok(rows.into_iter().next_back()),
                Fault::LatestPutOfADelivery => {
                    let puts = self.puts.lock().unwrap_or_else(PoisonError::into_inner);
                    let order =
                        |row: &Versioned| puts.iter().rposition(|key| *key == row.record().key());
                    Ok(rows.into_iter().max_by_key(order))
                }
                _ => self.inner.event_by_delivery(delivery),
            }
        }

        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            if self.fault != Fault::HandledInTheSummary {
                return self.inner.pending_event_summary(source);
            }
            let times: Vec<Timestamp> = self
                .inner
                .scan(RecordKind::Event)?
                .into_iter()
                .filter_map(|row| match row.into_record() {
                    Record::Event(event) if event.delivery_id.source() == source => {
                        Some(event.created_at)
                    }
                    _ => None,
                })
                .collect();
            let summary = PendingSummary::new(times.len(), times.iter().min().copied());
            Ok(summary.expect("a count and a time from one list"))
        }

        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            let after = after.filter(|_| self.fault != Fault::PagesIgnoreAfter);
            self.inner
                .pending_events_by_correlation(correlation, after, limit)
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            if self.fault != Fault::OpenWaitsIgnoreState {
                return self.inner.open_waits_of_task(task, after, limit);
            }
            let rows = self.inner.scan(RecordKind::Wait)?.into_iter();
            let rows = rows.filter(|row| match row.record() {
                Record::Wait(wait) => {
                    wait.task == task && after.is_none_or(|after| wait.correlation_id > after)
                }
                _ => false,
            });
            Ok(rows.take(limit.get()).collect())
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            let keys: Vec<Key> = transaction.puts().iter().map(Put::key).collect();
            let transaction = if self.fault == Fault::NormalizesSchema {
                let puts = transaction.puts.iter().map(|put| Put {
                    record: with_schema(&put.record, SchemaVersion::INITIAL),
                    expect: put.expect,
                });
                Transaction {
                    guards: transaction.guards.clone(),
                    puts: puts.collect(),
                }
            } else {
                transaction
            };
            self.inner.commit(transaction)?;
            let mut puts = self.puts.lock().unwrap_or_else(PoisonError::into_inner);
            puts.extend(keys);
            Ok(())
        }
    }

    fn run_faulty(fault: Fault) {
        let inner = InMemoryRecordStore::new();
        inner.set(Timestamp::from_millis(1_000));
        let (worker, stopped) = (inner.worker(), inner.worker());
        stopped.kill_after(0);
        let wrap = |inner| Faulty {
            inner,
            fault,
            puts: Mutex::new(Vec::new()),
        };
        if fault == Fault::LaggingClock {
            conformance_indexed(&inner, &wrap(&worker), &stopped, 1);
        } else {
            conformance_indexed(&wrap(&inner), &worker, &stopped, 1);
        }
    }

    #[test]
    #[should_panic(expected = "the least key is returned")]
    fn the_second_suite_catches_the_greatest_key_of_a_delivery() {
        run_faulty(Fault::GreatestKeyOfADelivery);
    }

    #[test]
    #[should_panic(expected = "the least key is returned")]
    fn the_second_suite_catches_the_latest_put_of_a_delivery() {
        run_faulty(Fault::LatestPutOfADelivery);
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
    #[should_panic(expected = "not earlier than the first")]
    fn the_second_suite_catches_a_clock_behind_a_commit() {
        run_faulty(Fault::LaggingClock);
    }

    #[test]
    #[should_panic(expected = "refuses every commit with Unavailable")]
    fn the_second_suite_catches_a_stopped_handle_that_commits() {
        let store = InMemoryRecordStore::new();
        conformance_indexed(&store, &store.worker(), &store.worker(), 1);
    }
}
