//! The kernel reads and commits every record through `RecordStore`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{
    Alias, Authority, Budget, CancelRule, Claim, ClaimId, ClaimState, CommitId, CompartmentId,
    ContentHash, CorrelationId, Cost, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event,
    EventId, EventKind, EventStatus, EvidenceRef, FencingToken, GoalVersion, InstructionVersion,
    IntakeFailure, Key, Link, LinkId, LinkKind, ModelVersion, Note, NoteId, Operation, OperationId,
    OperationState, Origin, PayloadRef, Position, Receipt, RunId, Scope, ScopeId, Serves,
    SourceCursor, SourceId, Statement, Subject, SubjectId, SubjectKind, Task, TaskId, TaskState,
    TextError, Timestamp, TraceEntry, TraceId, TraceKind, Trigger, Wait, WaitState, WorkerId,
};

/// The most guards and puts that one transaction holds, counted together.
pub const TRANSACTION_BOUND: usize = 64;

/// A commit that returns `Ok(())` on one handle is visible to every later read and commit on every handle of the
/// same store. Readings of `now` that do not overlap never decrease, across handles too.
pub trait RecordStore: Send + Sync {
    /// The store clock returns nondecreasing timestamps. The kernel uses that clock for every timestamp it
    /// stores.
    fn now(&self) -> Result<Timestamp, PortError>;

    /// `get` returns the versioned record at `key`, or `None` if `key` is absent.
    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError>;

    /// The records of `kind` with their store versions, in key order.
    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError>;

