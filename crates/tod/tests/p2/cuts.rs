use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use tod::stores::{BLOBS, RECORDS};
use tod_blob_fs::FsBlobStore;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryKey, Event, EventStatus, Key, Position, SourceId, Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_kernel::Kernel;
use tod_store_sqlite::SqliteStore;

use crate::kill::{self, Child, Draws, Tally};
use crate::seam::{self, Cut, Seam};
use crate::shared::{
    Case, HOUR, Held, Ledger, Oracle, SPOOL, STORES, bundle, count, cursor, entropy, events,
    payloads, producer, register, source, spool_time, view, worker,
};

struct Plan {
    now: u64,
    max: usize,
    distinct: usize,
    repeats: usize,
    planned: Vec<Arrival>,
    window: Vec<Arrival>,
    scope: u128,
}

impl Plan {
    fn draw(seed: u64) -> Self {
        let mut draws = Draws::new(seed);
        let now = spool_time(&mut draws);
        let max = draws.count(2, 4);
        let repeats = draws.count(1, 2);
        let fits: Vec<usize> = (5..=8)
            .filter(|d| (d + repeats).is_multiple_of(max))
            .collect();
        let distinct = fits[draws.count(0, fits.len() - 1)];
        let tag = draws.next();
        let mut named = |name: &str, count: usize| -> Vec<Arrival> {
            let made = (0..count).map(|n| bundle(&mut draws, &format!("{name}-{tag:x}-{n}")));
            made.collect()
        };
        let bundles = named("bundle", distinct);
        let window = named("window", 4);
        let planned = loop {
            let mut list = bundles.clone();
            for _ in 0..repeats {
                let original = bundles[draws.count(0, distinct - 1)].clone();
                let found = list.iter().position(|arrival| *arrival == original);
                let from = found.expect("the original stands in the list") + 1;
                list.insert(draws.count(from, list.len()), original);
            }
            if chunks_hold_new(&list, max) && crosses(&list, max) {
                break list;
            }
        };
        assert_eq!(
            planned.len() % max,
            0,
            "the planned count is a multiple of max"
        );
        assert!(
            chunks_hold_new(&planned, max),
            "each chunk holds a new delivery id"
        );
        assert!(
            crosses(&planned, max),
            "a repeat stands in a later chunk than its original"
        );
        let scope = u128::from(Draws::new(seed ^ 0xc075).next()) << 64 | 1;
        Self {
            now,
            max,
            distinct,
            repeats,
            planned,
            window,
            scope,
        }
    }
}

fn rows_through(case: &Case, source: &SourceId, through: Position) -> i64 {
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let path = case.spool.join(tod_intake_spool::FILE_NAME);
    let connection =
        rusqlite::Connection::open_with_flags(path, flags).expect("open the spool file");
    let through = i64::try_from(through.get()).expect("a position below 2^63");
    let sql = "SELECT count(*) FROM delivery WHERE source = ?1 AND position <= ?2";
    let count = connection.query_row(
        sql,
        rusqlite::params![source.as_str().as_bytes(), through],
        |row| row.get(0),
    );
    count.expect("count the rows at or below a position")
}

fn chunks_hold_new(list: &[Arrival], max: usize) -> bool {
    let mut seen = BTreeSet::new();
    list.chunks(max).all(|chunk| {
        let fresh = chunk
            .iter()
            .filter(|arrival| seen.insert(arrival.key()))
            .count();
        fresh > 0
    })
}

fn crosses(list: &[Arrival], max: usize) -> bool {
    list.iter().enumerate().any(|(at, arrival)| {
        let original = list.iter().position(|other| other.key() == arrival.key());
        original.is_some_and(|original| original / max < at / max)
    })
}

fn child(role: &str, plan: &Plan, ci: &SourceId, seed: u64) -> ! {
    let dir = kill::dir();
    let words: Vec<&str> = role.split(' ').collect();
    let number = |word: &str| -> usize { word.parse().expect("a number in the role") };
    let ordinal = |word: &str| -> u64 { word.parse().expect("a kernel's ordinal in the role") };
    match words[..] {
        ["produce"] => {
            let planned = plan
                .planned
                .iter()
                .map(|arrival| (ci.clone(), arrival.clone()));
            producer(&dir, &planned.collect::<Vec<_>>())
        }
        ["window", index] => {
            let bundle = plan.window.get(number(index)).expect("a window bundle");
            producer(&dir, &[(ci.clone(), bundle.clone())])
        }
        ["kernel", at, "none"] => kernel(&dir, ordinal(at), None, plan, ci, seed),
        ["kernel", at, cut, armed] => {
            let armed = number(armed);
            assert!(armed >= 1, "a cut's ordinal counts from 1 in {role}");
            let armed = Some((Cut::parse(cut), armed));
            kernel(&dir, ordinal(at), armed, plan, ci, seed)
        }
        _ => panic!("an unknown role {role}"),
    }
}

