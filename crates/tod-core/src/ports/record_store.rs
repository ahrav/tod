//! The kernel reads and commits every record through `RecordStore`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::port_error::PortError;
use crate::records::{
    Authority, Budget, Claim, CompartmentId, ContentHash, Cost, DeliveryId, DeliveryKey, Event,
    EventId, EventKind, FencingToken, Key, Link, Note, Operation, Scope, ScopeId, Serves,
    SourceCursor, SourceId, Subject, SubjectId, SubjectKind, Task, TaskId, Timestamp, TraceEntry,
    Wait,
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

/// `other` is a second handle over the same records as `store`. The suite panics at the first broken rule. It
/// writes only under keys it mints from `store`'s clock and `run`, so a caller over a shared store passes a
/// fresh `run` for each call.
pub fn conformance(store: &dyn RecordStore, other: &dyn RecordStore, run: u128) {
    let mut mint = Mint::new(store, run);
    empty_reads(store, &mut mint);
    put_under_absent(store, &mut mint);
    put_under_version(store, &mut mint);
    check_guards_a_key_it_does_not_write(store, &mut mint);
    failed_guard_applies_nothing(store, &mut mint);
    mixed_kinds_land_together(store, &mut mint);
    fence_passes_the_current_token_only(store, &mut mint);
    unfenced_put_ignores_the_token(store, &mut mint);
    scan_returns_one_kind_in_key_order(store, &mut mint);
    two_handles_share_records(store, other, &mut mint);
    invalid_transaction_is_refused(store, &mut mint);
    now_never_goes_back(store, other);
}

const KINDS: [RecordKind; 11] = [
    RecordKind::Scope,
    RecordKind::Event,
    RecordKind::Task,
    RecordKind::Wait,
    RecordKind::Operation,
    RecordKind::TraceEntry,
    RecordKind::Subject,
    RecordKind::Link,
    RecordKind::Claim,
    RecordKind::SourceCursor,
    RecordKind::Note,
];

struct Mint {
    at: Timestamp,
    run: u128,
    draws: u128,
    scope: ScopeId,
}

impl Mint {
    fn new(store: &dyn RecordStore, run: u128) -> Self {
        let at = store.now().expect("now answers");
        let scope = ScopeId::mint(at, run << 32);
        Self {
            at,
            run,
            draws: 0,
            scope,
        }
    }

    fn draw(&mut self) -> u128 {
        self.draws += 1;
        (self.run << 32) | self.draws
    }

    fn scope(&mut self) -> Scope {
        let id = ScopeId::mint(self.at, self.draw());
        let budget = Budget::capped_at(Cost::from_billionths(0));
        Scope::new(
            id,
            Authority::empty(),
            budget,
            CompartmentId::of(id),
            self.at,
        )
    }

    fn task(&mut self) -> Task {
        let id = TaskId::mint(self.at, self.draw());
        Task::new(
            id,
            Serves::Goal,
            self.scope,
            CompartmentId::of(self.scope),
            self.at,
        )
    }

    fn subject(&mut self) -> Subject {
        let id = SubjectId::mint(self.at, self.draw());
        let kind = SubjectKind::new("finding").expect("a valid label");
        Subject::new(id, kind, self.scope, CompartmentId::of(self.scope), self.at)
    }

    fn event(&mut self) -> Event {
        let id = EventId::mint(self.at, self.draw());
        let source = SourceId::new("conformance").expect("a valid source");
        let key = DeliveryKey::new(&format!("{id:?}")).expect("a valid key");
        let kind = EventKind::new("conformance").expect("a valid label");
        let compartment = CompartmentId::of(self.scope);
        let payload = ContentHash::of(b"conformance");
        let delivery = DeliveryId::new(source, key);
        Event::new(
            id,
            delivery,
            kind,
            payload,
            self.scope,
            compartment,
            self.at,
        )
    }
}

fn get(store: &dyn RecordStore, key: &Key) -> Option<Versioned> {
    store.get(key).expect("get answers")
}

fn scan(store: &dyn RecordStore, kind: RecordKind) -> Vec<Versioned> {
    store.scan(kind).expect("scan answers")
}

fn stored(record: &Record, version: u64) -> Option<Versioned> {
    Some(Versioned::new(record.clone(), version))
}

fn put_new(store: &dyn RecordStore, record: &Record) {
    let transaction = Transaction::new().put(record.clone(), Expect::Absent);
    assert_eq!(
        store.commit(transaction),
        Ok(()),
        "a put under Absent lands"
    );
}

fn token(value: u64) -> FencingToken {
    FencingToken::new(value).expect("a valid token")
}

fn empty_reads(store: &dyn RecordStore, mint: &mut Mint) {
    let key = Record::Task(mint.task()).key();
    assert_eq!(
        get(store, &key),
        None,
        "empty reads: a minted key holds nothing"
    );
    for kind in KINDS {
        let rows = scan(store, kind);
        assert!(
            rows.iter().all(|row| row.record().key() != key),
            "empty reads: no scan returns a minted key"
        );
    }
}

fn put_under_absent(store: &dyn RecordStore, mint: &mut Mint) {
    let task = Record::Task(mint.task());
    put_new(store, &task);
    assert_eq!(
        get(store, &task.key()),
        stored(&task, 1),
        "Absent stores version 1"
    );
    let mut again = task.clone();
    if let Record::Task(record) = &mut again {
        record.fencing_token = token(4);
    }
    let transaction = Transaction::new().put(again, Expect::Absent);
    assert_eq!(
        store.commit(transaction),
        Err(CommitError::Conflict(task.key())),
        "Absent conflicts on a held key"
    );
    assert_eq!(
        get(store, &task.key()),
        stored(&task, 1),
        "a conflict changes nothing"
    );
}

fn put_under_version(store: &dyn RecordStore, mint: &mut Mint) {
    let first = mint.task();
    let key = Record::Task(first.clone()).key();
    put_new(store, &Record::Task(first.clone()));
    let mut second = first.clone();
    second.fencing_token = token(1);
    let second = Record::Task(second);
    let transaction = Transaction::new().put(second.clone(), Expect::Version(1));
    assert_eq!(
        store.commit(transaction),
        Ok(()),
        "Version(1) lands on version 1"
    );
    assert_eq!(
        get(store, &key),
        stored(&second, 2),
        "Version(n) stores n + 1"
    );
    for stale in [Expect::Version(1), Expect::Version(3), Expect::Absent] {
        let transaction = Transaction::new().put(Record::Task(first.clone()), stale);
        assert_eq!(
            store.commit(transaction),
            Err(CommitError::Conflict(key.clone())),
            "{stale:?} conflicts on version 2"
        );
    }
    assert_eq!(
        get(store, &key),
        stored(&second, 2),
        "a conflict changes nothing"
    );
    let absent = Record::Task(mint.task());
    let transaction = Transaction::new().put(absent.clone(), Expect::Version(1));
    assert_eq!(
        store.commit(transaction),
        Err(CommitError::Conflict(absent.key())),
        "Version(n) conflicts on an absent key"
    );
    assert_eq!(get(store, &absent.key()), None, "a conflict writes nothing");
}

fn check_guards_a_key_it_does_not_write(store: &dyn RecordStore, mint: &mut Mint) {
    let checked = Record::Subject(mint.subject());
    put_new(store, &checked);
    let written = Record::Task(mint.task());
    let transaction = Transaction::new()
        .check(checked.key(), Expect::Version(1))
        .check(Record::Task(mint.task()).key(), Expect::Absent)
        .put(written.clone(), Expect::Absent);
    assert_eq!(
        store.commit(transaction),
        Ok(()),
        "passing checks let the put land"
    );
    assert_eq!(
        get(store, &written.key()),
        stored(&written, 1),
        "the put landed"
    );
    assert_eq!(
        get(store, &checked.key()),
        stored(&checked, 1),
        "a check writes nothing"
    );
    for failing in [Expect::Version(2), Expect::Absent] {
        let refused = Record::Task(mint.task());
        let transaction = Transaction::new()
            .check(checked.key(), failing)
            .put(refused.clone(), Expect::Absent);
        assert_eq!(
            store.commit(transaction),
            Err(CommitError::Conflict(checked.key())),
            "a check under {failing:?} fails on version 1"
        );
        assert_eq!(
            get(store, &refused.key()),
            None,
            "a failed check stops the put"
        );
    }
}

fn failed_guard_applies_nothing(store: &dyn RecordStore, mint: &mut Mint) {
    let held = Record::Task(mint.task());
    put_new(store, &held);
    let missing = mint.task().id;
    let fresh = [Record::Subject(mint.subject()), Record::Task(mint.task())];
    let with_puts = |transaction: Transaction| {
        fresh.iter().fold(transaction, |transaction, record| {
            transaction.put(record.clone(), Expect::Absent)
        })
    };
    let cases = [
        (
            with_puts(Transaction::new()).check(held.key(), Expect::Version(2)),
            CommitError::Conflict(held.key()),
        ),
        (
            with_puts(Transaction::new()).put(held.clone(), Expect::Version(2)),
            CommitError::Conflict(held.key()),
        ),
        (
            with_puts(Transaction::new())
                .fence(missing, FencingToken::INITIAL)
                .check(held.key(), Expect::Absent),
            CommitError::Fenced(missing),
        ),
        (
            Transaction::new()
                .put(held.clone(), Expect::Version(5))
                .check(fresh[0].key(), Expect::Version(1)),
            CommitError::Conflict(fresh[0].key()),
        ),
    ];
    for (transaction, failure) in cases {
        assert_eq!(
            store.commit(transaction),
            Err(failure.clone()),
            "the first failure in guard order, then put order, is the result"
        );
        for record in &fresh {
            assert_eq!(
                get(store, &record.key()),
                None,
                "{failure:?} applies nothing"
            );
        }
        assert_eq!(
            get(store, &held.key()),
            stored(&held, 1),
            "{failure:?} applies nothing"
        );
    }
}

fn mixed_kinds_land_together(store: &dyn RecordStore, mint: &mut Mint) {
    let records = [
        Record::Scope(mint.scope()),
        Record::Event(mint.event()),
        Record::Task(mint.task()),
        Record::Subject(mint.subject()),
    ];
    let transaction = records
        .iter()
        .fold(Transaction::new(), |transaction, record| {
            transaction.put(record.clone(), Expect::Absent)
        });
    assert_eq!(
        store.commit(transaction),
        Ok(()),
        "puts of four kinds land together"
    );
    for record in &records {
        assert_eq!(
            get(store, &record.key()),
            stored(record, 1),
            "each kind landed"
        );
    }
}

fn fence_passes_the_current_token_only(store: &dyn RecordStore, mint: &mut Mint) {
    let mut task = mint.task();
    task.fencing_token = token(2);
    let id = task.id;
    put_new(store, &Record::Task(task.clone()));
    let mut raised = task.clone();
    raised.fencing_token = token(3);
    let raised = Record::Task(raised);
    for stale in [FencingToken::INITIAL, token(1), token(3)] {
        let refused = Record::Subject(mint.subject());
        let transaction = Transaction::new()
            .fence(id, stale)
            .put(refused.clone(), Expect::Absent);
        assert_eq!(
            store.commit(transaction),
            Err(CommitError::Fenced(id)),
            "the fence refuses token {stale:?} against token 2"
        );
        assert_eq!(
            get(store, &refused.key()),
            None,
            "a failed fence applies nothing"
        );
    }
    let absent = mint.task().id;
    let transaction = Transaction::new().fence(absent, FencingToken::INITIAL);
    assert_eq!(
        store.commit(transaction),
        Err(CommitError::Fenced(absent)),
        "the fence refuses an absent task"
    );
    let written = Record::Subject(mint.subject());
    let transaction = Transaction::new()
        .fence(id, token(2))
        .put(written.clone(), Expect::Absent)
        .put(raised.clone(), Expect::Version(1));
    assert_eq!(
        store.commit(transaction),
        Ok(()),
        "the fence passes the current token"
    );
    assert_eq!(
        get(store, &written.key()),
        stored(&written, 1),
        "the fenced put landed"
    );
    assert_eq!(
        get(store, &raised.key()),
        stored(&raised, 2),
        "the token rose"
    );
    let transaction = Transaction::new().fence(id, token(2));
    assert_eq!(
        store.commit(transaction),
        Err(CommitError::Fenced(id)),
        "the fence judges the token stored before the commit"
    );
}

fn unfenced_put_ignores_the_token(store: &dyn RecordStore, mint: &mut Mint) {
    let mut task = mint.task();
    task.fencing_token = token(6);
    let task = Record::Task(task);
    put_new(store, &task);
    let mut lowered = task.clone();
    if let Record::Task(record) = &mut lowered {
        record.fencing_token = token(1);
    }
    let beside = Record::Subject(mint.subject());
    let transaction = Transaction::new()
        .put(lowered.clone(), Expect::Version(1))
        .put(beside.clone(), Expect::Absent);
    assert_eq!(
        store.commit(transaction),
        Ok(()),
        "an unfenced put ignores the token"
    );
    assert_eq!(
        get(store, &lowered.key()),
        stored(&lowered, 2),
        "the put landed"
    );
    assert_eq!(
        get(store, &beside.key()),
        stored(&beside, 1),
        "the put landed"
    );
}

fn scan_returns_one_kind_in_key_order(store: &dyn RecordStore, mint: &mut Mint) {
    let mut subjects: Vec<Record> = (0..4).map(|_| Record::Subject(mint.subject())).collect();
    subjects.reverse();
    let task = Record::Task(mint.task());
    let transaction = subjects
        .iter()
        .chain([&task])
        .fold(Transaction::new(), |transaction, record| {
            transaction.put(record.clone(), Expect::Absent)
        });
    assert_eq!(store.commit(transaction), Ok(()), "the scan's records land");
    subjects.sort_by_key(Record::key);
    let rows = scan(store, RecordKind::Subject);
    assert!(
        rows.iter()
            .all(|row| row.record().kind() == RecordKind::Subject),
        "a scan returns its kind only"
    );
    assert!(
        rows.windows(2)
            .all(|pair| pair[0].record().key() < pair[1].record().key()),
        "a scan returns rows in key order"
    );
    let own: Vec<Versioned> = rows
        .into_iter()
        .filter(|row| {
            subjects
                .iter()
                .any(|record| record.key() == row.record().key())
        })
        .collect();
    let expected: Vec<Versioned> = subjects
        .iter()
        .map(|record| Versioned::new(record.clone(), 1))
        .collect();
    assert_eq!(own, expected, "a scan returns every record of its kind");
    let tasks = scan(store, RecordKind::Task);
    assert!(
        tasks.contains(&Versioned::new(task.clone(), 1)),
        "the task scan holds the task"
    );
}

fn two_handles_share_records(store: &dyn RecordStore, other: &dyn RecordStore, mint: &mut Mint) {
    let first = Record::Task(mint.task());
    put_new(store, &first);
    assert_eq!(
        get(other, &first.key()),
        stored(&first, 1),
        "the other handle reads it"
    );
    let second = Record::Subject(mint.subject());
    put_new(other, &second);
    assert_eq!(
        get(store, &second.key()),
        stored(&second, 1),
        "the first handle reads it"
    );
    let transaction = Transaction::new().put(first.clone(), Expect::Absent);
    assert_eq!(
        other.commit(transaction),
        Err(CommitError::Conflict(first.key())),
        "the other handle conflicts on the first handle's write"
    );
    let transaction = Transaction::new().put(first.clone(), Expect::Version(1));
    assert_eq!(
        other.commit(transaction),
        Ok(()),
        "the other handle writes under the version"
    );
    assert_eq!(
        get(store, &first.key()),
        stored(&first, 2),
        "the first handle reads version 2"
    );
    let other_rows = scan(other, RecordKind::Subject);
    assert!(
        other_rows.contains(&Versioned::new(second, 1)),
        "the other handle scans the same records"
    );
}

fn invalid_transaction_is_refused(store: &dyn RecordStore, mint: &mut Mint) {
    let held = Record::Subject(mint.subject());
    put_new(store, &held);
    let puts = |count: usize, mint: &mut Mint| -> Vec<Record> {
        (0..count)
            .map(|_| Record::Subject(mint.subject()))
            .collect()
    };
    let build = |guards: usize, records: &[Record]| {
        let transaction = (0..guards).fold(Transaction::new(), |transaction, _| {
            transaction.check(held.key(), Expect::Version(1))
        });
        records.iter().fold(transaction, |transaction, record| {
            transaction.put(record.clone(), Expect::Absent)
        })
    };
    let over = [
        puts(TRANSACTION_BOUND + 1, mint),
        puts(TRANSACTION_BOUND / 2, mint),
    ];
    let over_guards = [0, TRANSACTION_BOUND / 2 + 1];
    for (records, guards) in over.iter().zip(over_guards) {
        assert_eq!(
            store.commit(build(guards, records)),
            Err(CommitError::Invalid),
            "more than the bound of guards and puts is invalid"
        );
        for record in records {
            assert_eq!(
                get(store, &record.key()),
                None,
                "an invalid transaction applies nothing"
            );
        }
    }
    let duplicate = Record::Subject(mint.subject());
    let check_on_put = Record::Subject(mint.subject());
    let invalid = [
        Transaction::new()
            .put(duplicate.clone(), Expect::Absent)
            .put(duplicate.clone(), Expect::Absent),
        Transaction::new()
            .check(check_on_put.key(), Expect::Absent)
            .put(check_on_put.clone(), Expect::Absent),
        Transaction::new()
            .check(held.key(), Expect::Absent)
            .put(duplicate.clone(), Expect::Absent)
            .put(duplicate.clone(), Expect::Absent),
    ];
    for transaction in invalid {
        assert_eq!(
            store.commit(transaction),
            Err(CommitError::Invalid),
            "two puts on one key, or a check on a put key, are invalid before any guard"
        );
    }
    assert_eq!(
        get(store, &duplicate.key()),
        None,
        "an invalid transaction applies nothing"
    );
    assert_eq!(
        get(store, &check_on_put.key()),
        None,
        "an invalid transaction applies nothing"
    );
    let full = puts(TRANSACTION_BOUND - 1, mint);
    assert_eq!(
        store.commit(build(1, &full)),
        Ok(()),
        "exactly the bound of guards and puts lands"
    );
    for record in &full {
        assert_eq!(
            get(store, &record.key()),
            stored(record, 1),
            "the bound's puts landed"
        );
    }
}

fn now_never_goes_back(store: &dyn RecordStore, other: &dyn RecordStore) {
    let first = store.now().expect("now answers");
    let second = store.now().expect("now answers");
    let third = other.now().expect("now answers");
    let fourth = store.now().expect("now answers");
    assert!(first <= second, "now never goes back");
    assert!(second <= third, "now never goes back across handles");
    assert!(third <= fourth, "now never goes back across handles");
}
