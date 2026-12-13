use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use tod::stores::{self, RECORDS};
use tod_blob_fs::FsBlobStore;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventKind,
    EventStatus, MAX_BODY_LEN, SourceId, SubjectId, TaskId, Timestamp,
};
use tod_core::verbs::HealthState;
use tod_intake_spool::{IntakeSpool, MAX_SUBJECTS};
use tod_kernel::Kernel;
use tod_store_sqlite::SqliteStore;

use crate::kill::{self, Draws};
use crate::seam::{self, Cut, Seam};
use crate::shared::{
    Case, HOUR, Held, Ledger, Oracle, View, bundle, cursor, entropy, firsts, key, producer,
    register, source, view, worker,
};

const LARGE: usize = 1_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Placement {
    InTheRead,
    InALaterRead,
    AfterTheAck,
}

struct Plan {
    now: u64,
    sources: [SourceId; 2],
    waves: [[Vec<Arrival>; 2]; 3],
    first: usize,
    third: usize,
    repeats: usize,
    largest: Arrival,
}

fn id(draws: &mut Draws) -> u128 {
    u128::from(draws.next()) << 64 | u128::from(draws.next())
}

fn insert_after(draws: &mut Draws, list: &mut Vec<Arrival>, from: usize, arrival: &Arrival) {
    let at = draws.count(from, list.len());
    list.insert(at, arrival.clone());
}

/// `largest` exercises `append` with `MAX_BODY_LEN` payload bytes, `MAX_SUBJECTS` subjects, and a 256-byte key
/// in one arrival.
pub fn largest(draws: &mut Draws, with_task: bool) -> Arrival {
    let stamp = Timestamp::from_millis(draws.within(1, 1 << 40));
    let mut text = String::from("\u{7}\u{e9}");
    while text.len() < 256 {
        text.push(char::from(b'a' + (draws.next() % 26) as u8));
    }
    assert_eq!(text.len(), 256, "the key holds 256 bytes");
    let subjects = (0..MAX_SUBJECTS)
        .map(|_| SubjectId::mint(stamp, id(draws)).expect("a subject id"))
        .collect();
    let mut payload = Vec::with_capacity(MAX_BODY_LEN);
    while payload.len() < MAX_BODY_LEN {
        payload.extend_from_slice(&draws.next().to_le_bytes());
    }
    payload.truncate(MAX_BODY_LEN);
    let kind = EventKind::new(&"k".repeat(EventKind::MAX_LEN)).expect("a valid kind");
    let correlation = CorrelationId::mint(stamp, id(draws)).expect("a correlation id");
    let arrival =
        Arrival::new(key(&text), kind, subjects, payload).with_correlation_id(correlation);
    if !with_task {
        return arrival;
    }
    arrival.with_task(TaskId::mint(stamp, id(draws)).expect("a task id"))
}