fn kernel(
    dir: &Path,
    ordinal: u64,
    armed: Option<(Cut, usize)>,
    plan: &Plan,
    ci: &SourceId,
    seed: u64,
) -> ! {
    let (root, clock) = (dir.join(STORES), Arc::new(tod_store_sqlite::system_clock));
    let records = SqliteStore::open(&root.join(RECORDS), clock);
    let records = Arc::new(records.expect("the kernel opens the records beside its parent"));
    let blobs = FsBlobStore::open(&root.join(BLOBS));
    let blobs = Arc::new(blobs.expect("the kernel opens the blobs"));
    let spool = IntakeSpool::open(&dir.join(SPOOL)).expect("the kernel opens the spool");
    let seam = Seam::child(armed);
    let stream = entropy(seed, ordinal);
    let ports = seam::ports(&seam, records, blobs, Arc::new(spool), stream);
    let kernel = Kernel::new(ports, worker(stream));
    let outcome = kernel
        .intake(ci, plan.max)
        .expect("the kernel's intake answers");
    kill::report(&format!(
        "returned {} {} {:?}",
        outcome.position.get(),
        outcome.duplicates,
        outcome.stored
    ));
    kill::block()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Row {
    Read,
    Put(usize),
    Commit,
    Ack,
}

impl Row {
    const fn armed(self) -> (Cut, usize) {
        match self {
            Self::Read => (Cut::Read, 1),
            Self::Put(put) => (Cut::Put, put),
            Self::Commit => (Cut::Commit, 1),
            Self::Ack => (Cut::Ack, 1),
        }
    }
}

struct Chunk {
    p0: Position,
    p1: Position,
    taken: usize,
    new: Vec<Arrival>,
}

struct Run<'a> {
    test: &'a str,
    seed: u64,
    plan: &'a Plan,
    ci: SourceId,
    case: &'a Case,
    spool: IntakeSpool,
    records: SqliteStore,
    blobs: FsBlobStore,
    compartments: BTreeMap<SourceId, CompartmentId>,
    ledger: Ledger,
    oracle: Oracle,
    tally: Tally,
    ordinal: u64,
    stored: BTreeMap<DeliveryKey, (Event, u64)>,
    acked: Position,
    position: Position,
    version: u64,
    checked_at: Option<Timestamp>,
    first_kills: BTreeSet<Cut>,
    windows: usize,
    returned: usize,
}

