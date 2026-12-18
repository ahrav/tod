//! Call sequences made from a seed, over a small universe of keys and values, so that calls meet rows that
//! earlier calls of the sequence stored.

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    DueIndex, Expect, IndexEntry, PageLimit, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::records::{
    Alias, AliasSet, Authority, Budget, CancelRule, Cause, Claim, ClaimId, ClaimState, CommitId,
    CompartmentId, Component, ComponentName, ComponentVersion, Connection, ConnectionId,
    ConnectionState, ConnectorName, ConnectorVersion, ContentHash, CorrelationId, Cost,
    CredentialRef, DeliveredBy, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event, EventId,
    EventKind, EventStatus, EvidenceRef, FaultClass, FaultCode, FencingToken, GoalVersion, Hold,
    InstructionVersion, IntakeFailure, Key, Link, LinkId, LinkKind, Locator, ModelVersion, Note,
    NoteId, Operation, OperationId, OperationState, Origin, Outcome, PayloadRef, Position, Purpose,
    Receipt, RunId, SchemaVersion, Scope, ScopeId, ScopeName, ScopeState, Serves, SourceCursor,
    SourceId, Spend, Statement, Subject, SubjectId, SubjectKind, Task, TaskId, TaskState,
    Timestamp, TraceEntry, TraceId, TraceKind, Trigger, Wait, WaitState, WorkerId,
};

/// The reading of every store clock a sequence runs under.
pub const AT: Timestamp = Timestamp::from_millis(1_800_000_000_123);

/// SplitMix64: the draws of one seed are the same on every host.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    pub fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.draw() % bound as u64).expect("a draw below a usize")
    }

    /// True in `share` of 100 draws.
    pub fn chance(&mut self, share: usize) -> bool {
        self.below(100) < share
    }

    pub fn pick<T: Clone>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())].clone()
    }

    fn some<T>(&mut self, make: impl FnOnce(&mut Self) -> T) -> Option<T> {
        self.chance(50).then(|| make(self))
    }

    fn list<T>(&mut self, most: usize, mut make: impl FnMut(&mut Self) -> T) -> Vec<T> {
        (0..self.below(most + 1)).map(|_| make(self)).collect()
    }
}

const TIMES: [u64; 9] = [
    0,
    1,
    2,
    3,
    1 << 40,
    i64::MAX as u64,
    i64::MAX as u64 + 1,
    u64::MAX - 1,
    u64::MAX,
];
const LABELS: [&str; 3] = ["alpha", "beta", "alphabeta"];
const SOURCES: [&str; 5] = ["a", "ab", "b", "A", "B"];
const DELIVERY_KEYS: [&str; 4] = ["k", "bk", "K", "kk"];

fn time(rng: &mut Rng) -> Timestamp {
    Timestamp::from_millis(rng.pick(&TIMES))
}

/// One of six ids of a kind: two id times and three draws.
fn id<T>(rng: &mut Rng, mint: fn(Timestamp, u128) -> Option<T>) -> T {
    let at = Timestamp::from_millis(rng.pick(&[0, 5]));
    mint(at, rng.below(3) as u128).expect("an id time inside the id range")
}

fn label<T, E: std::fmt::Debug>(rng: &mut Rng, make: fn(&str) -> Result<T, E>) -> T {
    make(rng.pick(&LABELS)).expect("a valid label")
}

fn source(rng: &mut Rng) -> SourceId {
    SourceId::new(rng.pick(&SOURCES)).expect("a valid source")
}

fn delivery(rng: &mut Rng) -> DeliveryId {
    let key = DeliveryKey::new(rng.pick(&DELIVERY_KEYS)).expect("a valid key");
    DeliveryId::new(source(rng), key)
}

fn hash(rng: &mut Rng) -> ContentHash {
    ContentHash::of(rng.pick(&[b"one".as_slice(), b"two".as_slice()]))
}

fn cost(rng: &mut Rng) -> Cost {
    Cost::from_billionths(rng.pick(&[0, 7, u64::MAX]))
}

fn operation_id(rng: &mut Rng) -> OperationId {
    let scope = ScopeId::mint(Timestamp::from_millis(0), 0).expect("the least id time");
    let effect = EffectKind::new("alpha").expect("a valid label");
    let destination = label(rng, DestinationId::new);
    let task = id(rng, TaskId::mint);
    OperationId::derive(
        CompartmentId::of(scope),
        task,
        Serves::Goal,
        &effect,
        &destination,
    )
}

