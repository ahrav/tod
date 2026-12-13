use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod::stores::{BLOBS, RECORDS};
use tod_core::ports::failure_bundles::{BundleKey, FailureBundle};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::predicates::{
    DestinationLog, Snapshot, SourceLog, Tally, end_intake, i1_a, i1_b, i5_e,
};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DeliveryKey, Event, Locator, Position, Scope, ScopeId,
    SourceCursor, SourceId, Timestamp, WorkerId,
};
use tod_core::verbs::IntakeHealth;
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{HostClock, SqliteStore};

use crate::kill::{Child, Draws};
use crate::scratch::Scratch;

pub const SPOOL: &str = "spool";
pub const STORES: &str = "stores";
pub const HOUR: u64 = 3_600_000;
pub const STALE_AFTER_MS: u64 = HOUR;

pub fn source(name: &str) -> SourceId {
    SourceId::new(name).expect("a valid source")
}

pub fn at(value: u64) -> Position {
    Position::new(value).expect("a position above 0")
}

pub fn entropy(seed: u64, ordinal: u64) -> u64 {
    Draws::new(seed ^ ordinal.wrapping_mul(0xd1b5_4a32_d192_ed03)).next()
}

pub fn worker(seed: u64) -> WorkerId {
    let draw = u128::from(seed) << 64 | u128::from(entropy(seed, 1));
    WorkerId::mint(Timestamp::from_millis(1), draw).expect("a worker id")
}

pub struct Case {
    scratch: Scratch,
    pub spool: PathBuf,
    pub root: PathBuf,
}

impl Case {
    pub fn new(name: &str) -> Self {
        let mut scratch = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), name);
        let spool = scratch.spool(SPOOL);
        let root = scratch.path().join(STORES);
        Self {
            scratch,
            spool,
            root,
        }
    }

    pub fn dir(&self) -> &Path {
        self.scratch.path()
    }

    pub fn remove(mut self, compartments: &[CompartmentId]) {
        let scratch = &mut self.scratch;
        scratch.dir(self.root.clone());
        let records = scratch.dir(self.root.join(RECORDS));
        scratch.database(records.join(tod_store_sqlite::FILE_NAME));
        let blobs = scratch.dir(self.root.join(BLOBS));
        scratch.file(blobs.join("LAYOUT"));
        for compartment in compartments {
            let bytes = compartment.scope().to_bytes();
            let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            scratch.database(blobs.join(format!("{hex}.db")));
        }
        self.scratch.remove();
    }
}

#[derive(Clone)]
pub struct Held(Arc<AtomicU64>);

impl Held {
    pub fn new(millis: u64) -> Self {
        Self(Arc::new(AtomicU64::new(millis)))
    }

    pub fn set(&self, millis: u64) {
        self.0.store(millis, Ordering::SeqCst);
    }

    pub fn clock(&self) -> HostClock {
        let held = Arc::clone(&self.0);
        Arc::new(move || Timestamp::from_millis(held.load(Ordering::SeqCst)))
    }
}
pub fn text(draws: &mut Draws, low: usize, high: usize) -> String {
    let len = draws.count(low, high);
    (0..len)
        .map(|_| char::from(b'a' + (draws.next() % 26) as u8))
        .collect()
}

pub fn bundle(draws: &mut Draws, key: &str) -> Arrival {
    let build = text(draws, 1, 40);
    let invariant = text(draws, 1, 40);
    let artifacts = (0..draws.count(0, 3))
        .map(|_| Locator::new(&text(draws, 1, 40)).expect("a valid locator"))
        .collect();
    let bundle = FailureBundle::new(
        BundleKey::new(key),
        build,
        draws.next(),
        invariant,
        artifacts,
    );
    bundle.arrival().expect("a bundle's arrival")
}