impl Run<'_> {
    fn spawn(&mut self, armed: Option<(Cut, usize)>) -> Child {
        self.ordinal += 1;
        let role = match armed {
            Some((cut, ordinal)) => format!("kernel {} {} {ordinal}", self.ordinal, cut.name()),
            None => format!("kernel {} none", self.ordinal),
        };
        Child::spawn(self.test, &role, self.seed, self.case.dir())
    }

    fn chunk(&self) -> Chunk {
        let list = self.ledger.deliveries(&self.ci);
        let from = count(list, self.position);
        let taken = &list[from..(from + self.plan.max).min(list.len())];
        let mut seen: BTreeSet<_> = self.stored.keys().collect();
        let fresh = taken
            .iter()
            .filter(|(_, arrival)| seen.insert(arrival.key()));
        let new: Vec<_> = fresh.map(|(_, arrival)| arrival.clone()).collect();
        assert!(!new.is_empty(), "each nonempty chunk stores a new event");
        let (last, _) = taken.last().expect("a chunk holds a delivery");
        Chunk {
            p0: self.position,
            p1: Position::new(*last).expect("a reported position"),
            taken: taken.len(),
            new,
        }
    }

    fn kill(&mut self, chunk: &Chunk, row: Row) {
        let (cut, ordinal) = row.armed();
        let child = self.spawn(Some((cut, ordinal)));
        let site = format!("kernel {} at {} {ordinal}", self.ordinal, cut.name());
        self.calls(&child, chunk, row, &site);
        assert_eq!(
            child.line(&site),
            format!("cut {} {ordinal}", cut.name()),
            "{site}"
        );
        self.tally.reached += 1;
        if self.first_kills.insert(cut) {
            let deliveries = [(self.ci.clone(), self.plan.window[self.windows].clone())];
            let role = format!("window {}", self.windows);
            self.ledger
                .produce(self.test, &role, self.case, &deliveries);
            self.windows += 1;
            let snapshot = view(&self.records, &self.spool, &self.ledger);
            self.oracle
                .judge(&snapshot, &format!("the producer's end at {site}"));
        }
        child.kill(&site);
        self.tally.killed += 1;
        self.check(chunk, row, &site);
        self.tally.checked += 1;
    }

    fn calls(&self, child: &Child, chunk: &Chunk, row: Row, site: &str) {
        let source = self.ci.as_str();
        let list = self.ledger.deliveries(&self.ci);
        let start = count(list, chunk.p0);
        let arrivals: Vec<_> = list[start..start + chunk.taken]
            .iter()
            .map(|(_, arrival)| arrival)
            .collect();
        let (after, max, end) = (chunk.p0.get(), self.plan.max, chunk.p1.get());
        let read = format!("read {source} {after} {max} {end} {arrivals:?}");
        assert_eq!(child.line(site), read, "the planned read at {site}");
        let puts = match row {
            Row::Read => return,
            Row::Put(n) => n,
            Row::Commit | Row::Ack => chunk.new.len(),
        };
        for arrival in &chunk.new[..puts] {
            let hash = ContentHash::of(arrival.payload());
            let compartment = self.compartments[&self.ci];
            assert_eq!(
                child.line(site),
                format!("put {compartment:?} {hash:?}"),
                "the planned put at {site}"
            );
        }
        if matches!(row, Row::Commit | Row::Ack) {
            assert_eq!(child.line(site), "commit", "the planned commit at {site}");
        }
        if row == Row::Ack {
            assert_eq!(
                child.line(site),
                format!("ack {source} {end}"),
                "the planned ack at {site}"
            );
        }
    }

    fn check(&mut self, chunk: &Chunk, row: Row, site: &str) {
        let ci = &self.ci;
        let committed = matches!(row, Row::Commit | Row::Ack);
        let acked = if row == Row::Ack {
            chunk.p1
        } else {
            self.acked
        };
        assert_eq!(self.spool.acked(ci), Ok(acked), "acked after {site}");
        let after = self.ledger.after(ci, acked);
        let (last, _) = self
            .ledger
            .deliveries(ci)
            .last()
            .expect("a reported delivery");
        let last = Position::new(*last).expect("a reported position");
        let rows = (
            rows_through(self.case, ci, acked),
            rows_through(self.case, ci, last),
        );
        let retained = i64::try_from(after.len()).expect("a count below 2^63");
        assert_eq!(rows, (0, retained), "the spool's rows after {site}");
        let batch = self
            .spool
            .read(ci, Position::START, after.len() + 1)
            .expect("a read of the spool");
        assert_eq!(
            batch.arrivals(),
            &after[..],
            "the spool's deliveries after {site}"
        );
        let (stored, version) = cursor(&self.records, ci);
        let mut keys: BTreeSet<_> = self.stored.keys().cloned().collect();
        if committed {
            assert_eq!(stored.position, chunk.p1, "the cursor after {site}");
            let good = stored.checked_at.is_some() && stored.last_failure.is_none();
            assert!(good, "a good check and no failure after {site}");
            assert!(
                stored.checked_at >= self.checked_at,
                "the check time after {site}"
            );
            assert_eq!(version, self.version + 1, "one cursor commit after {site}");
            keys.extend(chunk.new.iter().map(|arrival| arrival.key().clone()));
        } else {
            let found = (stored.position, version);
            assert_eq!(found, (chunk.p0, self.version), "the cursor after {site}");
        }
        let snapshot = view(&self.records, &self.spool, &self.ledger);
        let found: BTreeSet<DeliveryKey> = events(&snapshot)
            .map(|event| event.delivery_id.key().clone())
            .collect();
        assert_eq!(
            (&found, events(&snapshot).count()),
            (&keys, keys.len()),
            "the events after {site}"
        );
        for event in events(&snapshot) {
            let key = event.delivery_id.key();
            let version = snapshot.records()[&Key::Event(event.id)].version();
            if let Some((previous, saved_version)) = self.stored.get(key) {
                assert_eq!(
                    (event, version),
                    (previous, *saved_version),
                    "an unchanged committed event after {site}"
                );
            } else {
                assert_eq!(
                    event.status,
                    EventStatus::Pending,
                    "a new event after {site}"
                );
                self.stored.insert(key.clone(), (event.clone(), version));
            }
        }
        payloads(
            &snapshot,
            &self.ledger,
            &self.blobs,
            &self.compartments,
            site,
        );
        if committed {
            self.position = chunk.p1;
            self.version = version;
            self.checked_at = stored.checked_at;
        } else {
            let puts = if let Row::Put(puts) = row { puts } else { 0 };
            let compartment = self.compartments[ci];
            let read = |arrival: &Arrival| {
                let hash = ContentHash::of(arrival.payload());
                self.blobs.get(compartment, &hash).expect("a read")
            };
            for arrival in &chunk.new[puts..] {
                assert_eq!(read(arrival), None, "a payload not yet put after {site}");
            }
            for arrival in &chunk.new[..puts] {
                let bytes = read(arrival);
                let put = bytes.as_deref();
                assert_eq!(put, Some(arrival.payload()), "a put payload after {site}");
            }
        }
        self.acked = acked;
        self.oracle.judge(&snapshot, site);
    }

    fn take(&mut self, chunk: &Chunk) {
        assert!(
            chunk.taken == 0 || chunk.taken == self.plan.max,
            "a returning child takes one full or empty batch"
        );
        let child = self.spawn(None);
        let site = format!("kernel {} with no cut", self.ordinal);
        self.calls(&child, chunk, Row::Ack, &site);
        let line = child.line(&site);
        self.check(chunk, Row::Ack, &site);
        let ids: Vec<_> = chunk
            .new
            .iter()
            .map(|arrival| self.stored[arrival.key()].0.id)
            .collect();
        let duplicates = chunk.taken - ids.len();
        let end = chunk.p1.get();
        assert_eq!(
            line,
            format!("returned {end} {duplicates} {ids:?}"),
            "the kernel's outcome at {site}"
        );
        self.returned += duplicates;
        child.finish(&site);
        let snapshot = view(&self.records, &self.spool, &self.ledger);
        self.oracle
            .judge(&snapshot, "after the returning kernel exits");
    }
}

