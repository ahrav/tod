//! The kernel reads and commits every record through `RecordStore`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::port_error::PortError;
use crate::records::{
    Claim, Event, FencingToken, Key, Link, Note, Operation, Scope, SourceCursor, Subject, Task,
    TaskId, Timestamp, TraceEntry, Wait,
};

/// The most guards and puts that one transaction holds, counted together.
pub const TRANSACTION_BOUND: usize = 64;

pub trait RecordStore: Send + Sync {
    /// The store clock returns nondecreasing timestamps. The kernel uses that clock for every timestamp it
    /// stores.
    fn now(&self) -> Result<Timestamp, PortError>;

    /// `get` returns the versioned record at `key`, or `None` if `key` is absent.
    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError>;

    /// The records of `kind` with their store versions, in key order.
    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError>;

    /// `commit` checks every guard and put expectation against the pre-commit state, then applies all puts
    /// atomically. `commit` returns [`CommitError::Invalid`] when [`Transaction::is_valid`] returns `false`.
    /// `commit` checks guards in list order, then puts in list order, and returns the first failure. Each put
    /// stores the version [`Expect::next`] gives.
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

/// A record with the store version its key holds. A key's first put sets its version to 1. Later puts
/// increment the version until it reaches `u64::MAX`.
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
    #[must_use]
    pub const fn holds(self, version: Option<u64>) -> bool {
        match (self, version) {
            (Self::Absent, None) => true,
            (Self::Version(expected), Some(held)) => expected == held,
            _ => false,
        }
    }

    /// A put under `Absent` stores version 1. A put under `Version(n)` increments `n`, saturating at
    /// `u64::MAX`.
    #[must_use]
    pub const fn next(self) -> u64 {
        match self {
            Self::Absent => 1,
            Self::Version(version) => version.saturating_add(1),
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
    pub const fn new(record: Record, expect: Expect) -> Self {
        Self { record, expect }
    }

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

    #[must_use]
    pub fn put(mut self, record: Record, expect: Expect) -> Self {
        self.puts.push(Put::new(record, expect));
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
        let mut put_keys = BTreeSet::new();
        self.len() <= TRANSACTION_BOUND
            && self.puts.iter().all(|put| put_keys.insert(put.key()))
            && self
                .guards
                .iter()
                .all(|guard| !matches!(guard, Guard::Check(key, _) if put_keys.contains(key)))
    }
}

/// A failed commit leaves the store unchanged.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitError {
    /// A check or a put found its key in an unexpected state.
    Conflict(Key),
    /// The fenced task is absent or holds a different fencing token.
    Fenced(TaskId),
    /// [`Transaction::is_valid`] returned `false`.
    Invalid,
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

/// One lock protects the ordered rows and the store clock. Only [`InMemoryRecordStore::advance`] and
/// [`InMemoryRecordStore::set`] change the clock.
#[derive(Debug, Default)]
pub struct InMemoryRecordStore {
    state: Arc<Mutex<State>>,
    handle: usize,
}

#[derive(Debug)]
struct State {
    rows: BTreeMap<Key, Versioned>,
    clock: Timestamp,
    handles: Vec<Handle>,
}

#[derive(Debug, Default)]
struct Handle {
    commits: u64,
    kill_after: Option<u64>,
    killed: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            rows: BTreeMap::new(),
            clock: Timestamp::from_millis(0),
            handles: vec![Handle::default()],
        }
    }
}

impl InMemoryRecordStore {
    /// An empty store whose clock reads 0.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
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

    /// Once this handle has applied `commits` commits, it refuses each later commit with
    /// [`CommitError::Unavailable`] and leaves the rows unchanged. Reads and other handles keep working. The
    /// kill models a process crash at a commit boundary.
    pub fn kill_after(&self, commits: u64) {
        self.lock().handles[self.handle].kill_after = Some(commits);
    }

    /// This handle counts only commits that return `Ok(())`.
    #[must_use]
    pub fn commits(&self) -> u64 {
        self.lock().handles[self.handle].commits
    }

    /// `true` once the kill has refused a commit of this handle.
    #[must_use]
    pub fn killed(&self) -> bool {
        self.lock().handles[self.handle].killed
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

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let mut state = self.lock();
        let handle = &mut state.handles[self.handle];
        if handle
            .kill_after
            .is_some_and(|limit| handle.commits >= limit)
        {
            handle.killed = true;
            return Err(CommitError::Unavailable);
        }
        let versions = judge(&state.rows, &transaction)?;
        for (put, version) in transaction.puts.into_iter().zip(versions) {
            state
                .rows
                .insert(put.key(), Versioned::new(put.record, version));
        }
        state.handles[self.handle].commits += 1;
        Ok(())
    }
}

/// Returns the version each put stores, or the commit's first failure.
fn judge(
    rows: &BTreeMap<Key, Versioned>,
    transaction: &Transaction,
) -> Result<Vec<u64>, CommitError> {
    if !transaction.is_valid() {
        return Err(CommitError::Invalid);
    }
    let version = |key: &Key| rows.get(key).map(Versioned::version);
    for guard in &transaction.guards {
        match guard {
            Guard::Check(key, expect) if !expect.holds(version(key)) => {
                return Err(CommitError::Conflict(key.clone()));
            }
            Guard::Fence(task, token) => {
                let row = rows.get(&Key::Task(*task)).map(Versioned::record);
                if !matches!(row, Some(Record::Task(held)) if held.fencing_token == *token) {
                    return Err(CommitError::Fenced(*task));
                }
            }
            Guard::Check(..) => {}
        }
    }
    let mut versions = Vec::with_capacity(transaction.puts.len());
    for put in &transaction.puts {
        let key = put.key();
        if !put.expect.holds(version(&key)) {
            return Err(CommitError::Conflict(key));
        }
        versions.push(put.expect.next());
    }
    Ok(versions)
}
