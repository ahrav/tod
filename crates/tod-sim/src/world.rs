//! The world of a run: the fixture, the observer's reads, the snapshot builder and the slot fill.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    CommitError, Expect, IndexEntry, PageLimit, Record, RecordKind, RecordStore, TRANSACTION_BOUND,
    Transaction, Versioned,
};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::predicates::{DestinationLog, HeldWrite, Snapshot, SourceLog};
use tod_core::records::{
    Authority, Budget, Claim, ClaimId, ClaimState, CompartmentId, ContentHash, CorrelationId, Cost,
    DeliveryId, DeliveryKey, DestinationId, Event, EventStatus, EvidenceRef, Key, Link, LinkId,
    LinkKind, Origin, Position, RunId, Scope, ScopeId, SourceCursor, SourceId, Statement, Subject,
    SubjectId, SubjectKind, Task, TaskId, Timestamp, WaitState, WorkerId,
};
use tod_core::verbs::Lease;
use tod_kernel::Kernel;

use crate::ports::{
    Call, Engine, Gate, Grant, Keys, Outcome, Probe, Reading, SlotId, Verb, hold, wired,
};

pub const JUDGES: &str = "judges";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureSource {
    pub source: SourceId,
    pub stale_after_ms: u64,
    /// The cap of the scope that the fixture makes for the source.
    pub cap: Cost,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixture {
    pub sources: Vec<FixtureSource>,
    pub destinations: Vec<DestinationId>,
    pub subjects: usize,
    /// Each `ladders` entry specifies a rung count. Each rung takes the next rung as its parent; the last rung
    /// takes `root` as its parent.
    pub ladders: Vec<usize>,
    /// A positive `links` value creates the `judges` compartment.
    pub links: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judged {
    pub compartment: CompartmentId,
    pub grant: Authority,
    pub narrowed: Authority,
    pub last: Vec<ClaimId>,
}

pub struct Filled {
    pub kernel: Kernel,
    pub ports: Ports,
    pub gate: Arc<Gate>,
    pub worker: WorkerId,
}

struct Seat {
    adapters: Arc<InMemoryPorts>,
    offset: i64,
}

/// Beside the sources that stored cursors name, the snapshot reads the fixture's sources and destinations, the
/// source of each slot's intake `read` or `ack` and the destination of each slot's `deliver` or `lookup`, each
/// added once the adapter returned, whatever it answered. Among the readers, a partial list: I1.b reads a
/// source's acknowledgement there; I2.i a destination's held writes; I2.m an `Unknown` operation's held write
/// and, with none, its send; and the step rule `i6_c` the operation's send in the earlier snapshot, with the
/// held write's receipt for a `Confirmed` answer and no held write for a `Failed` one.
struct Names {
    sources: BTreeSet<SourceId>,
    destinations: BTreeSet<DestinationId>,
}

/// `after` adds the call's source or destination to the world's names, releases their lock and then calls the
/// run's engine, so a snapshot taken inside the engine's `after` reads that name.
struct Watch {
    engine: Arc<dyn Engine>,
    names: Arc<Mutex<Names>>,
}

impl Engine for Watch {
    fn before(&self, slot: SlotId, call: &Call) -> Grant {
        self.engine.before(slot, call)
    }

    fn after(&self, slot: SlotId, call: &Call, outcome: &Outcome) {
        match &call.keys {
            Keys::Source(source) => {
                hold(&self.names, NAMES).sources.insert(source.clone());
            }
            Keys::Operation(_, to) => {
                hold(&self.names, NAMES).destinations.insert(to.clone());
            }
            Keys::None | Keys::Puts(_) => {}
        }
        self.engine.after(slot, call, outcome);
    }

    fn start(&self, slot: SlotId, verb: &Verb, lease: Option<&Lease>) {
        self.engine.start(slot, verb, lease);
    }

    fn end(&self, slot: SlotId, verb: &Verb, probe: Option<&Probe>) {
        self.engine.end(slot, verb, probe);
    }

    fn local(&self, slot: SlotId) -> bool {
        self.engine.local(slot)
    }

    fn reading(&self, slot: SlotId, read: &dyn Fn() -> Reading) {
        self.engine.reading(slot, read);
    }

    fn sent(&self, correlation: CorrelationId, quote: Cost, billed: Cost, lost: bool) {
        self.engine.sent(correlation, quote, billed, lost);
    }
}

const NAMES: &str = "the world's names";

pub struct World {
    #[cfg(test)]
    pub(crate) snapshot_builds: Option<Arc<std::sync::atomic::AtomicU64>>,
    host: InMemoryPorts,
    fixture: Fixture,
    subjects: Vec<SubjectId>,
    ladders: Vec<Vec<ScopeId>>,
    judged: Option<Judged>,
    pushes: Mutex<BTreeMap<SourceId, Vec<DeliveryKey>>>,
    seats: Mutex<BTreeMap<SlotId, Seat>>,
    names: Arc<Mutex<Names>>,
    pub(crate) no_cause: bool,
}

const fn shifted(at: Timestamp, offset: i64) -> Timestamp {
    let shifted = at.as_millis().checked_add_signed(offset);
    Timestamp::from_millis(shifted.expect("a slot clock at its offset is a valid timestamp"))
}

fn checked<T>(minted: Option<T>) -> T {
    minted.expect("the store clock lies inside the time range of an id")
}

/// # Panics
///
/// Where the ordinal of `position` does not fit in `usize`, naming the source and the ordinal.
fn length(source: &SourceId, position: Position) -> usize {
    let ordinal = position.get();
    let fits = usize::try_from(ordinal);
    fits.unwrap_or_else(|_| {
        panic!("the push ordinal {ordinal} of source {source:?} does not fit in usize")
    })
}

fn stored<T>(read: Result<T, tod_core::port_error::PortError>) -> T {
    read.expect("the in-memory store answers every read")
}

impl World {
    /// Builds a world from a known-valid scenario fixture. For caller-supplied fixtures use [`Self::try_new`].
    ///
    /// # Panics
    ///
    /// Panics if `start` is outside the id time range or the store refuses a fixture record, as it does where
    /// the fixture lists a source twice.
    pub fn new(seed: u64, start: Timestamp, fixture: Fixture) -> Self {
        Self::try_new(seed, start, fixture)
            .expect("a fresh store takes the fixture's records, each source named once")
    }

    /// Builds a private world, returning it only after all fixture records have been committed.
    /// Returns [`CommitError::Invalid`] if `start` falls outside the `ScopeId` time range.
    pub fn try_new(seed: u64, start: Timestamp, fixture: Fixture) -> Result<Self, CommitError> {
        let host = InMemoryPorts::new(seed).worker();
        host.record_store().set(start);
        let entropy = host.ports().entropy;
        let scope = || ScopeId::mint(start, entropy.next_u128());
        let judges = (fixture.links > 0).then(|| scope().ok_or(CommitError::Invalid));
        let judges = judges.transpose()?.map(CompartmentId::of);
        let root = scope().ok_or(CommitError::Invalid)?;
        let scopes: Vec<ScopeId> = fixture.sources.iter().map(|_| checked(scope())).collect();
        let compartments = scopes.iter().copied().chain([root]).map(CompartmentId::of);
        let authority = compartments.fold(Authority::empty(), Authority::with_read);
        let publish = fixture.destinations.iter().cloned();
        let narrowed = publish.fold(authority, Authority::with_publish);
        let authority = judges
            .into_iter()
            .fold(narrowed.clone(), Authority::with_read);
        let budget = Budget::capped_at(Cost::from_billionths(0));
        let grant =
            |id: ScopeId| Scope::new(id, authority.clone(), budget, CompartmentId::of(id), start);
        let mut records = vec![Record::Scope(grant(root))];
        for (id, plan) in scopes.into_iter().zip(&fixture.sources) {
            let compartment = CompartmentId::of(id);
            let bound = plan.stale_after_ms;
            let cursor = SourceCursor::new(plan.source.clone(), bound, id, compartment, start);
            let mut delegated = grant(id);
            delegated.parent = Some(root);
            delegated.budget = Budget::capped_at(plan.cap);
            records.extend([Record::Scope(delegated), Record::SourceCursor(cursor)]);
        }
        let finding = SubjectKind::new("finding").expect("a valid label");
        let subjects: Vec<SubjectId> = (0..fixture.subjects)
            .map(|_| checked(SubjectId::mint(start, entropy.next_u128())))
            .collect();
        records.extend(subjects.iter().map(|&id| {
            let subject = Subject::new(id, finding.clone(), root, CompartmentId::of(root), start);
            Record::Subject(subject)
        }));
        let mut ladders = Vec::new();
        for &length in &fixture.ladders {
            let rungs: Vec<ScopeId> = (0..length).map(|_| checked(scope())).collect();
            for (at, &id) in rungs.iter().enumerate() {
                let mut rung = grant(id);
                rung.parent = Some(rungs.get(at + 1).copied().unwrap_or(root));
                records.push(Record::Scope(rung));
            }
            ladders.push(rungs);
        }
        let judged = judges.map(|compartment| {
            let kind = LinkKind::new(JUDGES).expect("a valid label");
            let statement = Statement::new("the verifier ran the copy this result cites");
            let statement = statement.expect("a valid statement");
            let mut last = Vec::new();
            for (at, &finding) in subjects.iter().enumerate() {
                let mut links: Vec<LinkId> = (0..fixture.links)
                    .map(|_| checked(LinkId::mint(start, entropy.next_u128())))
                    .collect();
                links.sort_unstable();
                for (n, id) in links.into_iter().enumerate() {
                    let copy = EvidenceRef::Blob(ContentHash::of(format!("{at}/{n}").as_bytes()));
                    let from = checked(SubjectId::mint(start, entropy.next_u128()));
                    let owner = Origin::Owner;
                    let mut link = Link::new(
                        id,
                        from,
                        finding,
                        kind.clone(),
                        owner,
                        root,
                        compartment,
                        start,
                    );
                    link.evidence = vec![copy];
                    let result = checked(ClaimId::mint(start, entropy.next_u128()));
                    let run = checked(RunId::mint(start, entropy.next_u128()));
                    let said = statement.clone();
                    let mut claim =
                        Claim::new(result, finding, said, run, false, root, compartment, start);
                    claim.state = ClaimState::Verified;
                    claim.evidence = vec![copy];
                    records.extend([Record::Link(link), Record::Claim(claim)]);
                    if n + 1 == fixture.links {
                        last.push(result);
                    }
                }
            }
            Judged {
                compartment,
                grant: authority.clone(),
                narrowed: narrowed.clone(),
                last,
            }
        });
        for chunk in records.chunks(TRANSACTION_BOUND) {
            let puts = chunk.iter().cloned();
            let setup = puts.fold(Transaction::new(), |t, r| t.put(r, Expect::Absent));
            host.record_store().commit(setup)?;
        }
        let names = Names {
            sources: fixture
                .sources
                .iter()
                .map(|plan| &plan.source)
                .cloned()
                .collect(),
            destinations: fixture.destinations.iter().cloned().collect(),
        };
        Ok(Self {
            #[cfg(test)]
            snapshot_builds: None,
            host,
            fixture,
            subjects,
            ladders,
            judged,
            pushes: Mutex::new(BTreeMap::new()),
            seats: Mutex::new(BTreeMap::new()),
            names: Arc::new(Mutex::new(names)),
            no_cause: false,
        })
    }

    /// The unwrapped host handle, for the observer's reads and a test's setup. Arrivals go through `push`, which
    /// keeps the world's log of pushes, and clock moves through `move_store`.
    pub const fn host(&self) -> &InMemoryPorts {
        &self.host
    }

    pub const fn fixture(&self) -> &Fixture {
        &self.fixture
    }

    pub const fn judged(&self) -> Option<&Judged> {
        self.judged.as_ref()
    }

    /// The rung ids of each ladder, from the rung farthest from the root to the root's child.
    pub fn ladders(&self) -> &[Vec<ScopeId>] {
        &self.ladders
    }

    pub(crate) fn read(&self, key: &Key) -> Option<Record> {
        self.stored(key).map(Versioned::into_record)
    }

    /// The record the store holds under `key` with its version, read through the host handle.
    pub(crate) fn stored(&self, key: &Key) -> Option<Versioned> {
        stored(self.host.record_store().get(key))
    }

    pub(crate) fn task(&self, id: TaskId) -> Option<Task> {
        match self.read(&Key::Task(id))? {
            Record::Task(task) => Some(task),
            _ => None,
        }
    }

    pub(crate) fn unique_event(&self, delivery: &DeliveryId) -> Option<Event> {
        let entry = IndexEntry::Delivery(delivery.clone());
        let two = PageLimit::new(2).expect("two fits in one page");
        let mut matches = stored(self.host.record_store().records_with(&entry, None, two));
        if matches.len() != 1 {
            return None;
        }
        match matches.pop()?.into_record() {
            Record::Event(event) if event.correlation_id.is_none() => Some(event),
            _ => None,
        }
    }

    pub(crate) fn task_operations(&self, task: TaskId) -> Vec<tod_core::records::Operation> {
        let entry = IndexEntry::OperationTask(task);
        let mut operations = Vec::new();
        let mut after = None;
        loop {
            let page = stored(self.host.record_store().records_with(
                &entry,
                after.as_ref(),
                PageLimit::MAX,
            ));
            let last_page = page.len() < PageLimit::MAX.get();
            after = page.last().map(|row| row.record().key());
            operations.extend(page.into_iter().filter_map(|row| match row.into_record() {
                Record::Operation(operation) => Some(operation),
                _ => None,
            }));
            if last_page {
                return operations;
            }
        }
    }

    pub(crate) fn holds_write(&self, operation: &tod_core::records::Operation) -> bool {
        let to = &operation.destination;
        hold(&self.names, NAMES).destinations.contains(to)
            && self
                .host
                .destination()
                .writes(to)
                .iter()
                .any(|write| write.operation_id() == operation.id)
    }

    /// The subject that the fixture minted at `ordinal`, counting from 0.
    ///
    /// # Panics
    ///
    /// Where the fixture holds no subject of that ordinal.
    pub fn subject(&self, ordinal: usize) -> SubjectId {
        self.subjects[ordinal]
    }

    /// Pushes `arrival` to the fixture's source at ordinal `source` through the host handle, logs its key for
    /// the snapshot, and returns the intake's position of the push.
    ///
    /// # Panics
    ///
    /// Where the fixture holds no source of that ordinal.
    pub fn push(&self, source: usize, arrival: Arrival) -> Position {
        let source = &self.fixture.sources[source].source;
        let mut pushes = hold(&self.pushes, "the world's pushes");
        let log = pushes.entry(source.clone()).or_default();
        log.push(arrival.key().clone());
        drop(pushes);
        self.host.intake().push(source, arrival)
    }

    pub fn pushed(&self) -> usize {
        let pushes = hold(&self.pushes, "the world's pushes");
        pushes.values().map(Vec::len).sum()
    }

    pub(crate) fn pushed_on(&self, source: &SourceId) -> usize {
        hold(&self.pushes, "the world's pushes")
            .get(source)
            .map_or(0, Vec::len)
    }

    /// The cap that the fixture gives the scope of each source.
    pub(crate) fn caps(&self) -> BTreeMap<ScopeId, Cost> {
        let capped = self.fixture.sources.iter().filter_map(|plan| {
            let Record::SourceCursor(cursor) =
                self.read(&Key::SourceCursor(plan.source.clone()))?
            else {
                return None;
            };
            Some((cursor.scope, plan.cap))
        });
        capped.collect()
    }

    pub(crate) fn open_holds(&self) -> u32 {
        let rows = stored(self.host.record_store().scan(RecordKind::Spend));
        let holds = rows.iter().map(|row| match row.record() {
            Record::Spend(row) => row.holds.len(),
            _ => 0,
        });
        u32::try_from(holds.sum::<usize>()).unwrap_or(u32::MAX)
    }

    pub(crate) fn needs_pump(&self, source: &SourceId) -> bool {
        let position = match self.read(&Key::SourceCursor(source.clone())) {
            Some(Record::SourceCursor(cursor)) if cursor.last_failure.is_some() => return true,
            Some(Record::SourceCursor(cursor)) => cursor.position,
            _ => Position::START,
        };
        let pushed = u64::try_from(self.pushed_on(source)).expect("a count of pushes fits in u64");
        pushed > position.get() || self.host.intake().acked(source) < position
    }

    pub(crate) fn pending_events(&self, source: &SourceId) -> Vec<Event> {
        let rows = stored(self.host.record_store().scan(RecordKind::Event)).into_iter();
        let events = rows.filter_map(|row| match row.into_record() {
            Record::Event(event) => Some(event),
            _ => None,
        });
        let listed = |event: &Event| {
            event.status == EventStatus::Pending && event.delivery_id.source() == source
        };
        events.filter(listed).collect()
    }

    /// `sweeps` returns a positive budget when `needs_pump(source)` is true, an `Open` wait is due, or a pending
    /// event names an `Open` wait or has neither a task nor a correlation id. Otherwise it returns 0.
    /// The budget counts slack passes.
    pub(crate) fn sweeps(&self, source: &SourceId, page: PageLimit) -> usize {
        let now = self.store_time();
        let open = |id| matches!(self.read(&Key::Wait(id)), Some(Record::Wait(wait)) if wait.state == WaitState::Open);
        let waits = stored(self.host.record_store().scan(RecordKind::Wait));
        let due = |row: &&Versioned| matches!(row.record(), Record::Wait(wait) if wait.state == WaitState::Open && wait.deadline <= now);
        let due = waits.iter().filter(due).count();
        let pending = self.pending_events(source);
        let listed = |event: &Event| event.correlation_id.map_or(event.task.is_none(), open);
        if due == 0 && !pending.iter().any(listed) && !self.needs_pump(source) {
            return 0;
        }
        2 * (pending.len().div_ceil(page.get()) + due / page.get() + 1)
    }

    /// Reports repeats within the slice and against its prefix only when every delivery in the slice has a stored event.
    pub(crate) fn repeats(&self, source: &SourceId, from: u64, to: u64) -> (bool, bool) {
        let pushes = hold(&self.pushes, "the world's pushes");
        let log = pushes.get(source).map_or(&[][..], Vec::as_slice);
        let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else {
            return (false, false);
        };
        let Some(chunk) = log.get(from..to) else {
            return (false, false);
        };
        let store = self.host.record_store();
        let mut seen = BTreeSet::new();
        let mut inside = false;
        for key in chunk {
            if !seen.insert(key) {
                inside = true;
                continue;
            }
            let id = DeliveryId::new(source.clone(), key.clone());
            if stored(store.event_by_delivery(&id)).is_none() {
                return (false, false);
            }
        }
        let across = log[..from].iter().any(|key| seen.contains(key));
        (inside, across)
    }

    /// Fills `slot` with a fresh worker whose clock stands `offset` milliseconds from the store clock, and whose
    /// wrappers ask `engine` for their grants.
    ///
    /// # Panics
    ///
    /// Where the slot's clock lies outside the time range of an id, where adding `offset` to the store clock
    /// overflows or underflows, and at the reserved slot number `Decision::NO_SLOT`.
    pub fn fill(&self, slot: SlotId, offset: i64, engine: Arc<dyn Engine>) -> Filled {
        let (ports, gate, worker) = self.wire(slot, offset, engine);
        let kernel = Kernel::new(ports.clone(), worker);
        Filled {
            kernel,
            ports,
            gate,
            worker,
        }
    }

    fn wire(
        &self,
        slot: SlotId,
        offset: i64,
        engine: Arc<dyn Engine>,
    ) -> (Ports, Arc<Gate>, WorkerId) {
        let adapters = Arc::new(self.host.worker());
        let at = shifted(self.store_time(), offset);
        adapters.clock().set(at);
        let draw = self.host.ports().entropy.next_u128();
        let worker = WorkerId::mint(at, draw);
        let worker = worker.expect("the slot's clock lies inside the time range of an id");
        let names = Arc::clone(&self.names);
        let engine = Arc::new(Watch { engine, names });
        let (ports, gate) = wired(slot, Arc::clone(&adapters), engine, self.no_cause);
        let seat = Seat { adapters, offset };
        hold(&self.seats, "the world's seats").insert(slot, seat);
        (ports, gate, worker)
    }

    /// The store clock, read through the host's in-memory record store.
    pub fn store_time(&self) -> Timestamp {
        stored(self.host.record_store().now())
    }

    /// Moves the store clock to `at` where `at` is later, and each filled slot's clock to its offset from the
    /// store clock.
    ///
    /// # Panics
    ///
    /// Where a slot's clock at its offset leaves the timestamp range; the store clock and the slots set before
    /// it have moved by then, and the panic ends the case.
    pub fn move_store(&self, at: Timestamp) {
        self.host.record_store().set(at);
        let now = self.store_time();
        for seat in hold(&self.seats, "the world's seats").values() {
            seat.adapters.clock().set(shifted(now, seat.offset));
        }
    }

    /// # Panics
    ///
    /// Where `slot` was never filled.
    pub fn slot_time(&self, slot: SlotId) -> Timestamp {
        let seats = hold(&self.seats, "the world's seats");
        let seat = seats.get(&slot).expect("the slot was filled");
        tod_core::ports::clock::Clock::now(seat.adapters.clock())
    }

    /// The snapshot includes a source log for each source named by the world or by a stored cursor, and a
    /// destination log for each destination named by the world.
    ///
    /// Each source's pushed keys come from the world's own log of its pushes. A position of the in-memory intake
    /// is the ordinal of its push, so the stored and the acknowledged length are the ordinals of the cursor's
    /// position and of the intake's `acked`, also past the last push.
    ///
    /// # Panics
    ///
    /// `snapshot` panics if a cursor's position or the intake's `acked` value exceeds `usize::MAX`, which is
    /// `u32::MAX` on a 32-bit target, naming the source and the ordinal.
    pub fn snapshot(&self) -> Snapshot {
        #[cfg(test)]
        if let Some(builds) = &self.snapshot_builds {
            builds.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let store = self.host.record_store();
        let at = self.store_time();
        let kinds = RecordKind::ALL.into_iter();
        let records: Vec<_> = kinds.flat_map(|kind| stored(store.scan(kind))).collect();
        let (intake, to) = (self.host.intake(), self.host.destination());
        let pushes = hold(&self.pushes, "the world's pushes");
        let names = hold(&self.names, NAMES);
        let cursors = records.iter().filter_map(|row| match row.record() {
            Record::SourceCursor(cursor) => Some((cursor.source.clone(), cursor.position)),
            _ => None,
        });
        let mut positions: BTreeMap<_, _> = cursors.collect();
        for source in &names.sources {
            positions.entry(source.clone()).or_insert(Position::START);
        }
        let sources = positions.into_iter().map(|(source, position)| {
            let stored_length = length(&source, position);
            let acked = length(&source, intake.acked(&source));
            let pushed = pushes.get(&source).cloned().unwrap_or_default();
            SourceLog::new(source, pushed, stored_length, acked)
        });
        let destinations = names.destinations.iter().map(|destination| {
            let writes = to
                .writes(destination)
                .into_iter()
                .map(|write| HeldWrite::new(write.operation_id(), write.receipt().clone()));
            let sends = to.sends(destination);
            DestinationLog::new(destination.clone(), writes.collect(), sends)
        });
        Snapshot::new(at, records, sources, destinations)
    }
}

/// The fixture, the world and the scripted engine that the unit tests of the world, the slot context and the
/// role core share. The engine's watcher raises the run's count of applied commits, as the engine of a run does.
#[cfg(test)]
pub(crate) mod testing {
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use tod_core::ports::entropy::InMemoryEntropy;
    use tod_core::ports::intake::Arrival;
    use tod_core::ports::record_store::{Expect, RecordStore, Transaction};
    use tod_core::records::{
        Cost, DeliveryKey, DestinationId, EventKind, Key, SourceId, Timestamp,
    };

    use super::{Fixture, FixtureSource, World};
    use crate::ports::scripted::Scripted;
    use crate::ports::{Keys, Method, Outcome, SlotId, hold};
    use crate::slot::{Shared, SlotContext};

    pub(crate) const START: Timestamp = Timestamp::from_millis(1_000_000);
    pub(crate) const A: SlotId = SlotId(0);
    pub(crate) const B: SlotId = SlotId(1);

    pub(crate) fn source(ordinal: usize) -> SourceId {
        SourceId::new(["alpha", "beta"][ordinal]).expect("a valid source")
    }

    pub(crate) fn to(ordinal: usize) -> DestinationId {
        DestinationId::new(["mail", "tracker"][ordinal]).expect("a valid destination")
    }

    pub(crate) fn fixture() -> Fixture {
        let source = |ordinal| FixtureSource {
            source: source(ordinal),
            stale_after_ms: 60_000,
            cap: Cost::from_billionths(0),
        };
        Fixture {
            sources: vec![source(0), source(1)],
            destinations: vec![to(0), to(1)],
            subjects: 2,
            ladders: Vec::new(),
            links: 0,
        }
    }

    pub(crate) fn arrival(key: &str) -> Arrival {
        let kind = EventKind::new("request").expect("a valid label");
        let key = DeliveryKey::new(key).expect("a valid key");
        Arrival::new(key, kind, Vec::new(), b"payload".to_vec())
    }

    /// Puts the record under `key` again through the host handle, so its store version rises and a commit
    /// planned over the earlier version meets `Conflict`. The host handle's commit raises no count of the run.
    pub(crate) fn put_again(world: &World, key: &Key) {
        let store = world.host().record_store();
        let row = store.get(key).expect("a read").expect("the record");
        let record = row.record().clone();
        let put = Transaction::new().put(record, Expect::Version(row.version()));
        store.commit(put).expect("the record is put again");
    }

    pub(crate) struct Rig {
        pub(crate) engine: Arc<Scripted>,
        pub(crate) shared: Shared,
        pub(crate) decisions: Arc<Mutex<Vec<(SlotId, u16, u64)>>>,
    }

    pub(crate) fn rig() -> Rig {
        rig_with(fixture())
    }

    pub(crate) fn rig_with(fixture: Fixture) -> Rig {
        let engine = Arc::new(Scripted::default());
        let applied = Arc::new(AtomicU64::new(0));
        let written = Arc::new(AtomicU64::new(0));
        let (raised, wrote) = (Arc::clone(&applied), Arc::clone(&written));
        engine.watch(move |_, call, outcome| {
            if call.method == Method::Commit && *outcome == Outcome::Done {
                raised.fetch_add(1, Ordering::Relaxed);
                if matches!(&call.keys, Keys::Puts(puts) if !puts.is_empty()) {
                    wrote.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        let decisions = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&decisions);
        let shared = Shared {
            world: Arc::new(World::new(5, START, fixture)),
            engine: engine.clone(),
            applied,
            written,
            words: BTreeSet::new(),
            decide: Arc::new(move |slot, kind, value| {
                hold(&sink, "decisions").push((slot, kind, value));
            }),
        };
        Rig {
            engine,
            shared,
            decisions,
        }
    }

    impl Rig {
        pub(crate) fn decisions(&self) -> Vec<(SlotId, u16, u64)> {
            hold(&self.decisions, "decisions").clone()
        }

        pub(crate) fn slot(&self, slot: SlotId, offset: i64) -> SlotContext {
            let stream = InMemoryEntropy::new(u64::from(slot.0));
            SlotContext::new(slot, self.shared.clone(), stream, offset)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tod_core::ports::destination::Destination;
    use tod_core::ports::intake::Intake;
    use tod_core::ports::record_store::{
        Expect, Record, RecordKind, RecordStore, TRANSACTION_BOUND, Transaction, Versioned,
    };
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::predicates::{
        Concern, DestinationLog, ExpectedWork, HeldWrite, Snapshot, SourceLog, Violation,
        check_end, check_state,
    };
    use tod_core::records::{
        Authority, Budget, CancelRule, Cause, CompartmentId, ContentHash, CorrelationId, Cost,
        DeliveryId, DestinationId, EffectKind, Event, EventId, Key, Operation, OperationId,
        Position, Scope, ScopeId, Serves, SourceCursor, SourceId, Subject, SubjectId, SubjectKind,
        Task, TaskId, Timestamp, Trigger, Wait,
    };

    use super::testing::{A, B, START, arrival, fixture, rig, source, to};
    use super::{Names, Watch, World};
    use crate::ports::scripted::{Scripted, Seen};
    use crate::ports::{Engine, Grant, Method, Verb, hold};

    fn count(snapshot: &Snapshot, kind: RecordKind) -> usize {
        let rows = snapshot.records().values();
        rows.filter(|held| held.record().kind() == kind).count()
    }

    #[test]
    fn a_snapshot_equals_what_was_committed_and_pushed() {
        let world = World::new(5, START, fixture());
        let store = world.host().record_store();
        let scope = ScopeId::mint(START, 1).expect("a time inside the id range");
        let compartment = CompartmentId::of(scope);
        let task = TaskId::mint(START, 2).expect("a time inside the id range");
        let held = Task::new(task, Serves::Goal, scope, compartment, START);
        let put = Transaction::new().put(Record::Task(held.clone()), Expect::Absent);
        store.commit(put).expect("the store takes a new task");
        for (ordinal, key) in (1..).zip(["k1", "k2", "k3", "k2"]) {
            let at = world.push(0, arrival(key));
            assert_eq!(at.get(), ordinal, "a push answers the intake's position");
        }
        world.push(1, arrival("b1"));
        assert_eq!(world.pushed(), 5, "the pushes of every source count");
        let cursor_key = Key::SourceCursor(source(0));
        let row = store.get(&cursor_key).expect("a read").expect("the cursor");
        let Record::SourceCursor(mut cursor) = row.record().clone() else {
            panic!("a cursor under its key");
        };
        cursor.position = Position::new(2).expect("a position");
        let moved = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(1));
        store.commit(moved).expect("the cursor moves");
        let position = Position::new(1).expect("a position");
        world
            .host()
            .intake()
            .ack(&source(0), position)
            .expect("an ack");
        let id = OperationId::derive(compartment, task, Serves::Goal, &kind(), &to(0));
        let operation = Operation::new(
            id,
            task,
            ContentHash::of(b"x"),
            to(0),
            scope,
            compartment,
            START,
        );
        let receipt = world
            .host()
            .destination()
            .deliver(&operation, b"x")
            .expect("a write");
        let other = TaskId::mint(START, 3).expect("a time inside the id range");
        let second = OperationId::derive(compartment, other, Serves::Goal, &kind(), &to(0));
        let mut later = operation.clone();
        (later.id, later.task) = (second, other);
        let to_mail = world.host().destination();
        let second_receipt = to_mail.deliver(&later, b"y").expect("a second write");
        let correlation = CorrelationId::mint(START, 4).expect("a time inside the id range");
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let wait = Wait::new(
            correlation,
            task,
            trigger,
            START,
            rule,
            scope,
            compartment,
            START,
        );
        let event_id = EventId::mint(START, 5).expect("a time inside the id range");
        let delivery = DeliveryId::new(source(0), arrival("k1").key().clone());
        let event = Event::new(
            event_id,
            delivery,
            arrival("k1").kind().clone(),
            ContentHash::of(b"payload"),
            scope,
            compartment,
            START,
        );
        let oracle_reads = Transaction::new()
            .put(Record::Wait(wait.clone()), Expect::Absent)
            .put(Record::Event(event.clone()), Expect::Absent)
            .put(Record::Operation(operation.clone()), Expect::Absent);
        store
            .commit(oracle_reads)
            .expect("the store takes the records");

        let snapshot = world.snapshot();
        assert_eq!(snapshot.wait(correlation), Some(&wait));
        assert_eq!(snapshot.event(event_id), Some(&event));
        assert_eq!(snapshot.operation(id), Some(&operation));
        assert_eq!(snapshot.at(), START);
        assert_eq!(snapshot.task(task), Some(&held));
        assert_eq!(snapshot.records()[&Key::Task(task)].version(), 1);
        assert_eq!(snapshot.records()[&cursor_key].version(), 2);
        assert_eq!(count(&snapshot, RecordKind::Scope), 3);
        assert_eq!(count(&snapshot, RecordKind::SourceCursor), 2);
        assert_eq!(count(&snapshot, RecordKind::Subject), 2);
        assert_eq!(snapshot.records().len(), 11);
        let keys = ["k1", "k2", "k3", "k2"]
            .map(|key| arrival(key).key().clone())
            .to_vec();
        let alpha = SourceLog::new(source(0), keys, 2, 1);
        let beta = SourceLog::new(source(1), vec![arrival("b1").key().clone()], 0, 0);
        let sources: Vec<&SourceLog> = snapshot.sources().values().collect();
        assert_eq!(sources, [&alpha, &beta]);
        let writes = vec![
            HeldWrite::new(id, receipt),
            HeldWrite::new(second, second_receipt),
        ];
        let mail = DestinationLog::new(to(0), writes, vec![id, second]);
        let tracker = DestinationLog::new(to(1), Vec::new(), Vec::new());
        let destinations: Vec<&DestinationLog> = snapshot.destinations().values().collect();
        assert_eq!(destinations, [&mail, &tracker]);
    }

    fn kind() -> EffectKind {
        EffectKind::new("send").expect("a valid label")
    }

    /// `World::holds_write` checks the host's destination adapter directly for the operation's id.
    #[test]
    fn holds_write_answers_for_a_write_of_the_operation_s_own_id_at_its_destination() {
        use std::sync::atomic::{AtomicU64, Ordering};
        let mut world = World::new(5, START, fixture());
        let builds = Arc::new(AtomicU64::new(0));
        world.snapshot_builds = Some(Arc::clone(&builds));
        let scope = ScopeId::mint(START, 1).expect("a time inside the id range");
        let compartment = CompartmentId::of(scope);
        let operation = |draw: u128| {
            let task = TaskId::mint(START, draw).expect("a time inside the id range");
            let id = OperationId::derive(compartment, task, Serves::Goal, &kind(), &to(0));
            let hash = ContentHash::of(b"x");
            Operation::new(id, task, hash, to(0), scope, compartment, START)
        };
        let (own, other) = (operation(2), operation(3));
        let mail = world.host().destination();
        mail.deliver(&other, b"x").expect("the other's write");
        let held: Vec<OperationId> = mail
            .writes(&to(0))
            .iter()
            .map(|w| w.operation_id())
            .collect();
        assert_eq!(held, [other.id], "the destination holds the other's write");
        assert!(
            !world.holds_write(&own),
            "a write of another operation's id at the same destination, with none of its own"
        );
        assert!(world.holds_write(&other), "the other's own write");
        mail.deliver(&own, b"x").expect("the operation's own write");
        assert!(world.holds_write(&own), "its own write at its destination");
        assert_eq!(builds.load(Ordering::Relaxed), 0, "no snapshot was built");
    }

    #[test]
    fn task_operations_reads_each_operation_of_a_task_that_holds_more_than_two_pages() {
        use std::collections::BTreeSet;

        let world = World::new(5, START, fixture());
        let store = world.host().record_store();
        let scope = ScopeId::mint(START, 1).expect("a time inside the id range");
        let compartment = CompartmentId::of(scope);
        let [task, other] =
            [2, 3].map(|draw| TaskId::mint(START, draw).expect("a time inside the id range"));
        let operation = |of: TaskId, ordinal: usize| {
            let kind = EffectKind::new(&format!("send-{ordinal}")).expect("a valid label");
            let id = OperationId::derive(compartment, of, Serves::Goal, &kind, &to(0));
            let hash = ContentHash::of(b"x");
            Operation::new(id, of, hash, to(0), scope, compartment, START)
        };
        let count = 2 * super::PageLimit::MAX.get() + 1;
        let mut puts: Vec<Operation> = (0..count).map(|n| operation(task, n)).collect();
        puts.push(operation(other, 0));
        for batch in puts.chunks(TRANSACTION_BOUND) {
            let batch = batch.iter().fold(Transaction::new(), |batch, put| {
                batch.put(Record::Operation(put.clone()), Expect::Absent)
            });
            store.commit(batch).expect("the store takes the operations");
        }

        let read = world.task_operations(task);
        let read: Vec<OperationId> = read.iter().map(|held| held.id).collect();
        let snapshot = world.snapshot();
        let of_task = snapshot.operations().filter(|held| held.task == task);
        let held: BTreeSet<OperationId> = of_task.map(|held| held.id).collect();
        assert_eq!(held.len(), count, "the snapshot holds each of them");
        assert_eq!(read.len(), held.len(), "the read's count is the snapshot's");
        let distinct: BTreeSet<OperationId> = read.iter().copied().collect();
        assert_eq!(distinct.len(), read.len(), "the read returns no id twice");
        assert_eq!(distinct, held, "the read's ids are the snapshot's");
    }

    #[test]
    fn worker_is_called_once_at_build_and_once_for_each_fill() {
        let world = World::new(5, START, fixture());
        let engine = Arc::new(Scripted::default());
        let first = world.fill(A, 0, engine.clone());
        world.push(0, arrival("k1"));
        world.move_store(Timestamp::from_millis(START.as_millis() + 1));
        let _ = (world.snapshot(), world.store_time(), world.slot_time(A));
        let _ = (
            world.pushed(),
            world.subject(0),
            world.fixture(),
            world.host(),
        );
        let second = world.fill(B, 0, engine);
        let family = InMemoryPorts::new(5);
        let (host, fill_a, fill_b) = (family.worker(), family.worker(), family.worker());
        let next = |ports: &InMemoryPorts| ports.ports().entropy.next_u128();
        let seats = super::hold(&world.seats, "the world's seats");
        assert_eq!(next(&seats[&A].adapters), next(&fill_a));
        assert_eq!(next(&seats[&B].adapters), next(&fill_b));
        drop(seats);
        // The host stream gave three scope ids, two subject ids and the two fills' worker ids.
        for _ in 0..7 {
            let _ = next(&host);
        }
        assert_eq!(next(world.host()), next(&host));
        assert_ne!(first.worker, second.worker);
    }

    /// With `no_cause` set, the store wrapper of each fill, the refill of slot A among them, stores the first
    /// entry of the task its `bind` makes with `Cause::Unrecorded`. With `no_cause` clear, each first entry
    /// cites the event of its `bind`.
    #[test]
    fn the_planted_switch_reaches_the_store_wrapper_of_each_fill_and_of_a_refill() {
        for planted in [true, false] {
            let mut world = World::new(5, START, fixture());
            world.no_cause = planted;
            let engine = Arc::new(Scripted::default());
            let mut expected = Vec::new();
            for (nth, slot) in [A, B, A].into_iter().enumerate() {
                let at = format!("planted {planted}, fill {nth}");
                let filled = world.fill(slot, 0, engine.clone());
                world.push(0, arrival(&format!("k{nth}")));
                let taken = filled.kernel.intake(&source(0), 1);
                let taken = taken.map(|taken| taken.stored);
                let Ok([event]) = taken.as_deref() else {
                    panic!("{at}: the intake stores one event: {taken:?}")
                };
                let bound = filled.kernel.bind(*event);
                assert!(matches!(bound, Ok(Some(_))), "{at}: {bound:?}");
                expected.push(if planted {
                    Cause::Unrecorded
                } else {
                    Cause::By(Key::Event(*event))
                });
                let snapshot = world.snapshot();
                let mut stored: Vec<Cause> = snapshot
                    .trace_entries()
                    .map(|entry| entry.cause.clone())
                    .collect();
                stored.sort_by_key(|cause| expected.iter().position(|held| held == cause));
                assert_eq!(stored, expected, "{at}");
            }
        }
    }

    #[test]
    fn a_slot_clock_keeps_its_offset_through_a_move_of_the_store_clock() {
        let rig = rig();
        let world = &rig.shared.world;
        let ahead = world.fill(A, 5_000, rig.engine.clone());
        let behind = world.fill(B, -3_000, rig.engine.clone());
        let at = |millis: u64| Timestamp::from_millis(START.as_millis() + millis);
        assert_eq!(world.slot_time(A), at(5_000));
        let behind_start = Timestamp::from_millis(START.as_millis() - 3_000);
        assert_eq!(world.slot_time(B), behind_start);
        world.move_store(at(10_000));
        assert_eq!(world.store_time(), at(10_000));
        assert_eq!(world.slot_time(A), at(15_000));
        assert_eq!(world.slot_time(B), at(7_000));
        world.move_store(at(1));
        assert_eq!(world.store_time(), at(10_000));
        assert_eq!(
            (world.slot_time(A), world.slot_time(B)),
            (at(15_000), at(7_000)),
            "a move to a time behind the store's moves no slot"
        );
        drop((ahead, behind));
    }

    #[test]
    fn a_fill_s_ports_ask_the_engine_under_the_fill_s_slot() {
        let rig = rig();
        let filled = rig.shared.world.fill(B, 0, rig.engine.clone());
        let answer = filled.kernel.intake_health(&source(0));
        assert!(answer.is_ok());
        let seen = rig.engine.seen();
        assert!(!seen.is_empty(), "the probe reads the store");
        for entry in seen {
            assert!(
                matches!(entry, Seen::Before(B, _) | Seen::After(B, ..)),
                "a port call of slot 1 under another slot: {entry:?}"
            );
        }
    }

    #[test]
    #[should_panic(expected = "a fresh store takes the fixture's records, each source named once")]
    fn a_fixture_that_names_a_source_twice_panics() {
        let mut twice = fixture();
        twice.sources[1] = twice.sources[0].clone();
        let _ = World::new(5, START, twice);
    }

    #[test]
    #[should_panic(expected = "a slot clock at its offset is a valid timestamp")]
    fn a_move_that_takes_a_slot_clock_past_the_timestamp_range_panics() {
        let world = World::new(5, START, fixture());
        let engine = Arc::new(Scripted::default());
        let _ = world.fill(A, 10, engine);
        world.move_store(Timestamp::from_millis(u64::MAX - 5));
    }

    #[test]
    fn fixture_admission_checks_the_complete_scope_body() {
        let at = Timestamp::from_millis(0);
        let destinations = (0..4064)
            .map(|i| DestinationId::new(&format!("{i:0256}")).unwrap())
            .collect();
        let mut fixture = super::Fixture {
            destinations,
            sources: vec![],
            subjects: 0,
            ladders: Vec::new(),
            links: 0,
        };
        assert!(matches!(
            World::try_new(5, Timestamp::from_millis(1 << 48), fixture.clone()),
            Err(super::CommitError::Invalid)
        ));
        // With the other 4,063 destinations at 256 bytes, 210 bytes fills the root body exactly.
        fixture.destinations[0] = DestinationId::new(&"x".repeat(210)).unwrap();
        assert!(World::try_new(5, at, fixture.clone()).is_ok());
        for len in [211, 246] {
            fixture.destinations[0] = DestinationId::new(&"x".repeat(len)).unwrap();
            assert!(
                matches!(
                    World::try_new(5, at, fixture.clone()),
                    Err(super::CommitError::Invalid)
                ),
                "destination length {len}"
            );
        }
    }

    #[test]
    fn a_fixture_with_links_and_a_start_past_the_id_range_is_refused() {
        let mut linked = fixture();
        linked.links = 1;
        assert!(World::try_new(5, START, linked.clone()).is_ok());
        assert!(matches!(
            World::try_new(5, Timestamp::from_millis(1 << 48), linked),
            Err(super::CommitError::Invalid)
        ));
    }

    #[test]
    fn a_linked_fixture_stores_one_verified_result_for_each_owner_link_of_a_finding() {
        use tod_core::records::{ClaimState, EvidenceRef, Origin};
        let mut linked = fixture();
        linked.links = 3;
        let world = World::new(5, START, linked);
        let judged = world.judged().expect("a world with links").clone();
        let snapshot = world.snapshot();
        let rows = || snapshot.records().values().map(Versioned::record);
        let links = rows().filter_map(|row| match row {
            Record::Link(link) => Some(link),
            _ => None,
        });
        let links: Vec<_> = links.collect();
        let results = rows().filter_map(|row| match row {
            Record::Claim(claim) => Some(claim),
            _ => None,
        });
        let results: Vec<_> = results.collect();
        assert_eq!((links.len(), results.len()), (6, 6));
        let mut last = Vec::new();
        for at in 0..2 {
            let finding = world.subject(at);
            let held = links.iter().filter(|link| link.to == finding);
            let held: Vec<_> = held.collect();
            assert_eq!(held.len(), 3, "finding {at}");
            let result_of = |link: &tod_core::records::Link| {
                let cites = results.iter().filter(|result| {
                    result.subject == finding && result.evidence.first() == link.evidence.first()
                });
                let cites: Vec<_> = cites.map(|result| (result.id, result.state)).collect();
                assert_eq!(cites.len(), 1, "finding {at}");
                cites[0]
            };
            for link in &held {
                let form = (link.kind.as_str(), link.origin, link.compartment);
                let expected = (super::JUDGES, Origin::Owner, judged.compartment);
                assert_eq!(form, expected, "finding {at}");
                assert!(matches!(link.evidence[..], [EvidenceRef::Blob(_)]));
                assert_eq!(result_of(link).1, ClaimState::Verified, "finding {at}");
            }
            let greatest = held.iter().max_by_key(|link| link.id);
            last.push(result_of(greatest.expect("a link")).0);
        }
        assert_eq!(judged.last, last);
        assert!(!judged.narrowed.can_read(judged.compartment));
        let widened = judged.narrowed.clone().with_read(judged.compartment);
        assert_eq!(widened, judged.grant);
        let scopes = rows().filter_map(|row| match row {
            Record::Scope(scope) if scope.id != ScopeId::STORE => Some(scope),
            _ => None,
        });
        for scope in scopes {
            assert_eq!(scope.authority, judged.grant);
            assert_ne!(scope.compartment, judged.compartment);
        }
        let bare = World::new(5, START, fixture());
        assert!(bare.judged().is_none());
        let stored = bare.snapshot();
        let kinds = [RecordKind::Link, RecordKind::Claim];
        assert_eq!(kinds.map(|kind| count(&stored, kind)), [0, 0]);
    }

    #[test]
    fn a_fixture_past_the_transaction_bound_is_written_whole() {
        let mut large = fixture();
        large.subjects = TRANSACTION_BOUND;
        let world = World::new(5, START, large);
        let snapshot = world.snapshot();
        assert_eq!(count(&snapshot, RecordKind::Subject), TRANSACTION_BOUND);
        assert_eq!(snapshot.records().len(), TRANSACTION_BOUND + 5);
        let last = Key::Subject(world.subject(TRANSACTION_BOUND - 1));
        assert!(snapshot.records().contains_key(&last));
    }

    #[test]
    #[should_panic(expected = "index out of bounds")]
    fn a_subject_past_the_fixture_panics() {
        let world = World::new(5, START, fixture());
        let _ = world.subject(2);
    }

    #[test]
    #[should_panic(expected = "a slot clock at its offset is a valid timestamp")]
    fn a_fill_whose_offset_leaves_the_timestamp_range_panics() {
        let world = World::new(5, Timestamp::from_millis(10), fixture());
        let engine = Arc::new(Scripted::default());
        let _ = world.fill(A, -20, engine);
    }

    #[test]
    fn a_position_past_the_last_push_keeps_its_ordinal_and_each_subject_is_stored() {
        let world = World::new(5, START, fixture());
        world.push(0, arrival("k1"));
        let past = Position::new(4).expect("a position");
        world.host().intake().ack(&source(0), past).expect("an ack");
        let snapshot = world.snapshot();
        let log = &snapshot.sources()[&source(0)];
        assert_eq!((log.pushed.len(), log.stored, log.acked), (1, 0, 4));
        for ordinal in 0..2 {
            let key = Key::Subject(world.subject(ordinal));
            assert!(snapshot.records().contains_key(&key));
        }
        assert_ne!(world.subject(0), world.subject(1));
    }

    /// The host stream gives the root scope's id, each source's scope id in fixture order, then each subject's
    /// id by its ordinal.
    #[test]
    fn the_fixture_gives_each_source_its_scope_and_cursor_and_grants_every_read_and_publish() {
        let bounds = [60_000, 90_000];
        let mut fixed = fixture();
        fixed.sources[1].stale_after_ms = bounds[1];
        let world = World::new(5, START, fixed);
        let reference = InMemoryPorts::new(5).worker();
        let draw = || reference.ports().entropy.next_u128();
        let scope = || ScopeId::mint(START, draw()).expect("a time inside the id range");
        let (root, delegated) = (scope(), [scope(), scope()]);
        let snapshot = world.snapshot();
        let finding = SubjectKind::new("finding").expect("a valid label");
        for ordinal in 0..2 {
            let id = SubjectId::mint(START, draw()).expect("a time inside the id range");
            assert_eq!(world.subject(ordinal), id, "subject {ordinal}");
            let held = Subject::new(id, finding.clone(), root, CompartmentId::of(root), START);
            let stored = snapshot.records().get(&Key::Subject(id));
            assert_eq!(
                stored.map(Versioned::record),
                Some(&Record::Subject(held)),
                "a finding subject of the root scope"
            );
        }
        let scopes = snapshot.records().values();
        let scopes = scopes.filter_map(|held| match held.record() {
            Record::Scope(scope) => Some(scope),
            _ => None,
        });
        let ids = [root, delegated[0], delegated[1]];
        let authority = ids.map(CompartmentId::of).into_iter();
        let authority = authority.fold(Authority::empty(), Authority::with_read);
        let authority = [to(0), to(1)]
            .into_iter()
            .fold(authority, Authority::with_publish);
        let budget = Budget::capped_at(Cost::from_billionths(0));
        let mut expected: Vec<Scope> = ids
            .iter()
            .map(|&id| {
                let compartment = CompartmentId::of(id);
                let mut scope = Scope::new(id, authority.clone(), budget, compartment, START);
                scope.parent = (id != root).then_some(root);
                scope
            })
            .collect();
        expected.sort_by_key(|scope| scope.id);
        assert_eq!(scopes.cloned().collect::<Vec<_>>(), expected);
        for held in &expected {
            for id in ids {
                let compartment = CompartmentId::of(id);
                assert!(held.authority.can_read(compartment), "a read in {id:?}");
            }
            for ordinal in 0..2 {
                assert!(held.authority.can_publish(&to(ordinal)), "to {ordinal}");
            }
        }
        for (ordinal, &scope) in delegated.iter().enumerate() {
            let compartment = CompartmentId::of(scope);
            let mut cursor = SourceCursor::new(source(ordinal), 0, scope, compartment, START);
            cursor.stale_after_ms = bounds[ordinal];
            assert_eq!(
                snapshot.cursor(source(ordinal)),
                Some(&cursor),
                "each source's cursor with its own bound"
            );
        }
    }

    /// A source enters the snapshot when a slot's acknowledgement of it reaches the adapter, ahead of the
    /// engine's `after` for that call, and its log stays through a refill of the slot. An acknowledgement or a
    /// read that the rig fails ahead of its adapter adds no name.
    #[test]
    fn an_acknowledgement_of_a_source_outside_the_fixture_fails_i1_b() {
        let world = Arc::new(World::new(5, START, fixture()));
        let engine = Arc::new(Scripted::default());
        let stray = SourceId::new("gamma").expect("a valid source");
        let inside = Arc::new(Mutex::new(Vec::new()));
        let (observer, name, sink) = (world.clone(), stray.clone(), inside.clone());
        engine.watch(move |_, _, _| {
            let acked = observer
                .snapshot()
                .sources()
                .get(&name)
                .map(|log| log.acked);
            hold(&sink, "the acknowledged lengths").push(acked);
        });
        let (ports, ..) = world.wire(A, 0, engine.clone());
        let through = Position::new(3).expect("a position");
        engine.grant(A, 0, Grant::FailBefore);
        let failed = ports.intake.ack(&stray, through);
        failed.expect_err("the rig fails the call before the adapter");
        assert_eq!(world.snapshot().sources().len(), 2, "no adapter call");
        let unread = SourceId::new("delta").expect("a valid source");
        engine.grant(A, 1, Grant::FailBefore);
        let read = ports.intake.read(&unread, Position::START, 1);
        read.expect_err("the rig fails the read before the adapter");
        let declared = world.snapshot();
        assert_eq!(
            declared.sources().get(&unread),
            None,
            "a failed read adds no name"
        );
        assert_eq!(declared.sources().len(), 2);
        ports.intake.ack(&stray, through).expect("an ack");
        drop(world.wire(A, 0, engine.clone()));

        let snapshot = world.snapshot();
        let ahead = Violation::new("i1_b", "I1.b", Concern::Source(stray.clone()));
        assert_eq!(check_state(&snapshot).violations, [ahead]);
        let log = SourceLog::new(stray.clone(), Vec::new(), 0, 3);
        assert_eq!(snapshot.sources().get(&stray), Some(&log));
        assert_eq!(snapshot.sources().len(), 3);
        assert!(check_end(&snapshot, &ExpectedWork::default()).is_clean());
        assert_eq!(*hold(&inside, "the acknowledged lengths"), [Some(3)]);
        engine.release();
    }

    /// A slot's commit of a cursor at position 1 brings `gamma` into the snapshot as a source. The snapshot taken
    /// inside that commit's `after` holds the log of `gamma`, and `check_state` reports I1.a for `gamma` alone.
    #[test]
    fn a_cursor_committed_under_a_source_outside_the_fixture_fails_i1_a() {
        let world = Arc::new(World::new(5, START, fixture()));
        let engine = Arc::new(Scripted::default());
        let stray = SourceId::new("gamma").expect("a valid source");
        let inside = Arc::new(Mutex::new(Vec::new()));
        let (observer, sink) = (world.clone(), inside.clone());
        engine.watch(move |_, call, _| {
            if call.method == Method::Commit {
                hold(&sink, "the commit's snapshots").push(observer.snapshot());
            }
        });
        let (ports, ..) = world.wire(A, 0, engine.clone());
        let declared = world.snapshot();
        let scope = declared.cursor(source(0)).expect("a cursor").scope;
        let compartment = CompartmentId::of(scope);
        let mut cursor = SourceCursor::new(stray.clone(), 60_000, scope, compartment, START);
        cursor.position = Position::new(1).expect("a position");
        let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent);
        ports.record_store.commit(put).expect("the cursor is put");
        engine.release();

        let taken = std::mem::take(&mut *hold(&inside, "the commit's snapshots"));
        assert_eq!(taken.len(), 1, "one commit passed the wrapper");
        let concern = Concern::Source(stray.clone());
        let past = [Violation::new("i1_a", "I1.a", concern)];
        let log = SourceLog::new(stray.clone(), Vec::new(), 1, 0);
        for snapshot in [&taken[0], &world.snapshot()] {
            assert_eq!(check_state(snapshot).violations, past);
            assert_eq!(snapshot.sources().get(&stray), Some(&log));
            assert_eq!(snapshot.sources().len(), 3);
            for ordinal in 0..2 {
                let held = snapshot.sources().get(&source(ordinal));
                assert_eq!(held, declared.sources().get(&source(ordinal)));
            }
        }
        assert_eq!(declared.sources().len(), 2);
    }

    /// A source that a stored cursor alone names enters the snapshot; acknowledged through 2 by the host handle
    /// with its cursor at the start position, its log holds no push, and the state functions report exactly I1.b
    /// on it.
    #[test]
    fn a_source_that_only_a_cursor_names_fails_i1_b_on_its_acknowledgement() {
        let world = World::new(5, START, fixture());
        let stray = SourceId::new("gamma").expect("a valid source");
        let declared = world.snapshot();
        let scope = declared.cursor(source(0)).expect("a cursor").scope;
        let compartment = CompartmentId::of(scope);
        let cursor = SourceCursor::new(stray.clone(), 60_000, scope, compartment, START);
        assert_eq!(cursor.position, Position::START);
        let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent);
        world
            .host()
            .record_store()
            .commit(put)
            .expect("the cursor is put");
        let through = Position::new(2).expect("a position");
        world
            .host()
            .intake()
            .ack(&stray, through)
            .expect("an acknowledgement");
        let snapshot = world.snapshot();
        let log = SourceLog::new(stray.clone(), Vec::new(), 0, 2);
        assert_eq!(snapshot.sources().get(&stray), Some(&log));
        assert_eq!(snapshot.sources().len(), 3);
        let concern = Concern::Source(stray);
        assert_eq!(
            check_state(&snapshot).violations,
            [Violation::new("i1_b", "I1.b", concern)]
        );
    }

    #[test]
    fn a_stored_position_past_u32_max_needs_a_pump_only_with_a_stored_failure() {
        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::records::IntakeFailure;
        let world = World::new(5, START, fixture());
        for key in ["k1", "k2", "k3"] {
            world.push(0, arrival(key));
        }
        let store = world.host().record_store();
        let key = Key::SourceCursor(source(0));
        let row = store.get(&key).expect("a read").expect("the cursor");
        let Record::SourceCursor(mut cursor) = row.record().clone() else {
            panic!("a cursor under the cursor's key");
        };
        let far = Position::new(u64::from(u32::MAX) + 2).expect("a position");
        cursor.position = far;
        let held = Record::SourceCursor(cursor.clone());
        let put = Transaction::new().put(held, Expect::Version(row.version()));
        store.commit(put).expect("the store takes the cursor");
        let acked = world.host().intake().ack(&source(0), far);
        acked.expect("the source takes the acknowledgement");
        assert!(
            !world.needs_pump(&source(0)),
            "three pushes against a stored position of u32::MAX + 2, acknowledged at that position"
        );
        let error = PortError::new(PortErrorKind::Unavailable, "a failed read");
        cursor.last_failure = Some(IntakeFailure::new(START, error));
        let failed = Record::SourceCursor(cursor);
        let put = Transaction::new().put(failed, Expect::Version(row.version() + 1));
        store.commit(put).expect("the store takes the cursor");
        assert!(
            world.needs_pump(&source(0)),
            "the same cursor with a stored failure"
        );
    }

    /// The stray destination's log holds the send of the dropped request, then the landed write, whose operation
    /// id `check_end` reports under I2.i. A lost answer at a second undeclared destination brings that
    /// destination's log in with its send and its kept write. Each log stands in the snapshot taken inside the
    /// engine's `after` for the delivery that brought it.
    #[test]
    fn a_write_at_a_destination_outside_the_fixture_fails_i2_i() {
        let world = Arc::new(World::new(5, START, fixture()));
        let engine = Arc::new(Scripted::default());
        let inside = Arc::new(Mutex::new(Vec::new()));
        let (observer, sink) = (world.clone(), inside.clone());
        engine.watch(move |_, call, _| {
            if call.method == Method::Deliver {
                hold(&sink, "the deliveries' snapshots").push(observer.snapshot());
            }
        });
        let (ports, ..) = world.wire(A, 0, engine.clone());
        let stray = DestinationId::new("pager").expect("a valid destination");
        let second = DestinationId::new("beeper").expect("a valid destination");
        let scope = ScopeId::mint(START, 1).expect("a time inside the id range");
        let compartment = CompartmentId::of(scope);
        let operation = |draw: u128, to: &DestinationId| {
            let task = TaskId::mint(START, draw).expect("a time inside the id range");
            let id = OperationId::derive(compartment, task, Serves::Goal, &kind(), to);
            let hash = ContentHash::of(b"x");
            Operation::new(id, task, hash, to.clone(), scope, compartment, START)
        };
        let (dropped, landed, lost) = (
            operation(2, &stray),
            operation(3, &stray),
            operation(4, &second),
        );
        engine.grant(A, 0, Grant::FailBefore);
        let unknown = ports.destination.deliver(&dropped, b"x");
        unknown.expect_err("the destination drops the request");
        let receipt = ports.destination.deliver(&landed, b"x").expect("a write");
        engine.grant(A, 2, Grant::ApplyAndFail);
        let answer = ports.destination.deliver(&lost, b"x");
        answer.expect_err("the destination loses the answer");
        engine.release();

        let taken = std::mem::take(&mut *hold(&inside, "the deliveries' snapshots"));
        let [between, landing, losing] = taken.as_slice() else {
            panic!("three deliveries reached the adapter: {}", taken.len());
        };
        let sent = DestinationLog::new(stray.clone(), Vec::new(), vec![dropped.id]);
        assert_eq!(
            between.destinations().get(&stray),
            Some(&sent),
            "the dropped request's send, inside its after"
        );
        assert!(check_end(between, &ExpectedWork::default()).is_clean());
        let writes = vec![HeldWrite::new(landed.id, receipt)];
        let log = DestinationLog::new(stray.clone(), writes, vec![dropped.id, landed.id]);
        assert_eq!(landing.destinations().get(&stray), Some(&log));
        let orphan =
            |id| Violation::new("end_operations", "I2.i", Concern::Key(Key::Operation(id)));
        let end = check_end(landing, &ExpectedWork::default());
        assert_eq!(end.violations, [orphan(landed.id)]);
        assert_eq!(landing.destinations().len(), 3);
        assert!(check_state(landing).is_clean());
        let held = losing
            .destinations()
            .get(&second)
            .expect("the second stray destination's log, inside its after");
        assert_eq!(held.sends, [lost.id], "the lost answer's send");
        let kept: Vec<_> = held.writes.iter().map(|write| write.operation).collect();
        assert_eq!(kept, [lost.id], "the kept write of the lost answer");
        assert_eq!(losing.destinations().len(), 4);
        let after = world.snapshot();
        assert_eq!(&after, losing);
        let orphans = check_end(&after, &ExpectedWork::default()).violations;
        assert_eq!(orphans.len(), 2, "{orphans:?}");
        for id in [landed.id, lost.id] {
            assert!(orphans.contains(&orphan(id)), "I2.i on {id:?}: {orphans:?}");
        }
    }

    /// A successful read of a source that neither the fixture nor a cursor names, and a lookup at a destination
    /// outside the fixture, each bring their name into the snapshot taken inside the engine's `after` for that
    /// call, ahead of any acknowledgement or delivery through the rig. The host acknowledged the source through 2
    /// and the host delivered a write of an operation that no record holds, so the read's snapshot reports I1.b
    /// and the lookup's snapshot I2.i.
    #[test]
    fn a_read_and_a_lookup_bring_their_names_into_the_snapshot_inside_their_after() {
        let world = Arc::new(World::new(5, START, fixture()));
        let engine = Arc::new(Scripted::default());
        let inside = Arc::new(Mutex::new(Vec::new()));
        let (observer, sink) = (world.clone(), inside.clone());
        engine.watch(move |_, call, _| {
            if matches!(call.method, Method::Read | Method::Lookup) {
                hold(&sink, "the calls' snapshots").push((call.method, observer.snapshot()));
            }
        });
        let (ports, ..) = world.wire(A, 0, engine.clone());
        let unread = SourceId::new("delta").expect("a valid source");
        let through = Position::new(2).expect("a position");
        world.host().intake().ack(&unread, through).expect("an ack");
        let stray = DestinationId::new("beeper").expect("a valid destination");
        let scope = ScopeId::mint(START, 1).expect("a time inside the id range");
        let compartment = CompartmentId::of(scope);
        let task = TaskId::mint(START, 4).expect("a time inside the id range");
        let id = OperationId::derive(compartment, task, Serves::Goal, &kind(), &stray);
        let hash = ContentHash::of(b"x");
        let orphan = Operation::new(id, task, hash, stray.clone(), scope, compartment, START);
        world
            .host()
            .destination()
            .deliver(&orphan, b"x")
            .expect("a host write");
        let before = world.snapshot();
        assert_eq!(
            before.sources().get(&unread),
            None,
            "host calls add no name"
        );
        assert_eq!(before.destinations().get(&stray), None);
        let _ = ports.intake.read(&unread, Position::START, 1);
        let found = ports.destination.lookup(&orphan).expect("a lookup");
        assert!(found.is_some(), "the lookup finds the host's write");
        engine.release();

        let taken = std::mem::take(&mut *hold(&inside, "the calls' snapshots"));
        let [(Method::Read, read), (Method::Lookup, looked)] = taken.as_slice() else {
            panic!(
                "one read and one lookup reached the adapter: {}",
                taken.len()
            );
        };
        let log = SourceLog::new(unread.clone(), Vec::new(), 0, 2);
        assert_eq!(
            read.sources().get(&unread),
            Some(&log),
            "inside the read's after"
        );
        let ahead = Violation::new("i1_b", "I1.b", Concern::Source(unread.clone()));
        assert_eq!(check_state(read).violations, [ahead]);
        assert_eq!(read.destinations().get(&stray), None);
        let held = looked
            .destinations()
            .get(&stray)
            .expect("the destination's log, inside the lookup's after");
        let kept: Vec<_> = held.writes.iter().map(|write| write.operation).collect();
        assert_eq!(kept, [orphan.id]);
        let violation = Violation::new(
            "end_operations",
            "I2.i",
            Concern::Key(Key::Operation(orphan.id)),
        );
        let end = check_end(looked, &ExpectedWork::default());
        assert_eq!(end.violations, [violation]);
    }

    #[test]
    fn a_watch_hands_each_verb_mark_to_the_engine() {
        let rig = rig();
        let names = Names {
            sources: [source(0)].into(),
            destinations: [to(0)].into(),
        };
        let watch = Watch {
            engine: rig.engine.clone(),
            names: Arc::new(names.into()),
        };
        let task = TaskId::mint(START, 2).expect("a time inside the id range");
        let lease =
            tod_core::verbs::Lease::new(task, tod_core::records::FencingToken::INITIAL, START);
        let step = Verb::CommitStep {
            then: tod_core::verbs::StepEnd::Continue,
            handled: Vec::new(),
            waits: Vec::new(),
            destinations: vec![to(0)],
        };
        let health = Verb::IntakeHealth(source(0));
        let quiet = tod_core::verbs::HealthState::Quiet;
        let answer = tod_core::verbs::IntakeHealth::new(quiet, Position::START, 0);
        let probe = crate::ports::Probe {
            answer,
            judged: true,
        };
        watch.start(B, &step, Some(&lease));
        watch.end(B, &step, None);
        watch.start(A, &health, None);
        watch.end(A, &health, Some(&probe));
        let marks = [
            Seen::Start(B, step.clone(), Some(lease)),
            Seen::End(B, step, None),
            Seen::Start(A, health.clone(), None),
            Seen::End(A, health, Some(probe)),
        ];
        assert_eq!(
            rig.engine.seen(),
            marks,
            "the whole sequence, lease and probe included"
        );
    }

    #[test]
    fn sweeps_count_two_sweeps_of_the_pages_that_hold_a_seeking_pass_s_work() {
        use super::PageLimit;
        use tod_core::records::{EventStatus, WaitState};

        let scope = ScopeId::mint(START, 1).expect("a time inside the id range");
        let home = CompartmentId::of(scope);
        let task = TaskId::mint(START, 2).expect("a time inside the id range");
        let id = |n| CorrelationId::mint(START, n).expect("a time inside the id range");
        let wait = |n, state, deadline| {
            let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
            let mut wait = Wait::new(id(n), task, trigger, deadline, rule, scope, home, START);
            wait.state = state;
            Record::Wait(wait)
        };
        let event_of = |from, n: u128, bound: bool, names: Option<u128>, status| {
            let arrival = arrival(&format!("k{n}"));
            let delivery = DeliveryId::new(source(from), arrival.key().clone());
            let (kind, hash) = (arrival.kind().clone(), ContentHash::of(b"payload"));
            let event = EventId::mint(START, n).expect("a time inside the id range");
            let mut event = Event::new(event, delivery, kind, hash, scope, home, START);
            event.task = bound.then_some(task);
            event.correlation_id = names.map(id);
            event.status = status;
            Record::Event(event)
        };
        let event = |n, bound, names, status| event_of(0, n, bound, names, status);
        let unbound = |n| event(n, false, None, EventStatus::Pending);
        let later = Timestamp::from_millis(START.as_millis() + 1);
        let open = |n, deadline| wait(n, WaitState::Open, deadline);
        let settled = |n| wait(n, WaitState::Completed, START);
        let names = |n, wait| event(n, true, Some(wait), EventStatus::Pending);
        let rows: [(&str, Vec<Record>, usize, usize); 13] = [
            ("nothing stored", vec![], 0, 2),
            (
                "an open wait ahead of its deadline",
                vec![open(20, later)],
                0,
                2,
            ),
            ("one unbound event", vec![unbound(10)], 4, 4),
            ("five unbound events", (10..15).map(unbound).collect(), 6, 6),
            (
                "an unbound event of another source",
                vec![event_of(1, 10, false, None, EventStatus::Pending)],
                0,
                2,
            ),
            (
                "a handled event",
                vec![event(10, false, None, EventStatus::Handled)],
                0,
                2,
            ),
            (
                "an event bound to a task",
                vec![event(10, true, None, EventStatus::Pending)],
                0,
                4,
            ),
            (
                "an event that names an open wait",
                vec![names(10, 20), open(20, later)],
                4,
                4,
            ),
            (
                "an event that names a settled wait",
                vec![names(10, 20), settled(20)],
                0,
                4,
            ),
            (
                "an unbound event that names a settled wait",
                vec![
                    event(10, false, Some(20), EventStatus::Pending),
                    settled(20),
                ],
                0,
                4,
            ),
            (
                "an event that names a wait with no stored row",
                vec![names(10, 20)],
                0,
                4,
            ),
            (
                "three due waits",
                (20..23).map(|n| open(n, START)).collect(),
                2,
                2,
            ),
            (
                "four due waits",
                (20..24).map(|n| open(n, START)).collect(),
                4,
                4,
            ),
        ];
        let page = PageLimit::new(4).expect("a page of four rows");
        for (what, records, sweeps, untaken) in rows {
            let world = World::new(5, START, fixture());
            let puts = records.into_iter();
            let puts = puts.fold(Transaction::new(), |t, row| t.put(row, Expect::Absent));
            world.host().record_store().commit(puts).expect("the rows");
            assert_eq!(world.sweeps(&source(0), page), sweeps, "{what}");
            world.push(1, arrival("b1"));
            assert_eq!(world.sweeps(&source(0), page), sweeps, "{what}, beta");
            world.push(0, arrival("a1"));
            assert_eq!(world.sweeps(&source(0), page), untaken, "{what}, untaken");
        }
    }
}