/// A key of `kind` out of the universe: one of six ids, of five or three texts, or of 18 operation ids.
pub fn key(rng: &mut Rng, kind: RecordKind) -> Key {
    match kind {
        RecordKind::Scope => Key::Scope(id(rng, ScopeId::mint)),
        RecordKind::Event => Key::Event(id(rng, EventId::mint)),
        RecordKind::Task => Key::Task(id(rng, TaskId::mint)),
        RecordKind::Wait => Key::Wait(id(rng, CorrelationId::mint)),
        RecordKind::Operation => Key::Operation(operation_id(rng)),
        RecordKind::TraceEntry => Key::TraceEntry(id(rng, TraceId::mint)),
        RecordKind::Subject => Key::Subject(id(rng, SubjectId::mint)),
        RecordKind::Link => Key::Link(id(rng, LinkId::mint)),
        RecordKind::Claim => Key::Claim(id(rng, ClaimId::mint)),
        RecordKind::SourceCursor => Key::SourceCursor(source(rng)),
        RecordKind::Note => Key::Note(id(rng, NoteId::mint)),
        RecordKind::Spend => Key::Spend(id(rng, ScopeId::mint)),
        RecordKind::Connection => Key::Connection(label(rng, ConnectionId::new)),
    }
}

/// The kinds in the shares a sequence draws them: the kinds with the most index entries three times each.
const DRAWN: [RecordKind; 19] = [
    RecordKind::Scope,
    RecordKind::Event,
    RecordKind::Event,
    RecordKind::Event,
    RecordKind::Task,
    RecordKind::Task,
    RecordKind::Task,
    RecordKind::Wait,
    RecordKind::Wait,
    RecordKind::Wait,
    RecordKind::Operation,
    RecordKind::TraceEntry,
    RecordKind::Subject,
    RecordKind::Link,
    RecordKind::Claim,
    RecordKind::SourceCursor,
    RecordKind::Note,
    RecordKind::Spend,
    RecordKind::Connection,
];

pub fn any_key(rng: &mut Rng) -> Key {
    let kind = rng.pick(&DRAWN);
    key(rng, kind)
}

fn evidence(rng: &mut Rng) -> Vec<EvidenceRef> {
    rng.list(3, |rng| match rng.below(3) {
        0 => EvidenceRef::Event(id(rng, EventId::mint)),
        1 => EvidenceRef::Trace(id(rng, TraceId::mint)),
        _ => EvidenceRef::Blob(hash(rng)),
    })
}

fn failure(rng: &mut Rng) -> IntakeFailure {
    let kind = rng.pick(&[
        PortErrorKind::Unavailable,
        PortErrorKind::Refused,
        PortErrorKind::OutcomeUnknown,
    ]);
    IntakeFailure::new(time(rng), PortError::new(kind, rng.pick(&LABELS)))
}

/// The scope, the compartment and the time a record of the sequence is made with.
struct Home {
    scope: ScopeId,
    compartment: CompartmentId,
    at: Timestamp,
}

fn scope_row(rng: &mut Rng, id: ScopeId, home: &Home) -> Scope {
    let budget = Budget::capped_at(cost(rng));
    let mut row = Scope::new(id, Authority::empty(), budget, home.compartment, home.at);
    row.parent = rng.some(|rng| self::id(rng, ScopeId::mint));
    row.goal_version = GoalVersion::new(rng.pick(&[1, 2, u64::MAX])).expect("a valid version");
    if rng.chance(50) {
        row.authority = row.authority.with_read(home.compartment);
    }
    if rng.chance(50) {
        row.authority = row.authority.with_publish(label(rng, DestinationId::new));
    }
    row.name = label(rng, ScopeName::new);
    let aliases = [
        label(rng, Alias::new),
        Alias::new("Gamma ").expect("an alias"),
    ];
    let count = rng.below(3);
    row.aliases = AliasSet::new(aliases.into_iter().take(count)).expect("two aliases or fewer");
    row.purpose = rng.some(|rng| label(rng, Purpose::new));
    row.state = rng.pick(&[ScopeState::Active, ScopeState::Archived]);
    row.paused_at = rng.some(time);
    row.scope = home.scope;
    row
}