    /// `commit` judges the transaction and applies its puts in one atomic step against every other commit, so each
    /// guard and put expectation still holds when the puts land. An available store returns
    /// [`CommitError::Invalid`] when [`Transaction::is_valid`] returns `false`, then judges the guards in list
    /// order, then each put's expectation in list order, against the state before the commit, and returns the
    /// first failure. Each put stores the version [`Expect::next`] gives, so a put under `Version(u64::MAX)`
    /// conflicts even when its key holds that version. An unavailable store returns
    /// [`CommitError::Unavailable`] before it judges anything.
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
    /// [`Transaction::is_valid`] returned `false`.
    Invalid,
    /// The store could not take the commit. [`InMemoryRecordStore`] leaves every record unchanged when it
    /// returns `Unavailable`. A store across a network may lose the answer to a commit that applied, so a caller
    /// reads the records again before it relies on either outcome.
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
        let handle = &mut self.lock().handles[self.handle];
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
pub fn conformance(store: &dyn RecordStore, other: &dyn RecordStore, run: u64) {
    let opening = (
        store.now().expect("now answers"),
        other.now().expect("now answers"),
    );
    let mut mint = Mint::new(store, run);
    empty_reads(store, &mut mint);
    put_under_absent(store, &mut mint);
    put_under_version(store, &mut mint);
    check_guards_a_key_it_does_not_write(store, &mut mint);
    failed_guard_applies_nothing(store, &mut mint);
    mixed_kinds_land_together(store, &mut mint);
    fence_passes_the_current_token_only(store, other, &mut mint);
    unfenced_put_ignores_the_token(store, &mut mint);
    scan_returns_one_kind_in_key_order(store, &mut mint);
    two_handles_share_records(store, other, &mut mint);
    invalid_transaction_is_refused(store, &mut mint);
    now_never_goes_back(store, other, opening);
}

struct Mint {
    at: Timestamp,
    run: u64,
    draws: u16,
    scope: ScopeId,
    compartment: CompartmentId,
}

impl Mint {
    fn new(store: &dyn RecordStore, run: u64) -> Self {
        let at = store.now().expect("now answers");
        let scope = ScopeId::mint(at, u128::from(run) << 16);
        Self {
            at,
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
        format!("conformance-{:x}-{:x}", self.at.as_millis(), self.draw())
    }

    fn label<T>(make: impl FnOnce(&str) -> Result<T, TextError>) -> T {
        make("conformance").expect("a valid text")
    }

    fn record(&mut self, kind: RecordKind) -> Record {
        let (at, scope, compartment) = (self.at, self.scope, self.compartment);
        match kind {
            RecordKind::Scope => {
                let mut record = self.fresh_scope();
                record.parent = Some(scope);
                record.goal_version = GoalVersion::new(2).expect("a valid version");
                Record::Scope(record)
            }
            RecordKind::Event => {
                let mut event = self.event();
                event.subjects = vec![self.subject().id];
                event.status = EventStatus::Handled;
                event.task = Some(self.task().id);
                event.correlation_id = Some(CorrelationId::mint(at, self.draw()));
                Record::Event(event)
            }
            RecordKind::Task => {
                let mut task = self.task();
                task.parent_task = Some(self.task().id);
                task.lease_holder = Some(WorkerId::mint(at, self.draw()));
                task.lease_expires_at = Some(at);
                task.state = TaskState::Running;
                Record::Task(task)
            }
            RecordKind::Wait => {
                let id = CorrelationId::mint(at, self.draw());
                let (trigger, cancel) = (Trigger::CompletionEvent, CancelRule::WithTask);
                let task = self.task().id;
                let mut wait = Wait::new(id, task, trigger, at, cancel, scope, compartment, at);
                wait.state = WaitState::Completed;
                Record::Wait(wait)
            }
            RecordKind::Operation => {
                let serves = Serves::Finding(self.subject().id);
                let kind = Self::label(EffectKind::new);
                let destination = Self::label(DestinationId::new);
                let id = OperationId::derive(compartment, serves, &kind, &destination);
                let (task, hash) = (self.task().id, ContentHash::of(b"conformance"));
                let mut operation =
                    Operation::new(id, task, hash, destination, scope, compartment, at);
                operation.receipt = Some(Self::label(Receipt::new));
                operation.state = OperationState::Confirmed;
                Record::Operation(operation)
            }
            RecordKind::TraceEntry => {
                let (id, run) = (TraceId::mint(at, self.draw()), RunId::mint(at, self.draw()));
                let kind = Self::label(TraceKind::new);
                let payload = PayloadRef::Stored(ContentHash::of(b"conformance"));
                let cost = Cost::from_billionths(7);
                let task = self.task().id;
                let mut entry =
                    TraceEntry::new(id, task, run, kind, payload, cost, scope, compartment, at);
                entry.model_version = Some(Self::label(ModelVersion::new));
                entry.instruction_version = Some(Self::label(InstructionVersion::new));
                Record::TraceEntry(entry)
            }
            RecordKind::Subject => {
                let mut subject = self.subject();
                subject.aliases = vec![Self::label(Alias::new)];
                Record::Subject(subject)
            }
            RecordKind::Link => {
                let (from, to) = (self.subject().id, self.subject().id);
                let kind = Self::label(LinkKind::new);
                let id = LinkId::mint(at, self.draw());
                let origin = Origin::Extractor;
                let mut link = Link::new(id, from, to, kind, origin, scope, compartment, at);
                link.evidence = vec![EvidenceRef::Blob(ContentHash::of(b"conformance"))];
                link.checked_commit = Some(Self::label(CommitId::new));
                Record::Link(link)
            }
            RecordKind::Claim => {
                let (id, subject) = (ClaimId::mint(at, self.draw()), self.subject().id);
                let statement = Self::label(Statement::new);
                let run = RunId::mint(at, self.draw());
                let mut claim =
                    Claim::new(id, subject, statement, run, false, scope, compartment, at);
                claim.evidence = vec![EvidenceRef::Trace(TraceId::mint(at, self.draw()))];
                claim.state = ClaimState::Verified;
                Record::Claim(claim)
            }
            RecordKind::SourceCursor => {
                let source = SourceId::new(&self.text()).expect("a valid source");
                let mut cursor = SourceCursor::new(source, 1, scope, compartment, at);
                cursor.position = Position::new(7).expect("a valid position");
                cursor.checked_at = Some(at);
                let failure = PortError::new(PortErrorKind::Refused, "conformance");
                cursor.last_failure = Some(IntakeFailure::new(at, failure));
                Record::SourceCursor(cursor)
            }
            RecordKind::Note => {
                let id = NoteId::mint(at, self.draw());
                let mut note =
                    Note::new(id, ContentHash::of(b"conformance"), scope, compartment, at);
                note.subjects = vec![self.subject().id];
                note.sources = vec![Key::Task(self.task().id)];
                Record::Note(note)
            }
        }
    }

    fn fresh_scope(&mut self) -> Scope {
        let id = ScopeId::mint(self.at, self.draw());
        let budget = Budget::capped_at(Cost::from_billionths(0));
        let compartment = CompartmentId::of(id);
        Scope::new(id, Authority::empty(), budget, compartment, self.at)
    }

    fn task(&mut self) -> Task {
        let id = TaskId::mint(self.at, self.draw());
        Task::new(id, Serves::Goal, self.scope, self.compartment, self.at)
    }

    fn subject(&mut self) -> Subject {
        let id = SubjectId::mint(self.at, self.draw());
        self.subject_at(id)
    }

    fn subject_at(&self, id: SubjectId) -> Subject {
        let kind = SubjectKind::new("finding").expect("a valid label");
        Subject::new(id, kind, self.scope, self.compartment, self.at)
    }

    fn event(&mut self) -> Event {
        let id = EventId::mint(self.at, self.draw());
        let source = Self::label(SourceId::new);
        let key = DeliveryKey::new(&self.text()).expect("a valid key");
        let kind = Self::label(EventKind::new);
        let payload = ContentHash::of(b"conformance");
        let delivery = DeliveryId::new(source, key);
        let (scope, compartment) = (self.scope, self.compartment);
        Event::new(id, delivery, kind, payload, scope, compartment, self.at)
    }

    fn twins(&mut self) -> (Task, Subject) {
        let draw = self.draw();
        let task = Task::new(
            TaskId::mint(self.at, draw),
            Serves::Goal,
            self.scope,
            self.compartment,
            self.at,
        );
        (task, self.subject_at(SubjectId::mint(self.at, draw)))
    }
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

fn stored(record: &Record, version: u64) -> Option<Versioned> {
    Some(Versioned::new(record.clone(), version))
}

#[track_caller]
fn holds(store: &dyn RecordStore, record: &Record, version: u64, rule: &str) {
    assert_eq!(get(store, &record.key()), stored(record, version), "{rule}");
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
fn lands(store: &dyn RecordStore, transaction: Transaction, rule: &str) {
    assert_eq!(store.commit(transaction), Ok(()), "{rule}");
}

#[track_caller]
fn refused(store: &dyn RecordStore, transaction: Transaction, failure: CommitError, rule: &str) {
    assert_eq!(store.commit(transaction), Err(failure), "{rule}");
}

fn put_all<'a>(records: impl IntoIterator<Item = &'a Record>) -> Transaction {
    records
        .into_iter()
        .fold(Transaction::new(), |transaction, record| {
            transaction.put(record.clone(), Expect::Absent)
        })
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

fn empty_reads(store: &dyn RecordStore, mint: &mut Mint) {
    let record = Record::Task(mint.task());
    absent(store, &record, "empty reads: a minted key holds nothing");
    for kind in RecordKind::ALL {
        let rows = scan(store, kind);
        assert!(
            rows.iter().all(|row| row.record().key() != record.key()),
            "empty reads: no scan returns a minted key"
        );
    }
}

fn put_under_absent(store: &dyn RecordStore, mint: &mut Mint) {
    let first = mint.task();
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
    for stale in [Expect::Version(1), Expect::Version(3), Expect::Absent] {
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
    for expect in [Expect::Version(0), Expect::Version(1)] {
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
    holds(store, &third, 3, "a conflict changes nothing");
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
    for failing in [Expect::Version(2), Expect::Version(0), Expect::Absent] {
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
    }
    let (missing, refusal) = (Record::Task(mint.task()), Record::Task(mint.task()));
    let transaction = put(&refusal, Expect::Absent).check(missing.key(), Expect::Version(0));
    let rule = "a check under Version(0) fails on an absent key";
    refused(
        store,
        transaction,
        CommitError::Conflict(missing.key()),
        rule,
    );
    absent(store, &refusal, "a failed check stops the put");
    let mut renamed = subject;
    renamed
        .aliases
        .push(Alias::new("renamed").expect("a valid alias"));
    let renamed = Record::Subject(renamed);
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
    let cases = [
        (
            put_all(&fresh).check(held_key.clone(), Expect::Version(2)),
            CommitError::Conflict(held_key.clone()),
        ),
        (
            put_all(&fresh).put(held.clone(), Expect::Version(2)),
            CommitError::Conflict(held_key.clone()),
        ),
        (
            put_all(&fresh)
                .fence(missing, FencingToken::INITIAL)
                .check(held_key.clone(), Expect::Absent),
            CommitError::Fenced(missing),
        ),
        (
            put_all(&fresh)
                .check(held_key.clone(), Expect::Absent)
                .fence(missing, FencingToken::INITIAL),
            CommitError::Conflict(held_key.clone()),
        ),
        (
            put_all(&fresh)
                .put(other_held.clone(), Expect::Version(9))
                .put(held.clone(), Expect::Version(9)),
            CommitError::Conflict(other_key.clone()),
        ),
        (
            put(&held, Expect::Version(5)).check(fresh[0].key(), Expect::Version(1)),
            CommitError::Conflict(fresh[0].key()),
        ),
        (
            put_all(&fresh)
                .check(held_key.clone(), Expect::Version(1))
                .check(other_key.clone(), Expect::Absent),
            CommitError::Conflict(other_key.clone()),
        ),
        (
            put_all(&fresh)
                .fence(held_task.id, FencingToken::INITIAL)
                .check(held_key.clone(), Expect::Version(2)),
            CommitError::Conflict(held_key.clone()),
        ),
        (
            put_all(&fresh)
                .check(held_key.clone(), Expect::Version(1))
                .fence(missing, FencingToken::INITIAL),
            CommitError::Fenced(missing),
        ),
        (
            put_all(&fresh)
                .check(other_key.clone(), Expect::Absent)
                .check(held_key.clone(), Expect::Absent),
            CommitError::Conflict(other_key.clone()),
        ),
        (
            put_all(&fresh)
                .fence(later_missing, FencingToken::INITIAL)
                .fence(missing, FencingToken::INITIAL),
            CommitError::Fenced(later_missing),
        ),
        (
            put_all(&fresh)
                .fence(held_task.id, token(5))
                .put(changed.clone(), Expect::Version(2)),
            CommitError::Fenced(held_task.id),
        ),
        (
            put_all(&fresh)
                .put(changed.clone(), Expect::Version(1))
                .put(other_held.clone(), Expect::Version(9)),
            CommitError::Conflict(other_key.clone()),
        ),
        (
            put_all(&fresh)
                .put(changed, Expect::Version(1))
                .check(other_key, Expect::Absent),
            CommitError::Conflict(other_held.key()),
        ),
    ];
    for (transaction, failure) in cases {
        let rule = format!("{failure:?} is the first failure in guard order, then put order");
        refused(store, transaction, failure.clone(), &rule);
        for record in &fresh {
            absent(store, record, &format!("{failure:?} applies nothing"));
        }
        holds(store, &held, 1, &format!("{failure:?} applies nothing"));
        holds(
            store,
            &other_held,
            1,
            &format!("{failure:?} applies nothing"),
        );
    }
}

fn mixed_kinds_land_together(store: &dyn RecordStore, mint: &mut Mint) {
    let mut records: Vec<(RecordKind, Record)> = RecordKind::ALL
        .into_iter()
        .flat_map(|kind| [(kind, mint.record(kind)), (kind, mint.record(kind))])
        .collect();
    records.sort_by_key(|(_, record)| Reverse(record.key()));
    let transaction = put_all(records.iter().map(|(_, record)| record));
    lands(store, transaction, "puts of every kind land together");
    for (kind, record) in &records {
        assert_eq!(record.kind(), *kind, "a record reports its own kind");
        holds(store, record, 1, "each kind landed");
        let rule = format!("a scan of {kind:?} returns the records put");
        scans(store, record, 1, &rule);
    }
    let transaction = records
        .iter()
        .fold(Transaction::new(), |transaction, (_, record)| {
            transaction.put(record.clone(), Expect::Version(1))
        });
    lands(
        store,
        transaction,
        "a put under Version(1) lands on every kind",
    );
    for (kind, record) in &records {
        holds(store, record, 2, &format!("{kind:?} stores version 2"));
        scans(
            store,
            record,
            2,
            &format!("a scan of {kind:?} reports version 2"),
        );
    }
    let (task, subject) = mint.twins();
    assert_eq!(
        task.id.to_bytes(),
        subject.id.to_bytes(),
        "the twins share id bits"
    );
    let (task, subject) = (Record::Task(task), Record::Subject(subject));
    put_new(store, &task);
    put_new(store, &subject);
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
}

fn fence_passes_the_current_token_only(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    mint: &mut Mint,
) {
    let mut task = mint.task();
    task.lease_holder = Some(WorkerId::mint(mint.at, mint.draw()));
    task.lease_expires_at = Some(Timestamp::from_millis(0));
    let id = task.id;
    let base = with_token(&task, 2);
    put_new(store, &base);
    let raised = with_token(&task, 3);
    for stale in [FencingToken::INITIAL, token(1), token(3)] {
        let refusal = Record::Subject(mint.subject());
        let transaction = put(&refusal, Expect::Absent).fence(id, stale);
        let rule = format!("the fence refuses token {stale:?} against token 2");
        refused(store, transaction, CommitError::Fenced(id), &rule);
        absent(store, &refusal, "a failed fence applies nothing");
    }
    let transaction = put(&raised, Expect::Version(1)).fence(id, token(3));
    let rule = "the fence judges the stored token, not the token the commit puts";
    refused(store, transaction, CommitError::Fenced(id), rule);
    holds(store, &base, 1, "a failed fence applies nothing");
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
    let beside = Record::Subject(mint.subject());
    let transaction = put(&beside, Expect::Absent).fence(id, token(2));
    lands(
        store,
        transaction,
        "the fence passes the current token of a lapsed lease",
    );
    holds(store, &beside, 1, "the fenced put landed");
    holds(store, &base, 1, "a passing fence leaves the task unchanged");
    let written = Record::Subject(mint.subject());
    let transaction = put_all([&written])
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
    let rule = "another handle's fence sees the raised token";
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
    let task = mint.task();
    put_new(store, &with_token(&task, 6));
    let lowered = with_token(&task, 1);
    let beside = Record::Subject(mint.subject());
    let transaction = put(&lowered, Expect::Version(1)).put(beside.clone(), Expect::Absent);
    lands(store, transaction, "an unfenced put ignores the token");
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
    let moved = with_token(&first_task, 5);
    let rule = "the other handle writes under the version";
    lands(other, put(&moved, Expect::Version(1)), rule);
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
    let mut renamed = second_subject;
    renamed
        .aliases
        .push(Alias::new("renamed").expect("a valid alias"));
    let renamed = Record::Subject(renamed);
    let rule = "the other handle updates a row the first handle read";
    lands(other, put(&renamed, Expect::Version(1)), rule);
    holds(
        store,
        &renamed,
        2,
        "the first handle reads the update of a row it read before",
    );
    scans(
        store,
        &renamed,
        2,
        "the first handle scans the update of a row it read before",
    );
}

fn now_never_goes_back(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    opening: (Timestamp, Timestamp),
) {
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
}

fn invalid_transaction_is_refused(store: &dyn RecordStore, mint: &mut Mint) {
    let held = Record::Subject(mint.subject());
    put_new(store, &held);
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
    let build = |checks: usize, records: &[Record]| {
        let transaction = put_all(records).fence(fenced.id, FencingToken::INITIAL);
        (0..checks).fold(transaction, |transaction, _| {
            transaction.check(held.key(), Expect::Version(1))
        })
    };
    let over = [
        (0, subjects(TRANSACTION_BOUND), None),
        (TRANSACTION_BOUND / 2, subjects(TRANSACTION_BOUND / 2), None),
        (0, subjects(TRANSACTION_BOUND - 1), Some(Expect::Absent)),
    ];
    let full = subjects(TRANSACTION_BOUND - 3);
    for (checks, records, failing) in &over {
        let transaction = build(*checks, records);
        let transaction = match failing {
            Some(expect) => transaction.check(held.key(), *expect),
            None => transaction,
        };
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
    let rule = "exactly the bound of guards and puts lands, a fence and a repeated check included";
    lands(store, build(2, &full), rule);
    for record in &full {
        holds(store, record, 1, "the bound's puts landed");
    }
}