pub fn run(test: &str) {
    let seed = kill::seed();
    let plan = Plan::draw(seed);
    let ci = source("ci");
    if let Some(role) = kill::role() {
        child(&role, &plan, &ci, seed);
    }
    let case = Case::new("cuts");
    let now = Timestamp::from_millis(plan.now);
    let spool = IntakeSpool::create(&case.spool, now).expect("the spool is made");
    let held = Held::new(tod_store_sqlite::system_clock().as_millis() - HOUR);
    let (records, blobs) = case.stores(&held);
    let compartment = register(&records, &ci, plan.scope);
    let (_, version) = cursor(&records, &ci);
    let acked = Position::new(plan.now * (1 << 20)).expect("the spool creation base");
    assert_eq!(spool.acked(&ci), Ok(acked), "the initial acknowledgement");
    let chunks = plan.planned.len() / plan.max;
    let mut run = Run {
        test,
        seed,
        plan: &plan,
        ci: ci.clone(),
        case: &case,
        spool,
        records,
        blobs,
        compartments: BTreeMap::from([(ci.clone(), compartment)]),
        ledger: Ledger::default(),
        oracle: Oracle::default(),
        tally: Tally {
            planned: plan.distinct + 2 * chunks + 1,
            ..Tally::default()
        },
        ordinal: 0,
        stored: BTreeMap::new(),
        acked,
        position: Position::START,
        version,
        checked_at: None,
        first_kills: BTreeSet::new(),
        windows: 0,
        returned: 0,
    };
    let planned: Vec<_> = plan
        .planned
        .iter()
        .map(|arrival| (ci.clone(), arrival.clone()))
        .collect();
    run.ledger.produce(test, "produce", &case, &planned);
    let first = view(&run.records, &run.spool, &run.ledger);
    run.oracle.judge(&first, "the first producer's end");
    for k in 0..chunks {
        let chunk = run.chunk();
        run.kill(&chunk, Row::Read);
        for put in 1..=chunk.new.len() {
            run.kill(&chunk, Row::Put(put));
        }
        if k % 2 == 0 {
            run.kill(&chunk, Row::Commit);
        } else {
            run.kill(&chunk, Row::Ack);
        }
    }
    assert_eq!(
        run.windows, 4,
        "a window append at the first kill of each kind"
    );
    let rest = run.ledger.after(&ci, run.position).len();
    assert_eq!(rest, 4, "the window appends follow the planned deliveries");
    for _ in 1..rest.div_ceil(plan.max) {
        let chunk = run.chunk();
        run.take(&chunk);
    }
    let last = run.chunk();
    run.kill(&last, Row::Commit);
    let empty = Chunk {
        p0: run.position,
        p1: run.position,
        taken: 0,
        new: Vec::new(),
    };
    run.take(&empty);
    let (stored, _) = cursor(&run.records, &ci);
    let ends = (run.spool.acked(&ci), run.spool.last(&ci));
    assert_eq!(
        ends,
        (Ok(stored.position), Ok(stored.position)),
        "acked and last after the empty read"
    );
    assert!(
        run.returned <= plan.repeats,
        "the returned duplicates stay within the repeats"
    );
    assert_eq!(run.returned, 0, "the returning kernels meet no repeat");
    let last = view(&run.records, &run.spool, &run.ledger);
    run.oracle.end(&last, "the case's end");
    run.oracle.close(&["i1_a", "i1_b", "end_intake"]);
    run.tally.close();
    drop(run);
    case.remove(&[compartment]);
}