fn event_row(rng: &mut Rng, id: EventId, home: &Home) -> Event {
    let kind = label(rng, EventKind::new);
    let (scope, compartment) = (home.scope, home.compartment);
    let mut row = Event::new(
        id,
        delivery(rng),
        kind,
        hash(rng),
        scope,
        compartment,
        home.at,
    );
    row.subjects = rng.list(3, |rng| self::id(rng, SubjectId::mint));
    row.status = rng.pick(&[
        EventStatus::Pending,
        EventStatus::Pending,
        EventStatus::Handled,
    ]);
    row.task = rng.some(|rng| self::id(rng, TaskId::mint));
    row.correlation_id = rng.some(|rng| self::id(rng, CorrelationId::mint));
    row.delivered_by = match rng.below(3) {
        0 => DeliveredBy::Unrecorded,
        1 => DeliveredBy::Internal,
        _ => DeliveredBy::Connection(label(rng, ConnectionId::new)),
    };
    row
}

fn task_row(rng: &mut Rng, id: TaskId, home: &Home) -> Task {
    let serves = match rng.some(|rng| self::id(rng, SubjectId::mint)) {
        Some(finding) => Serves::Finding(finding),
        None => Serves::Goal,
    };
    let mut row = Task::new(id, serves, home.scope, home.compartment, home.at);
    row.parent_task = rng.some(|rng| self::id(rng, TaskId::mint));
    if rng.chance(50) {
        row.lease_holder = Some(self::id(rng, WorkerId::mint));
        row.lease_expires_at = Some(time(rng));
    }
    let tokens = [0, 1, 2, 2 | 1 << 32, u64::MAX];
    row.fencing_token = FencingToken::new(rng.pick(&tokens)).expect("a valid token");
    row.state = rng.pick(&[
        TaskState::Pending,
        TaskState::Running,
        TaskState::Waiting,
        TaskState::Done,
        TaskState::Cancelled,
    ]);
    (row.exposed, row.read_private, row.woken) = (rng.chance(50), rng.chance(50), rng.chance(50));
    row.grants_since_step = rng.pick(&[0, 1, u32::MAX]);
    row
}

fn wait_row(rng: &mut Rng, id: CorrelationId, home: &Home) -> Wait {
    let (trigger, cancel) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let task = self::id(rng, TaskId::mint);
    let (scope, compartment) = (home.scope, home.compartment);
    let mut row = Wait::new(
        id,
        task,
        trigger,
        time(rng),
        cancel,
        scope,
        compartment,
        home.at,
    );
    row.state = rng.pick(&[
        WaitState::Open,
        WaitState::Open,
        WaitState::Completed,
        WaitState::TimedOut,
        WaitState::Cancelled,
    ]);
    row
}

fn operation_row(rng: &mut Rng, id: OperationId, home: &Home) -> Operation {
    let (task, destination) = (self::id(rng, TaskId::mint), label(rng, DestinationId::new));
    let (scope, compartment) = (home.scope, home.compartment);
    let mut row = Operation::new(
        id,
        task,
        hash(rng),
        destination,
        scope,
        compartment,
        home.at,
    );
    row.receipt = rng.some(|rng| label(rng, Receipt::new));
    row.state = rng.pick(&[
        OperationState::Intended,
        OperationState::Dispatched,
        OperationState::Confirmed,
        OperationState::Failed,
        OperationState::Unknown,
    ]);
    row
}

fn trace_row(rng: &mut Rng, id: TraceId, home: &Home) -> TraceEntry {
    let (task, run) = (self::id(rng, TaskId::mint), self::id(rng, RunId::mint));
    let kind = label(rng, TraceKind::new);
    let payload = match rng.some(|rng| label(rng, Locator::new)) {
        Some(locator) => PayloadRef::Fetchable {
            locator,
            hash: hash(rng),
        },
        None => PayloadRef::Stored(hash(rng)),
    };
    let (scope, compartment) = (home.scope, home.compartment);
    let mut row = TraceEntry::new(
        id,
        task,
        run,
        kind,
        payload,
        cost(rng),
        scope,
        compartment,
        home.at,
    );
    row.model_version = rng.some(|rng| label(rng, ModelVersion::new));
    row.instruction_version = rng.some(|rng| label(rng, InstructionVersion::new));
    row.trace = rng.some(|rng| self::id(rng, TraceId::mint));
    row.cause = match rng.below(3) {
        0 => Cause::Legacy,
        1 => Cause::Unrecorded,
        _ => Cause::By(any_key(rng)),
    };
    row.inputs = rng.list(3, any_key);
    (row.started_at, row.ended_at) = (rng.some(time), rng.some(time));
    row.component = rng.some(|rng| {
        Component::new(
            label(rng, ComponentName::new),
            label(rng, ComponentVersion::new),
        )
    });
    row.outcome = rng.some(|rng| match rng.some(|rng| label(rng, FaultCode::new)) {
        Some(code) => Outcome::failed(rng.pick(&[FaultClass::Timeout, FaultClass::Conflict]), code),
        None => Outcome::Completed,
    });
    row
}