pub fn register(records: &SqliteStore, source: &SourceId, draw: u128) -> CompartmentId {
    let now = records.now().expect("the store's time");
    let scope = ScopeId::mint(now, draw).expect("a scope id");
    let compartment = CompartmentId::of(scope);
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let record = Scope::new(scope, Authority::empty(), budget, compartment, now);
    let cursor = SourceCursor::new(source.clone(), STALE_AFTER_MS, scope, compartment, now);
    let fixture = Transaction::new()
        .put(Record::Scope(record), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    records.commit(fixture).expect("the fixture commit");
    compartment
}

pub fn cursor(records: &SqliteStore, source: &SourceId) -> (SourceCursor, u64) {
    let row = records.get(&tod_core::records::Key::SourceCursor(source.clone()));
    let row = row
        .expect("a read of the cursor")
        .expect("a registered source");
    match row.record() {
        Record::SourceCursor(cursor) => (cursor.clone(), row.version()),
        other => panic!("{other:?} under a cursor key"),
    }
}

pub fn producer(dir: &Path, deliveries: &[(SourceId, Arrival)]) -> ! {
    let spool = IntakeSpool::open(&dir.join(SPOOL)).expect("the producer opens the spool");
    for (index, (source, arrival)) in deliveries.iter().enumerate() {
        let position = spool.append(source, arrival).expect("append");
        crate::kill::report(&format!("at {index} {}", position.get()));
    }
    drop(spool);
    crate::kill::block()
}

/// The ledger lists each source's deliveries as the producers reported them, in the order of their positions.
#[derive(Debug, Default)]
pub struct Ledger(BTreeMap<SourceId, Vec<(u64, Arrival)>>);

impl Ledger {
    pub fn produce(
        &mut self,
        test: &str,
        role: &str,
        case: &Case,
        deliveries: &[(SourceId, Arrival)],
    ) {
        let child = Child::spawn(test, role, crate::kill::seed(), case.dir());
        for (index, (source, arrival)) in deliveries.iter().enumerate() {
            let line = child.line("an append's return");
            let reported = line.strip_prefix(&format!("at {index} "));
            let position: u64 = reported.and_then(|at| at.parse().ok()).expect("a position");
            let list = self.0.entry(source.clone()).or_default();
            let rising = list.last().is_none_or(|(last, _)| *last < position);
            assert!(rising, "a source's positions rise across its appends");
            list.push((position, arrival.clone()));
        }
        child.finish("the producer's end");
    }

    pub fn deliveries(&self, source: &SourceId) -> &[(u64, Arrival)] {
        self.0.get(source).map_or(&[], Vec::as_slice)
    }

    pub fn through(&self, source: &SourceId, through: Position) -> &[(u64, Arrival)] {
        let list = self.deliveries(source);
        &list[..list.partition_point(|(at, _)| *at <= through.get())]
    }

    pub fn after(&self, source: &SourceId, through: Position) -> Vec<Arrival> {
        let list = self.deliveries(source);
        let from = list.partition_point(|(at, _)| *at <= through.get());
        list[from..]
            .iter()
            .map(|(_, arrival)| arrival.clone())
            .collect()
    }
}

/// `firsts` returns the first arrival for each distinct key, in order of first position.
pub fn firsts(deliveries: &[(u64, Arrival)]) -> Vec<&Arrival> {
    let mut seen = BTreeSet::new();
    let arrivals = deliveries.iter().map(|(_, arrival)| arrival);
    arrivals
        .filter(|arrival| seen.insert(arrival.key()))
        .collect()
}
pub struct View {
    pub snapshot: Snapshot,
    pub rows: Vec<Versioned>,
    pub events: Vec<Event>,
}

/// Each `SourceLog` expresses progress in ledger entries: its stored and acknowledged lengths count entries
/// through the source cursor and `spool.acked(source)`, respectively.
pub fn view(records: &SqliteStore, spool: &IntakeSpool, ledger: &Ledger) -> View {
    let at = records.now().expect("the store's time");
    let scans = RecordKind::ALL
        .into_iter()
        .map(|kind| records.scan(kind).expect("a scan"));
    let rows: Vec<Versioned> = scans.flatten().collect();
    let mut events = Vec::new();
    let mut cursors = BTreeMap::new();
    for row in &rows {
        match row.record() {
            Record::Event(event) => events.push(event.clone()),
            Record::SourceCursor(cursor) => {
                cursors.insert(cursor.source.clone(), cursor.position);
            }
            _ => {}
        }
    }
    let logs = ledger.0.iter().map(|(source, list)| {
        let stored = cursors.get(source).copied().unwrap_or(Position::START);
        let acked = spool.acked(source).expect("the spool's acked");
        let count = |through: Position| list.partition_point(|(at, _)| *at <= through.get());
        let keys = list
            .iter()
            .map(|(_, arrival)| arrival.key().clone())
            .collect();
        SourceLog::new(source.clone(), keys, count(stored), count(acked))
    });
    let snapshot = Snapshot::new(at, rows.clone(), logs, Vec::<DestinationLog>::new());
    View {
        snapshot,
        rows,
        events,
    }
}

#[derive(Debug, Default)]
pub struct Oracle(Tally);

impl Oracle {
    fn take(&mut self, tally: Tally, site: &str) {
        assert!(
            tally.is_clean(),
            "the predicates at {site}: {:?}",
            tally.violations
        );
        self.0 = std::mem::take(&mut self.0).join(tally);
    }

    pub fn judge(&mut self, view: &View, site: &str) {
        self.take(i1_a(&view.snapshot).join(i1_b(&view.snapshot)), site);
        let mut seen = BTreeSet::new();
        for event in &view.events {
            let first = seen.insert(&event.delivery_id);
            assert!(first, "a second event of {:?} at {site}", event.delivery_id);
        }
    }

    pub fn probe(&mut self, view: &View, source: &SourceId, answer: &IntakeHealth, site: &str) {
        self.judge(view, site);
        self.take(i5_e(&view.snapshot, source, answer), site);
    }

    pub fn end(&mut self, view: &View, site: &str) {
        self.judge(view, site);
        self.take(end_intake(&view.snapshot), site);
    }

    pub fn close(&self, functions: &[&str]) {
        for function in functions {
            let count = self.0.premise_count(function);
            assert!(count > 0, "{function} counts a premise over the case");
        }
    }
}

pub fn key(text: &str) -> DeliveryKey {
    DeliveryKey::new(text).expect("a valid key")
}
