//! The world of a run: the fixture, the observer's reads, the snapshot builder and the slot fill.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, Record, RecordKind, RecordStore, TRANSACTION_BOUND, Transaction,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::predicates::{DestinationLog, HeldWrite, Snapshot, SourceLog};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DeliveryKey, DestinationId, Key, Position, Scope,
    ScopeId, SourceCursor, SourceId, Subject, SubjectId, SubjectKind, Timestamp, WorkerId,
};
use tod_kernel::Kernel;

use crate::ports::{Engine, Gate, SlotId, hold, slot_ports};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureSource {
    pub source: SourceId,
    pub stale_after_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixture {
    pub sources: Vec<FixtureSource>,
    pub destinations: Vec<DestinationId>,
    pub subjects: usize,
}

pub struct Filled {
    pub kernel: Kernel,
    pub gate: Arc<Gate>,
    pub worker: WorkerId,
}

struct Seat {
    adapters: Arc<InMemoryPorts>,
    offset: i64,
}

pub struct World {
    host: InMemoryPorts,
    fixture: Fixture,
    subjects: Vec<SubjectId>,
    pushes: Mutex<BTreeMap<SourceId, Vec<DeliveryKey>>>,
    seats: Mutex<BTreeMap<SlotId, Seat>>,
}

const fn shifted(at: Timestamp, offset: i64) -> Timestamp {
    let shifted = at.as_millis().checked_add_signed(offset);
    Timestamp::from_millis(shifted.expect("a slot clock at its offset is a valid timestamp"))
}

const _: () = assert!(
    usize::BITS >= u64::BITS,
    "the rig reads each push ordinal as a usize"
);

fn checked<T>(minted: Option<T>) -> T {
    minted.expect("the store clock lies inside the time range of an id")
}

fn length(position: Position) -> usize {
    usize::try_from(position.get()).expect("a push ordinal fits in usize")
}

fn stored<T>(read: Result<T, tod_core::port_error::PortError>) -> T {
    read.expect("the in-memory store answers every read")
}

impl World {
    /// # Panics
    ///
    /// Where `start` lies outside the time range of an id.
    pub fn new(seed: u64, start: Timestamp, fixture: Fixture) -> Self {
        let host = InMemoryPorts::new(seed).worker();
        host.record_store().set(start);
        let entropy = host.ports().entropy;
        let scope = || checked(ScopeId::mint(start, entropy.next_u128()));
        let root = scope();
        let scopes: Vec<ScopeId> = fixture.sources.iter().map(|_| scope()).collect();
        let compartments = scopes.iter().copied().chain([root]).map(CompartmentId::of);
        let authority = compartments.fold(Authority::empty(), Authority::with_read);
        let publish = fixture.destinations.iter().cloned();
        let authority = publish.fold(authority, Authority::with_publish);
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
        for chunk in records.chunks(TRANSACTION_BOUND) {
            let puts = chunk.iter().cloned();
            let setup = puts.fold(Transaction::new(), |t, r| t.put(r, Expect::Absent));
            let committed = host.record_store().commit(setup);
            committed.expect("a fresh store takes the fixture's records, each source named once");
        }
        Self {
            host,
            fixture,
            subjects,
            pushes: Mutex::new(BTreeMap::new()),
            seats: Mutex::new(BTreeMap::new()),
        }
    }

    /// The unwrapped host handle, for the observer's reads and a test's setup. Arrivals go through `push`, which
    /// keeps the world's log of pushes, and clock moves through `move_store`.
    pub const fn host(&self) -> &InMemoryPorts {
        &self.host
    }

    pub const fn fixture(&self) -> &Fixture {
        &self.fixture
    }

    /// # Panics
    ///
    /// Where the fixture holds no subject of that ordinal.
    pub fn subject(&self, ordinal: usize) -> SubjectId {
        self.subjects[ordinal]
    }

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

    /// # Panics
    ///
    /// Where the slot's clock lies outside the time range of an id, where adding `offset` to the store clock
    /// overflows or underflows, and at the reserved slot number `Decision::NO_SLOT`.
    pub fn fill(&self, slot: SlotId, offset: i64, engine: Arc<dyn Engine>) -> Filled {
        let adapters = Arc::new(self.host.worker());
        let at = shifted(self.store_time(), offset);
        adapters.clock().set(at);
        let draw = self.host.ports().entropy.next_u128();
        let worker = checked(WorkerId::mint(at, draw));
        let (ports, gate) = slot_ports(slot, Arc::clone(&adapters), engine);
        let seat = Seat { adapters, offset };
        hold(&self.seats, "the world's seats").insert(slot, seat);
        let kernel = Kernel::new(ports, worker);
        Filled {
            kernel,
            gate,
            worker,
        }
    }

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

    /// Each source's pushed keys come from the world's own log of its pushes. A position of the in-memory intake
    /// is the ordinal of its push, so the stored and the acknowledged length are the ordinals of the cursor's
    /// position and of the intake's `acked`, also past the last push.
    pub fn snapshot(&self) -> Snapshot {
        let store = self.host.record_store();
        let at = self.store_time();
        let records = RecordKind::ALL
            .into_iter()
            .flat_map(|kind| stored(store.scan(kind)));
        let (intake, to) = (self.host.intake(), self.host.destination());
        let pushes = hold(&self.pushes, "the world's pushes");
        let sources = self.fixture.sources.iter().map(|plan| {
            let source = &plan.source;
            let cursor = stored(store.get(&Key::SourceCursor(source.clone())));
            let position = match cursor.map(|row| row.into_record()) {
                Some(Record::SourceCursor(cursor)) => cursor.position,
                _ => Position::START,
            };
            let stored_length = length(position);
            let acked = length(intake.acked(source));
            let pushed = pushes.get(source).cloned().unwrap_or_default();
            SourceLog::new(source.clone(), pushed, stored_length, acked)
        });
        let destinations = self.fixture.destinations.iter().map(|destination| {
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
    use tod_core::records::{DeliveryKey, DestinationId, EventKind, SourceId, Timestamp};

    use super::{Fixture, FixtureSource, World};
    use crate::ports::scripted::Scripted;
    use crate::ports::{Method, Outcome, SlotId, hold};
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
        };
        Fixture {
            sources: vec![source(0), source(1)],
            destinations: vec![to(0), to(1)],
            subjects: 2,
        }
    }

    pub(crate) fn arrival(key: &str) -> Arrival {
        let kind = EventKind::new("request").expect("a valid label");
        let key = DeliveryKey::new(key).expect("a valid key");
        Arrival::new(key, kind, Vec::new(), b"payload".to_vec())
    }

    pub(crate) struct Rig {
        pub(crate) engine: Arc<Scripted>,
        pub(crate) shared: Shared,
        pub(crate) decisions: Arc<Mutex<Vec<(SlotId, u16, u64)>>>,
    }

    pub(crate) fn rig() -> Rig {
        let engine = Arc::new(Scripted::default());
        let applied = Arc::new(AtomicU64::new(0));
        let raised = Arc::clone(&applied);
        engine.watch(move |_, call, outcome| {
            if call.method == Method::Commit && *outcome == Outcome::Done {
                raised.fetch_add(1, Ordering::Relaxed);
            }
        });
        let decisions = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&decisions);
        let shared = Shared {
            world: Arc::new(World::new(5, START, fixture())),
            engine: engine.clone(),
            applied,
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
    use std::sync::Arc;

    use tod_core::ports::destination::Destination;
    use tod_core::ports::intake::Intake;
    use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::predicates::{DestinationLog, HeldWrite, Snapshot, SourceLog};
    use tod_core::records::{
        CompartmentId, ContentHash, EffectKind, Key, Operation, OperationId, Position, ScopeId,
        Serves, Task, TaskId, Timestamp,
    };

    use super::World;
    use super::testing::{A, B, START, arrival, fixture, rig, source, to};
    use crate::ports::scripted::Scripted;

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
        for key in ["k1", "k2", "k3"] {
            world.push(0, arrival(key));
        }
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

        let snapshot = world.snapshot();
        assert_eq!(snapshot.at(), START);
        assert_eq!(snapshot.task(task), Some(&held));
        assert_eq!(snapshot.records()[&Key::Task(task)].version(), 1);
        assert_eq!(snapshot.records()[&cursor_key].version(), 2);
        assert_eq!(count(&snapshot, RecordKind::Scope), 3);
        assert_eq!(count(&snapshot, RecordKind::SourceCursor), 2);
        assert_eq!(count(&snapshot, RecordKind::Subject), 2);
        assert_eq!(snapshot.records().len(), 8);
        let keys = ["k1", "k2", "k3"]
            .map(|key| arrival(key).key().clone())
            .to_vec();
        let alpha = SourceLog::new(source(0), keys, 2, 1);
        let beta = SourceLog::new(source(1), Vec::new(), 0, 0);
        let sources: Vec<&SourceLog> = snapshot.sources().values().collect();
        assert_eq!(sources, [&alpha, &beta]);
        let mail = DestinationLog::new(to(0), vec![HeldWrite::new(id, receipt)], vec![id]);
        let tracker = DestinationLog::new(to(1), Vec::new(), Vec::new());
        let destinations: Vec<&DestinationLog> = snapshot.destinations().values().collect();
        assert_eq!(destinations, [&mail, &tracker]);
    }

    fn kind() -> EffectKind {
        EffectKind::new("send").expect("a valid label")
    }

    #[test]
    fn worker_is_called_once_at_build_and_once_for_each_fill() {
        let world = World::new(5, START, fixture());
        let engine = Arc::new(Scripted::default());
        let first = world.fill(A, 0, engine.clone());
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
        drop((ahead, behind));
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
}