fn subject_row(rng: &mut Rng, id: SubjectId, home: &Home) -> Subject {
    let kind = label(rng, SubjectKind::new);
    let mut row = Subject::new(id, kind, home.scope, home.compartment, home.at);
    row.aliases = rng.list(3, |rng| label(rng, Alias::new));
    row
}

fn link_row(rng: &mut Rng, id: LinkId, home: &Home) -> Link {
    let (from, to) = (
        self::id(rng, SubjectId::mint),
        self::id(rng, SubjectId::mint),
    );
    let kind = label(rng, LinkKind::new);
    let origin = rng.pick(&[
        Origin::Extractor,
        Origin::Agent,
        Origin::Owner,
        Origin::Owner,
    ]);
    let (scope, compartment) = (home.scope, home.compartment);
    let mut row = Link::new(id, from, to, kind, origin, scope, compartment, home.at);
    row.evidence = evidence(rng);
    row.checked_commit = rng.some(|rng| label(rng, CommitId::new));
    row
}

fn claim_row(rng: &mut Rng, id: ClaimId, home: &Home) -> Claim {
    let subject = self::id(rng, SubjectId::mint);
    let (statement, run) = (label(rng, Statement::new), self::id(rng, RunId::mint));
    let untrusted = rng.chance(50);
    let (scope, compartment) = (home.scope, home.compartment);
    let mut row = Claim::new(
        id,
        subject,
        statement,
        run,
        untrusted,
        scope,
        compartment,
        home.at,
    );
    row.evidence = evidence(rng);
    row.state = rng.pick(&[
        ClaimState::Claimed,
        ClaimState::Verified,
        ClaimState::Disputed,
    ]);
    row
}

fn cursor_row(rng: &mut Rng, source: SourceId, home: &Home) -> SourceCursor {
    let stale = rng.pick(&[1, 2, u64::MAX]);
    let mut row = SourceCursor::new(source, stale, home.scope, home.compartment, home.at);
    row.position = Position::new(rng.pick(&[1, 2, u64::MAX])).expect("a valid position");
    row.checked_at = rng.some(time);
    row.last_failure = rng.some(failure);
    row.pending_after_ms = rng.pick(&[1, 2, u64::MAX]);
    row.pending_alert_at = rng.some(time);
    row
}

fn note_row(rng: &mut Rng, id: NoteId, home: &Home) -> Note {
    let mut row = Note::new(id, hash(rng), home.scope, home.compartment, home.at);
    row.subjects = rng.list(3, |rng| self::id(rng, SubjectId::mint));
    row.sources = rng.list(3, any_key);
    if rng.below(400) == 0 {
        // 70,000 subject ids encode to more than `MAX_BODY_LEN` bytes.
        row.subjects = vec![self::id(rng, SubjectId::mint); 70_000];
    }
    row
}

fn spend_row(rng: &mut Rng, key: ScopeId, home: &Home) -> Spend {
    let mut row = Spend::new(key, home.compartment, home.at);
    row.settled = cost(rng);
    row.holds = rng.list(3, |rng| {
        Hold::new(self::id(rng, CorrelationId::mint), cost(rng), time(rng))
    });
    row
}

fn connection_row(rng: &mut Rng, id: ConnectionId, home: &Home) -> Connection {
    let (connector, version) = (
        label(rng, ConnectorName::new),
        label(rng, ConnectorVersion::new),
    );
    let (scope, compartment) = (home.scope, home.compartment);
    let mut row = Connection::new(
        id,
        connector,
        version,
        hash(rng),
        scope,
        compartment,
        home.at,
    );
    row.definition = rng.some(hash);
    row.credentials = rng.list(3, |rng| label(rng, CredentialRef::new));
    row.state = rng.pick(&[
        ConnectionState::Proposed,
        ConnectionState::Admitted,
        ConnectionState::Suspended,
        ConnectionState::Revoked,
    ]);
    row
}