impl Plan {
    fn draw(seed: u64) -> Self {
        use Placement::{AfterTheAck, InALaterRead, InTheRead};
        let mut draws = Draws::new(seed);
        let now = draws.within(1_690_000_000_000, 1_790_000_000_000);
        let distinct = draws.count(35, 60);
        let repeats = draws.count(4, 12);
        let tag = draws.next();
        let bundles: Vec<Arrival> = (0..distinct)
            .map(|n| bundle(&mut draws, &format!("bundle-{tag:x}-{n}")))
            .collect();
        let mut placements = vec![InTheRead, InALaterRead, AfterTheAck];
        while placements.len() < repeats {
            placements.push([InTheRead, InALaterRead, AfterTheAck][draws.count(0, 2)]);
        }
        // `window` counts distinct bundles in the first source's first read; `first` includes repeats in that
        // read.
        let window = draws.count(1, (distinct - 33).min(15));
        let later = draws.count(31, distinct - window - 2);
        let tail = draws.count(0, later);
        let second = distinct - window - later;
        let early = draws.count(1, second - 1);
        let mut a0 = bundles[..window].to_vec();
        let b0 = bundles[window + later..][..early].to_vec();
        let mut a_tail = bundles[window..window + tail].to_vec();
        let mut a1 = bundles[window + tail..window + later].to_vec();
        let mut b1 = bundles[window + later + early..].to_vec();
        for placement in placements.iter().copied() {
            let beside = placement == AfterTheAck && draws.next().is_multiple_of(2);
            let original = if beside {
                b0[draws.count(0, early - 1)].clone()
            } else {
                bundles[draws.count(0, window - 1)].clone()
            };
            match placement {
                InTheRead => {
                    let found = a0.iter().position(|arrival| *arrival == original);
                    let from = found.expect("the original stands in the window") + 1;
                    insert_after(&mut draws, &mut a0, from, &original);
                }
                InALaterRead => insert_after(&mut draws, &mut a_tail, 0, &original),
                AfterTheAck if beside => insert_after(&mut draws, &mut b1, 0, &original),
                AfterTheAck => insert_after(&mut draws, &mut a1, 0, &original),
            }
        }
        let first = a0.len();
        assert!(first < 30, "the first call's max stands below 30");
        a0.extend(a_tail);
        let pending = a0.len() - first + a1.len();
        let third = draws.count(31, pending);
        let largest = largest(&mut draws, true);
        Self {
            now,
            sources: [source("ci-alpha"), source("ci-beta")],
            waves: [[a0, b0], [a1, b1], [Vec::new(), vec![largest.clone()]]],
            first,
            third,
            repeats,
            largest,
        }
    }

    fn deliveries(&self, wave: usize, side: usize) -> Vec<(SourceId, Arrival)> {
        let list = self.waves[wave][side].iter();
        list.map(|arrival| (self.sources[side].clone(), arrival.clone()))
            .collect()
    }
}

struct Watch {
    records: Arc<SqliteStore>,
    spool: Arc<IntakeSpool>,
    books: Mutex<(Ledger, Oracle)>,
}

impl Watch {
    fn with<T>(&self, body: impl FnOnce(&mut Ledger, &mut Oracle) -> T) -> T {
        let mut books = self.books.lock().unwrap_or_else(PoisonError::into_inner);
        let (ledger, oracle) = &mut *books;
        body(ledger, oracle)
    }

    fn view(&self) -> View {
        self.with(|ledger, _| view(&self.records, &self.spool, ledger))
    }

    fn judge(&self, site: &str) {
        self.with(|ledger, oracle| oracle.judge(&view(&self.records, &self.spool, ledger), site));
    }
}
struct Burst {
    plan: Plan,
    case: Case,
    watch: Arc<Watch>,
    blobs: Arc<FsBlobStore>,
    held: Held,
    clock: u64,
    kernel: Kernel,
    compartments: [CompartmentId; 2],
    duplicates: usize,
    created: BTreeMap<(SourceId, DeliveryKey), u64>,
    handled: bool,
    checked: [Option<u64>; 2],
}

impl Burst {
    fn produce(&self, test: &str, wave: usize) {
        for side in 0..2 {
            let deliveries = self.plan.deliveries(wave, side);
            if !deliveries.is_empty() {
                let role = format!("produce {wave} {side}");
                self.watch
                    .with(|ledger, _| ledger.produce(test, &role, &self.case, &deliveries));
            }
        }
    }

    fn call(&mut self, side: usize, max: usize) -> usize {
        self.clock += 1_000;
        self.held.set(self.clock);
        let source = &self.plan.sources[side];
        let outcome = self.kernel.intake(source, max).expect("intake answers");
        self.checked[side] = Some(self.clock);
        self.duplicates += outcome.duplicates;
        self.check(&format!("the call on {source:?} with max {max}"));
        for side in 0..2 {
            self.probe(side);
        }
        outcome.stored.len() + outcome.duplicates
    }

