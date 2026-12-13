use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use tod::stores::{self, RECORDS};
use tod_blob_fs::FsBlobStore;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryKey, EventStatus, Position, SourceId, Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_kernel::Kernel;
use tod_store_sqlite::SqliteStore;

use crate::kill::{self, Child, Draws, Tally};
use crate::seam::{self, Cut, Seam};
use crate::shared::{
    Case, HOUR, Held, Ledger, Oracle, SPOOL, STORES, bundle, cursor, entropy, firsts, producer,
    register, source, view, worker,
};

struct Plan {
    now: u64,
    max: usize,
    distinct: usize,
    repeats: usize,
    planned: Vec<Arrival>,
    window: Vec<Arrival>,
}

impl Plan {
    fn draw(seed: u64) -> Self {
        let mut draws = Draws::new(seed);
        let now = draws.within(1_690_000_000_000, 1_790_000_000_000);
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
            if chunks_hold_new(&list, max) {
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
        Self {
            now,
            max,
            distinct,
            repeats,
            planned,
            window,
        }
    }
}

fn rows_through(case: &Case, source: &SourceId, through: Position) -> i64 {
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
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

fn child(role: &str, plan: &Plan, ci: &SourceId, seed: u64) -> ! {
    let dir = kill::dir();
    let words: Vec<&str> = role.split(' ').collect();
    let number = |at: usize| -> usize { words[at].parse().expect("a number in the role") };
    match words[0] {
        "produce" => {
            let planned = plan
                .planned
                .iter()
                .map(|arrival| (ci.clone(), arrival.clone()));
            producer(&dir, &planned.collect::<Vec<_>>())
        }
        "window" => producer(&dir, &[(ci.clone(), plan.window[number(1)].clone())]),
        "kernel" => {
            let armed = (words[2] != "none").then(|| (Cut::parse(words[2]), number(3)));
            kernel(&dir, number(1) as u64, armed, plan, ci, seed)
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
    let stores = stores::open(&dir.join(STORES)).expect("the kernel opens the stores");
    let spool = IntakeSpool::open(&dir.join(SPOOL)).expect("the kernel opens the spool");
    let seam = Seam::child(armed);
    let stream = entropy(seed, ordinal);
    let (records, blobs) = (Arc::new(stores.records), Arc::new(stores.blobs));
    let ports = seam::ports(&seam, records, blobs, Arc::new(spool), stream);
    let outcome = Kernel::new(ports, worker(stream)).intake(ci, plan.max);
    let outcome = outcome.expect("the kernel's intake answers");
    kill::report(&format!(
        "returned {} {}",
        outcome.stored.len(),
        outcome.duplicates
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
    compartment: CompartmentId,
    ledger: Ledger,
    oracle: Oracle,
    tally: Tally,
    ordinal: u64,
    stored: BTreeSet<DeliveryKey>,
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
        let from = list.partition_point(|(at, _)| *at <= self.position.get());
        let taken = &list[from..(from + self.plan.max).min(list.len())];
        let mut seen = self.stored.clone();
        let fresh = taken
            .iter()
            .filter(|(_, arrival)| seen.insert(arrival.key().clone()));
        let new = fresh.map(|(_, arrival)| arrival.clone()).collect();
        let (last, _) = taken.last().expect("a chunk holds a delivery");
        Chunk {
            p0: self.position,
            p1: crate::shared::at(*last),
            taken: taken.len(),
            new,
        }
    }

    fn kill(&mut self, chunk: &Chunk, row: Row) {
        let (cut, ordinal) = row.armed();
        let child = self.spawn(Some((cut, ordinal)));
        let site = format!("kernel {} at {} {ordinal}", self.ordinal, cut.name());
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
            let view = view(&self.records, &self.spool, &self.ledger);
            self.oracle
                .judge(&view, &format!("the producer's end at {site}"));
        }
        child.kill(&site);
        self.tally.killed += 1;
        self.check(chunk, row, &site);
        self.tally.checked += 1;
    }
    fn check(&mut self, chunk: &Chunk, row: Row, site: &str) {
        let ci = &self.ci;
        let acked = if row == Row::Ack {
            chunk.p1
        } else {
            self.acked
        };
        assert_eq!(self.spool.acked(ci), Ok(acked), "acked after {site}");
        assert_eq!(
            rows_through(self.case, ci, acked),
            0,
            "no row at or below acked after {site}"
        );
        let batch = self
            .spool
            .read(ci, Position::START, usize::MAX)
            .expect("a whole read");
        let after = self.ledger.after(ci, acked);
        assert_eq!(
            batch.arrivals(),
            &after[..],
            "the spool's deliveries after {site}"
        );
        let (stored, version) = cursor(&self.records, ci);
        let mut keys = self.stored.clone();
        if let Row::Read | Row::Put(_) = row {
            let found = (stored.position, version);
            assert_eq!(found, (chunk.p0, self.version), "the cursor after {site}");
        } else {
            assert_eq!(stored.position, chunk.p1, "the cursor after {site}");
            assert!(
                !chunk.new.is_empty(),
                "the chunk stores a new event at {site}"
            );
            let good = stored.checked_at.is_some() && stored.last_failure.is_none();
            assert!(good, "a good check and no failure after {site}");
            let moved = (stored.checked_at >= self.checked_at, version > self.version);
            assert_eq!(
                moved,
                (true, true),
                "the commit moved the cursor after {site}"
            );
            keys.extend(chunk.new.iter().map(|arrival| arrival.key().clone()));
        }
        let view = view(&self.records, &self.spool, &self.ledger);
        let found: BTreeSet<DeliveryKey> = view
            .events
            .iter()
            .map(|event| event.delivery_id.key().clone())
            .collect();
        assert_eq!(
            (&found, view.events.len()),
            (&keys, keys.len()),
            "the events after {site}"
        );
        let read = |hash: &ContentHash| self.blobs.get(self.compartment, hash).expect("a read");
        let puts = match row {
            Row::Read => Some(0),
            Row::Put(puts) => Some(puts),
            Row::Commit | Row::Ack => None,
        };
        if let Some(puts) = puts {
            for arrival in &chunk.new[puts..] {
                let bytes = read(&ContentHash::of(arrival.payload()));
                assert_eq!(bytes, None, "a payload not yet put after {site}");
            }
            for arrival in &chunk.new[..puts] {
                let bytes = read(&ContentHash::of(arrival.payload()));
                assert_eq!(
                    bytes.as_deref(),
                    Some(arrival.payload()),
                    "a put payload after {site}"
                );
            }
        }
        if let Row::Commit | Row::Ack = row {
            let deliveries = self.ledger.deliveries(ci).to_vec();
            let firsts = firsts(&deliveries);
            for event in &view.events {
                let first = firsts
                    .iter()
                    .find(|arrival| arrival.key() == event.delivery_id.key());
                let payload = first.expect("a reported delivery").payload();
                let hash = ContentHash::of(payload);
                assert_eq!(
                    event.payload_hash, hash,
                    "the hash of the first delivery after {site}"
                );
                let fresh = chunk
                    .new
                    .iter()
                    .any(|arrival| arrival.key() == event.delivery_id.key());
                if fresh {
                    assert_eq!(
                        event.status,
                        EventStatus::Pending,
                        "a new event after {site}"
                    );
                }
                {
                    let bytes = read(&hash);
                    assert_eq!(
                        bytes.as_deref(),
                        Some(payload),
                        "a stored payload after {site}"
                    );
                }
            }
            self.stored = keys;
            self.position = chunk.p1;
            self.version = version;
            self.checked_at = stored.checked_at;
        }
        self.acked = acked;
        self.oracle.judge(&view, site);
    }

    fn take(&mut self, chunk: &Chunk) {
        let child = self.spawn(None);
        let site = format!("kernel {} with no cut", self.ordinal);
        let line = child.line(&site);
        child.finish(&site);
        let words: Vec<&str> = line.split(' ').collect();
        let ["returned", stored, duplicates] = words[..] else {
            panic!("the kernel's answer after {site}: {line}");
        };
        let count = |word: &str| -> usize { word.parse().expect("a count in the answer") };
        let (stored, duplicates) = (count(stored), count(duplicates));
        assert_eq!(stored, chunk.new.len(), "the stored ids after {site}");
        assert_eq!(
            duplicates,
            chunk.taken - stored,
            "the duplicates after {site}"
        );
        self.returned += duplicates;
        if chunk.p1 == chunk.p0 {
            assert_eq!(duplicates, 0, "an empty read returns no duplicate");
            let view = view(&self.records, &self.spool, &self.ledger);
            self.oracle.judge(&view, &site);
        } else {
            self.check(chunk, Row::Ack, &site);
        }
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
    let made = stores::create(&case.root).expect("both stores are made");
    drop(made.records);
    let held = Held::new(tod_store_sqlite::system_clock().as_millis() - HOUR);
    let records = SqliteStore::open(&case.root.join(RECORDS), held.clock());
    let records = records.expect("the record store opens");
    let mut draws = Draws::new(seed ^ 0xc075);
    let compartment = register(&records, &ci, u128::from(draws.next()) << 64 | 1);
    let (_, version) = cursor(&records, &ci);
    let acked = spool.acked(&ci).expect("the spool's acked");
    let chunks = plan.planned.len() / plan.max;
    let mut run = Run {
        test,
        seed,
        plan: &plan,
        ci: ci.clone(),
        case: &case,
        spool,
        records,
        blobs: made.blobs,
        compartment,
        ledger: Ledger::default(),
        oracle: Oracle::default(),
        tally: Tally {
            planned: plan.distinct + 2 * chunks + 1,
            ..Tally::default()
        },
        ordinal: 0,
        stored: BTreeSet::new(),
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