/// A record of `kind` under a key of the universe, with every field drawn. Three of 100 carry a schema version
/// off the kind's level.
pub fn record(rng: &mut Rng, kind: RecordKind) -> Record {
    let home = Home {
        scope: id(rng, ScopeId::mint),
        compartment: CompartmentId::of(id(rng, ScopeId::mint)),
        at: time(rng),
    };
    let mut record = match key(rng, kind) {
        Key::Scope(id) => Record::Scope(scope_row(rng, id, &home)),
        Key::Event(id) => Record::Event(event_row(rng, id, &home)),
        Key::Task(id) => Record::Task(task_row(rng, id, &home)),
        Key::Wait(id) => Record::Wait(wait_row(rng, id, &home)),
        Key::Operation(id) => Record::Operation(operation_row(rng, id, &home)),
        Key::TraceEntry(id) => Record::TraceEntry(trace_row(rng, id, &home)),
        Key::Subject(id) => Record::Subject(subject_row(rng, id, &home)),
        Key::Link(id) => Record::Link(link_row(rng, id, &home)),
        Key::Claim(id) => Record::Claim(claim_row(rng, id, &home)),
        Key::SourceCursor(source) => Record::SourceCursor(cursor_row(rng, source, &home)),
        Key::Note(id) => Record::Note(note_row(rng, id, &home)),
        Key::Spend(id) => Record::Spend(spend_row(rng, id, &home)),
        Key::Connection(id) => Record::Connection(connection_row(rng, id, &home)),
    };
    if rng.chance(3) {
        let level = kind.level().get();
        let off = rng.pick(&[level + 1, level | 1 << 32, u64::MAX, level.max(2) - 1]);
        if off != level {
            let version = SchemaVersion::new(off).expect("a version of 1 or more");
            *crate::broken::schema_mut(&mut record) = version;
        }
    }
    record
}

/// The handle of a store that a call goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    First,
    Other,
    Stopped,
}

/// One call of the port. `Reopen` drops every handle of a store that outlives its handles and opens it again.
#[derive(Debug, Clone)]
pub enum Call {
    Now,
    MaxVersion,
    Get(Key),
    Scan(RecordKind),
    EventByDelivery(DeliveryId),
    Summary(SourceId),
    PendingByCorrelation(CorrelationId, Option<EventId>, PageLimit),
    OpenWaits(TaskId, Option<CorrelationId>, PageLimit),
    With(IndexEntry, Option<Key>, PageLimit),
    Due(DueIndex, Timestamp, Option<(Timestamp, Key)>, PageLimit),
    Commit(Transaction),
    Reopen,
}

fn limit(rng: &mut Rng) -> PageLimit {
    PageLimit::new(rng.pick(&[1, 2, 3, 64])).expect("a limit from 1 to the page bound")
}

fn entry_time(rng: &mut Rng) -> Timestamp {
    // A task with an expiry is claimable from one millisecond past it.
    Timestamp::from_millis(rng.pick(&TIMES).saturating_add(rng.below(2) as u64))
}

fn entry(rng: &mut Rng) -> IndexEntry {
    match rng.below(13) {
        0 => IndexEntry::Delivery(delivery(rng)),
        1 => IndexEntry::PendingSource(source(rng)),
        2 => IndexEntry::PendingCorrelation(id(rng, CorrelationId::mint)),
        3 => IndexEntry::OpenWaitTask(id(rng, TaskId::mint)),
        4 => IndexEntry::OperationTask(id(rng, TaskId::mint)),
        5 => IndexEntry::OwnerLinkTo(id(rng, SubjectId::mint)),
        6 => IndexEntry::ResultOf(id(rng, SubjectId::mint)),
        7 => IndexEntry::ChildOf(id(rng, TaskId::mint)),
        8 => IndexEntry::PendingEventTask(id(rng, TaskId::mint)),
        9 => IndexEntry::WaitTask(id(rng, TaskId::mint)),
        10 => IndexEntry::ClaimableFrom(entry_time(rng)),
        11 => IndexEntry::OpenWaitDeadline(entry_time(rng)),
        _ => IndexEntry::Source,
    }
}

/// A cursor key: of `kind` in six of ten draws, else of any kind.
fn cursor(rng: &mut Rng, kind: RecordKind) -> Key {
    if rng.chance(60) {
        key(rng, kind)
    } else {
        any_key(rng)
    }
}