    /// `check` requires a one-to-one correspondence between stored events and distinct deliveries through each
    /// source's stored cursor.
    fn check(&mut self, site: &str) {
        let view = self.watch.view();
        let (mut events, mut repeats) = (0, 0);
        for (side, source) in self.plan.sources.iter().enumerate() {
            let (stored, _) = cursor(&self.watch.records, source);
            let taken = self
                .watch
                .with(|ledger, _| ledger.through(source, stored.position).to_vec());
            let firsts = firsts(&taken);
            repeats += taken.len() - firsts.len();
            events += firsts.len();
            for arrival in firsts {
                let delivery = DeliveryId::new(source.clone(), arrival.key().clone());
                let found: Vec<&Event> = view
                    .events
                    .iter()
                    .filter(|event| event.delivery_id == delivery)
                    .collect();
                let [event] = found[..] else {
                    panic!("one event of {delivery:?} after {site}: {found:?}");
                };
                let hash = ContentHash::of(arrival.payload());
                let compartment = self.compartments[side];
                assert_eq!(
                    (event.payload_hash, event.compartment),
                    (hash, compartment),
                    "{site}"
                );
                let bytes = self
                    .blobs
                    .get(compartment, &hash)
                    .expect("a read of the payload");
                assert_eq!(
                    bytes.as_deref(),
                    Some(arrival.payload()),
                    "the payload after {site}"
                );
                let made = *self
                    .created
                    .entry((source.clone(), arrival.key().clone()))
                    .or_insert(self.clock);
                assert_eq!(event.created_at, Timestamp::from_millis(made), "{site}");
            }
        }
        assert_eq!(
            view.events.len(),
            events,
            "one event per distinct delivery after {site}"
        );
        assert_eq!(
            self.duplicates, repeats,
            "the summed duplicates after {site}"
        );
        self.watch.with(|_, oracle| oracle.judge(&view, site));
    }

    fn probe(&self, side: usize) {
        let source = &self.plan.sources[side];
        let site = format!("the probe of {source:?}");
        let records = &self.watch.records;
        let before = (self.watch.view().rows, records.now());
        let answer = self
            .kernel
            .intake_health(source)
            .expect("the probe answers");
        let view = self.watch.view();
        assert_eq!(
            (view.rows.clone(), records.now()),
            before,
            "{site} moves no time and no record"
        );
        let pending = self
            .created
            .iter()
            .filter(|((of, _), _)| of == source && !self.handled);
        let times: Vec<u64> = pending.map(|(_, made)| *made).collect();
        let state = if times.is_empty() {
            HealthState::Quiet
        } else {
            HealthState::Busy
        };
        let oldest = times.iter().min().map(|made| Timestamp::from_millis(*made));
        let found = (answer.state, answer.pending, answer.oldest_pending_at);
        assert_eq!(found, (state, times.len(), oldest), "{site}");
        let checked = self.checked[side].map(Timestamp::from_millis);
        assert_eq!(answer.checked_at, checked, "the last good check of {site}");
        self.watch
            .with(|_, oracle| oracle.probe(&view, source, &answer, &site));
    }

    fn handle_all(&mut self) {
        let records = &self.watch.records;
        let rows = records
            .scan(RecordKind::Event)
            .expect("a scan of the events");
        for chunk in rows.chunks(64) {
            let mut fixture = Transaction::new();
            for row in chunk {
                let Record::Event(mut event) = row.record().clone() else {
                    panic!("a scan of events holds events");
                };
                event.status = EventStatus::Handled;
                fixture = fixture.put(Record::Event(event), Expect::Version(row.version()));
            }
            records.commit(fixture).expect("the fixture commit");
        }
        self.handled = true;
    }
}
pub fn run(test: &str) {
    let seed = kill::seed();
    let plan = Plan::draw(seed);
    if let Some(role) = kill::role() {
        let mut parts = role.split(' ');
        assert_eq!(parts.next(), Some("produce"), "a producer's role");
        let mut index = || {
            parts
                .next()
                .and_then(|part| part.parse().ok())
                .expect("an index")
        };
        let (wave, side) = (index(), index());
        producer(&kill::dir(), &plan.deliveries(wave, side));
    }
    let case = Case::new("burst");
    let now = Timestamp::from_millis(plan.now);
    let spool = Arc::new(IntakeSpool::create(&case.spool, now).expect("the spool is made"));
    let host = tod_store_sqlite::system_clock().as_millis();
    let held = Held::new(host - HOUR);
    // The first wave tests that producers can spool deliveries before `stores::create` creates the stores.
    let mut first_wave = Ledger::default();
    for side in 0..2 {
        let role = format!("produce 0 {side}");
        first_wave.produce(test, &role, &case, &plan.deliveries(0, side));
    }
    let absent = std::fs::symlink_metadata(&case.root).map_err(|error| error.kind());
    assert_eq!(
        absent.err(),
        Some(std::io::ErrorKind::NotFound),
        "no producer made the stores"
    );
    let made = stores::create(&case.root).expect("both stores are made");
    drop(made.records);
    let blobs = Arc::new(made.blobs);
    let records = SqliteStore::open(&case.root.join(RECORDS), held.clock());
    let records = Arc::new(records.expect("the record store opens"));
    let mut draws = Draws::new(seed ^ 0x5c0e);
    let compartments = plan.sources.clone().map(|source| {
        let draw = u128::from(draws.next()) << 64 | u128::from(draws.next());
        register(&records, &source, draw)
    });
    let watch = Arc::new(Watch {
        records: Arc::clone(&records),
        spool: Arc::clone(&spool),
        books: Mutex::new((first_wave, Oracle::default())),
    });
    let seen = Arc::clone(&watch);
    let seam = Seam::new(Box::new(move |cut, ordinal| {
        if matches!(cut, Cut::Commit | Cut::Ack) {
            seen.judge(&format!("{} {ordinal}", cut.name()));
        }
    }));
    let ports = seam::ports(&seam, records, blobs.clone(), spool, entropy(seed, 0));
    let mut burst = Burst {
        kernel: Kernel::new(ports, worker(seed)),
        plan,
        case,
        watch,
        blobs,
        held,
        clock: host - HOUR,
        compartments,
        duplicates: 0,
        created: BTreeMap::new(),
        handled: false,
        checked: [None; 2],
    };
    let first = burst.plan.first;
    assert_eq!(
        burst.call(0, first),
        first,
        "the call with max below 30 takes its window"
    );
    burst.call(1, 30);
    burst.produce(test, 1);
    let third = burst.plan.third;
    let pending = burst.watch.with(|ledger, _| {
        let source = &burst.plan.sources[0];
        ledger
            .after(source, burst.watch.spool.acked(source).expect("acked"))
            .len()
    });
    assert!(
        pending > 30,
        "the first source holds 31 deliveries at least"
    );
    assert!(
        burst.call(0, third) > 30,
        "the call with max above 30 consumes more than 30"
    );
    burst.call(0, LARGE);
    burst.call(1, LARGE);
    burst.produce(test, 2);
    burst.call(1, LARGE);
    burst.check_largest();
    let repeats = burst.plan.repeats;
    assert_eq!(
        burst.duplicates, repeats,
        "every repeat was taken in as a duplicate"
    );
    burst.handle_all();
    for side in 0..2 {
        burst.probe(side);
    }
    let last = burst.watch.view();
    burst.watch.with(|_, oracle| {
        oracle.end(&last, "the case's end");
        oracle.close(&["i1_a", "i1_b", "end_intake", "i5_e"]);
    });
    let Burst {
        case,
        compartments,
        kernel,
        watch,
        blobs,
        ..
    } = burst;
    drop((kernel, seam, watch, blobs));
    case.remove(&compartments);
}

impl Burst {
    fn check_largest(&self) {
        let largest = &self.plan.largest;
        let view = self.watch.view();
        let delivery = DeliveryId::new(self.plan.sources[1].clone(), largest.key().clone());
        let event = view
            .events
            .iter()
            .find(|event| event.delivery_id == delivery);
        let event = event.expect("the largest arrival's event");
        let found = (
            &event.subjects[..],
            event.task,
            event.correlation_id,
            &event.kind,
        );
        let expected = (
            largest.subjects(),
            largest.task(),
            largest.correlation_id(),
            largest.kind(),
        );
        assert_eq!(found, expected, "the largest arrival's fields on its event");
    }
}