const EXPECTS: [Expect; 7] = [
    Expect::Absent,
    Expect::Version(0),
    Expect::Version(1),
    Expect::Version(2),
    Expect::Version(3),
    Expect::Version(1 | 1 << 32),
    Expect::Version(u64::MAX),
];

/// The expectation that holds on `oracle`'s row of `key` in eight of ten draws, else one of `EXPECTS`.
fn expect(rng: &mut Rng, oracle: &dyn RecordStore, key: &Key) -> Expect {
    if rng.chance(20) {
        return rng.pick(&EXPECTS);
    }
    match oracle.get(key) {
        Ok(Some(row)) => Expect::Version(row.version()),
        _ => Expect::Absent,
    }
}

fn token(rng: &mut Rng, oracle: &dyn RecordStore, task: TaskId) -> FencingToken {
    let stored = match oracle.get(&Key::Task(task)) {
        Ok(Some(row)) => match row.record() {
            Record::Task(row) => Some(row.fencing_token),
            _ => None,
        },
        _ => None,
    };
    match stored {
        Some(stored) if rng.chance(80) => stored,
        _ => FencingToken::new(rng.pick(&[0, 1, 2, 2 | 1 << 32, u64::MAX])).expect("a valid token"),
    }
}

/// A transaction of up to four puts and two guards; two of 100 hold 58 to 65 guards beside one put or none.
/// `oracle` is read for the expectations that hold and for the record a key holds.
pub fn transaction(rng: &mut Rng, oracle: &dyn RecordStore) -> Transaction {
    let (guards, puts) = if rng.chance(2) {
        (58 + rng.below(8), rng.below(2))
    } else {
        (rng.below(3), rng.below(5))
    };
    let mut transaction = Transaction::new();
    let mut put_keys = Vec::new();
    for _ in 0..puts {
        let kind = rng.pick(&DRAWN);
        let record = record(rng, kind);
        // Six of 100 puts on a held key carry the record the key holds.
        let record = match oracle.get(&record.key()) {
            Ok(Some(row)) if rng.chance(6) => row.into_record(),
            _ => record,
        };
        let key = record.key();
        let expect = expect(rng, oracle, &key);
        put_keys.push(key);
        transaction = transaction.put(record, expect);
    }
    for _ in 0..guards {
        if rng.chance(20) {
            let task = id(rng, TaskId::mint);
            transaction = transaction.fence(task, token(rng, oracle, task));
        } else {
            let key = match put_keys.first() {
                Some(key) if rng.chance(4) => key.clone(),
                _ => any_key(rng),
            };
            let expect = expect(rng, oracle, &key);
            transaction = transaction.check(key, expect);
        }
    }
    transaction
}

/// The next call of a sequence and the handle it goes to. `oracle` is read for expectations that hold.
pub fn call(rng: &mut Rng, oracle: &dyn RecordStore) -> (Handle, Call) {
    let handle = match rng.below(10) {
        0..=5 => Handle::First,
        6..=8 => Handle::Other,
        _ => Handle::Stopped,
    };
    let call = match rng.below(100) {
        0..=1 => Call::Now,
        2 => Call::MaxVersion,
        3..=4 => Call::Reopen,
        5..=14 => Call::Get(any_key(rng)),
        15..=24 => Call::Scan(rng.pick(&RecordKind::ALL)),
        25..=29 => Call::EventByDelivery(delivery(rng)),
        30..=34 => Call::Summary(source(rng)),
        35..=38 => {
            let after = rng.some(|rng| id(rng, EventId::mint));
            Call::PendingByCorrelation(id(rng, CorrelationId::mint), after, limit(rng))
        }
        39..=42 => {
            let after = rng.some(|rng| id(rng, CorrelationId::mint));
            Call::OpenWaits(id(rng, TaskId::mint), after, limit(rng))
        }
        43..=52 => {
            let entry = entry(rng);
            let after = rng.some(|rng| cursor(rng, entry.kind()));
            Call::With(entry, after, limit(rng))
        }
        53..=59 => {
            let index = rng.pick(&[DueIndex::ClaimableFrom, DueIndex::OpenWaitDeadline]);
            let after = rng.some(|rng| (entry_time(rng), cursor(rng, index.kind())));
            Call::Due(index, entry_time(rng), after, limit(rng))
        }
        _ => Call::Commit(transaction(rng, oracle)),
    };
    (handle, call)
}
