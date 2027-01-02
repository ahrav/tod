use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use tod::stores::BLOBS;
use tod_blob_fs::FsBlobStore;
use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
use tod_core::ports::record_store::{
    Expect, Record, RecordKind, RecordStore, TRANSACTION_BOUND, Transaction,
};
use tod_core::predicates::{Snapshot, i3_a};
use tod_core::records::{
    CancelRule, CompartmentId, CorrelationId, DeliveryId, DeliveryKey, Event, EventId, EventKind,
    EventStatus, MAX_BODY_LEN, Position, Serves, SourceId, SubjectId, Task, TaskId, Timestamp,
    Trigger, Wait, WaitState,
};
use tod_core::verbs::HealthState;
use tod_intake_spool::{IntakeSpool, MAX_SUBJECTS};
use tod_kernel::Kernel;
use tod_store_sqlite::SqliteStore;

use crate::kill::{self, Draws};
use crate::seam::{self, Cut, Seam};
use crate::shared::{
    Case, HOUR, Held, Ledger, Oracle, bundle, cursor, entropy, events, firsts, id, payloads,
    producer, register, source, spool_time, view, worker,
};

const LARGE: usize = 1_000;
const ADDED_REPEATS: usize = 4;

const _: () = assert!(COMMIT_BOUND == 30);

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
    scopes: [u128; 2],
}

fn insert_after(draws: &mut Draws, list: &mut Vec<Arrival>, from: usize, arrival: &Arrival) {
    let at = draws.count(from, list.len());
    list.insert(at, arrival.clone());
}

/// `largest` exercises the payload, subject-count, key and kind limits in a single `Arrival` with a correlation
/// id.
pub fn largest(draws: &mut Draws) -> Arrival {
    let stamp = Timestamp::from_millis(draws.within(1, 1 << 40));
    let mut text = String::from("\u{7}\u{e9}");
    while text.len() < DeliveryKey::MAX_LEN {
        text.push(char::from(b'a' + (draws.next() % 26) as u8));
    }
    let subjects: Vec<SubjectId> = (0..MAX_SUBJECTS)
        .map(|_| SubjectId::mint(stamp, id(draws)).expect("a subject id"))
        .collect();
    let mut payload = Vec::with_capacity(MAX_BODY_LEN);
    while payload.len() < MAX_BODY_LEN {
        payload.extend_from_slice(&draws.next().to_le_bytes());
    }
    payload.truncate(MAX_BODY_LEN);
    let kind = EventKind::new(&"k".repeat(EventKind::MAX_LEN)).expect("a valid kind");
    let dimensions = (
        text.len(),
        subjects.len(),
        payload.len(),
        kind.as_str().len(),
    );
    assert_eq!(
        dimensions,
        (256, 65_280, 1_048_576, 64),
        "the arrival stands at the ticket's bounds"
    );
    let correlation = CorrelationId::mint(stamp, id(draws)).expect("a correlation id");
    let key = DeliveryKey::new(&text).expect("a valid key");
    Arrival::new(key, kind, subjects, payload).with_correlation_id(correlation)
}

impl Plan {
    fn draw(seed: u64) -> Self {
        use Placement::{AfterTheAck, InALaterRead, InTheRead};
        let mut draws = Draws::new(seed);
        let now = spool_time(&mut draws);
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
        // Drawing the twins from `added` preserves the sequence produced by `draws`.
        let mut added = Draws::new(seed ^ 0xadd5);
        let twin = |draws: &mut Draws| -> Arrival {
            let original = &bundles[draws.count(0, window - 1)];
            let other = bundle(draws, original.key().as_str());
            let differs = other.key() == original.key() && other.payload() != original.payload();
            assert!(differs, "a twin keeps the key and changes the bytes");
            other
        };
        let inside = twin(&mut added);
        let found = a0.iter().rposition(|arrival| arrival.key() == inside.key());
        let from = found.expect("the original stands in the window") + 1;
        a0.insert(from, inside);
        let late = twin(&mut added);
        let retry = bundles[window + added.count(0, later - 1)].clone();
        let shared = twin(&mut added);
        b1.insert(0, shared.clone());
        b1.insert(2, shared);
        let first = a0.len();
        assert!(first < COMMIT_BOUND, "the first call's max stands below 30");
        a0.extend(a_tail);
        let pending = a0.len() - first + a1.len();
        let third = draws.count(COMMIT_BOUND + 1, pending - 1);
        let stamp = Timestamp::from_millis(now);
        let task = TaskId::mint(stamp, id(&mut draws)).expect("a task id");
        let largest = largest(&mut draws).with_task(task);
        let mut scope_draws = Draws::new(seed ^ 0x5c0e);
        let scopes = [id(&mut scope_draws), id(&mut scope_draws)];
        Self {
            now,
            sources: [source("ci-alpha"), source("ci-beta")],
            waves: [[a0, b0], [a1, b1], [vec![late, retry], vec![largest]]],
            first,
            third,
            repeats: repeats + ADDED_REPEATS,
            scopes,
        }
    }

    fn deliveries(&self, wave: usize, side: usize) -> Vec<(SourceId, Arrival)> {
        let list = self.waves[wave][side].iter();
        list.map(|arrival| (self.sources[side].clone(), arrival.clone()))
            .collect()
    }
}

#[derive(Default)]
struct Books {
    ledger: Ledger,
    oracle: Oracle,
    active: Option<SourceId>,
    cuts: Vec<(Cut, Position, Position, Option<Position>)>,
    puts: usize,
}

struct Watch {
    records: Arc<SqliteStore>,
    spool: Arc<IntakeSpool>,
    blobs: FsBlobStore,
    compartments: BTreeMap<SourceId, CompartmentId>,
    books: Mutex<Books>,
}

impl Watch {
    fn with<T>(&self, body: impl FnOnce(&mut Books) -> T) -> T {
        let mut books = self.books.lock().unwrap_or_else(PoisonError::into_inner);
        body(&mut books)
    }

    fn view(&self) -> Snapshot {
        self.with(|books| view(&self.records, &self.spool, &books.ledger))
    }

    fn cut(&self, cut: Cut, ordinal: usize, ok: bool, through: Option<Position>) {
        let site = format!("{} {ordinal}", cut.name());
        assert!(ok, "the kernel's {site} returned an error");
        self.with(|books| {
            if cut == Cut::Put {
                books.puts += 1;
                return;
            }
            let source = books.active.as_ref().expect("a cut during intake");
            let (stored, _) = cursor(&self.records, source);
            let acked = self.spool.acked(source).expect("the spool's acked");
            books.cuts.push((cut, stored.position, acked, through));
            let snapshot = view(&self.records, &self.spool, &books.ledger);
            books.oracle.judge(&snapshot, &site);
            payloads(
                &snapshot,
                &books.ledger,
                &self.blobs,
                &self.compartments,
                &site,
            );
        });
    }
}

struct Burst {
    plan: Plan,
    case: Case,
    watch: Arc<Watch>,
    held: Held,
    clock: u64,
    kernel: Kernel,
    consumed: [usize; 2],
    duplicates: usize,
    created: BTreeMap<(SourceId, DeliveryKey), u64>,
    handled: BTreeSet<(SourceId, DeliveryKey)>,
    checked: [Option<u64>; 2],
}

impl Burst {
    fn produce(&self, test: &str, wave: usize) {
        for side in 0..2 {
            let deliveries = self.plan.deliveries(wave, side);
            if !deliveries.is_empty() {
                let role = format!("produce {wave} {side}");
                #[cfg(target_os = "linux")]
                let stores = crate::shared::StoreWatch::new(&self.case);
                self.watch
                    .with(|books| books.ledger.produce(test, &role, &self.case, &deliveries));
                #[cfg(target_os = "linux")]
                stores.quiet(&format!("the child {role}"));
            }
        }
    }

    fn unread(&self, side: usize) -> usize {
        let source = &self.plan.sources[side];
        let reported = self
            .watch
            .with(|books| books.ledger.deliveries(source).len());
        reported - self.consumed[side]
    }

    fn call(&mut self, side: usize, max: usize) -> usize {
        self.clock += 1_000;
        self.held.set(self.clock);
        let source = self.plan.sources[side].clone();
        let site = format!("the call on {source:?} with max {max}");
        let from = self.consumed[side];
        let taken = max.min(self.unread(side));
        let (expected, new, end) = self.watch.with(|books| {
            books.active = Some(source.clone());
            let ledger = books.ledger.deliveries(&source);
            let consumed = &ledger[from..from + taken];
            let mut seen: BTreeSet<_> = ledger[..from].iter().map(|(_, a)| a.key()).collect();
            let new = consumed
                .iter()
                .map(|(_, arrival)| arrival.key())
                .filter(|key| seen.insert(*key))
                .map(|key| DeliveryId::new(source.clone(), key.clone()))
                .collect::<Vec<_>>();
            let position = |at| Position::new(at).expect("a spool position");
            let mut end = ledger[..from]
                .last()
                .map_or(Position::START, |(at, _)| position(*at));
            let mut acked = if from == 0 {
                position(self.plan.now << 20)
            } else {
                end
            };
            let mut expected = Vec::new();
            for chunk in consumed
                .chunks(COMMIT_BOUND)
                .chain((taken < max).then_some(&[][..]))
            {
                if let Some((at, _)) = chunk.last() {
                    end = position(*at);
                }
                expected.push((Cut::Commit, end, acked, None));
                expected.push((Cut::Ack, end, end, Some(end)));
                acked = end;
            }
            (expected, new, end)
        });
        let outcome = self.kernel.intake(&source, max).expect("intake answers");
        let (cuts, puts) = self.watch.with(|books| {
            books.active = None;
            (
                std::mem::take(&mut books.cuts),
                std::mem::take(&mut books.puts),
            )
        });
        assert_eq!(
            cuts, expected,
            "the cursor and acknowledgement at each chunk boundary of {site}"
        );
        assert_eq!(puts, new.len(), "one blob put per new delivery in {site}");
        let consumed = outcome.stored.len() + outcome.duplicates;
        assert_eq!(consumed, taken, "the deliveries {site} consumes");
        let (stored, _) = cursor(&self.watch.records, &source);
        let acked = self.watch.spool.acked(&source).expect("the spool's acked");
        let found = (outcome.position, stored.position, acked);
        assert_eq!(found, (end, end, end), "the positions after {site}");
        let snapshot = self.watch.view();
        let identities: BTreeMap<EventId, &DeliveryId> = events(&snapshot)
            .map(|event| (event.id, &event.delivery_id))
            .collect();
        let returned: Vec<_> = outcome
            .stored
            .iter()
            .map(|id| identities[id].clone())
            .collect();
        assert_eq!(
            returned, new,
            "the stored ids of {site} name its new deliveries' events in the ledger's order"
        );
        self.consumed[side] = from + taken;
        self.checked[side] = Some(self.clock);
        self.duplicates += outcome.duplicates;
        self.check(&site, &snapshot);
        for side in 0..2 {
            self.probe(side);
        }
        taken
    }

    /// `check` requires a one-to-one correspondence between stored events and distinct deliveries through each
    /// source's stored cursor.
    fn check(&mut self, site: &str, snapshot: &Snapshot) {
        let (mut count, mut repeats) = (0, 0);
        for source in &self.plan.sources {
            let (stored, _) = cursor(&self.watch.records, source);
            let taken = self
                .watch
                .with(|books| books.ledger.through(source, stored.position).to_vec());
            let firsts = firsts(&taken);
            repeats += taken.len() - firsts.len();
            count += firsts.len();
            for arrival in firsts {
                let delivery = DeliveryId::new(source.clone(), arrival.key().clone());
                let found: Vec<&Event> = events(snapshot)
                    .filter(|event| event.delivery_id == delivery)
                    .collect();
                let [event] = found[..] else {
                    panic!("one event of {delivery:?} after {site}: {found:?}");
                };
                let fields = (
                    &event.subjects[..],
                    event.task,
                    event.correlation_id,
                    &event.kind,
                );
                let expected = (
                    arrival.subjects(),
                    arrival.task(),
                    arrival.correlation_id(),
                    arrival.kind(),
                );
                assert_eq!(fields, expected, "the arrival's fields after {site}");
                let made = *self
                    .created
                    .entry((source.clone(), arrival.key().clone()))
                    .or_insert(self.clock);
                assert_eq!(event.created_at, Timestamp::from_millis(made), "{site}");
            }
        }
        let stored = events(snapshot).count();
        assert_eq!(
            stored, count,
            "one event per distinct delivery after {site}"
        );
        assert_eq!(
            self.duplicates, repeats,
            "the summed duplicates after {site}"
        );
        let watch = &self.watch;
        watch.with(|books| {
            payloads(
                snapshot,
                &books.ledger,
                &watch.blobs,
                &watch.compartments,
                site,
            );
            books.oracle.judge(snapshot, site);
        });
    }

    fn probe(&self, side: usize) {
        let source = &self.plan.sources[side];
        let site = format!("the probe of {source:?}");
        let records = &self.watch.records;
        let before = (self.watch.view(), records.now());
        let answer = self
            .kernel
            .intake_health(source)
            .expect("the probe answers");
        let after = (self.watch.view(), records.now());
        let cuts = self.watch.with(|books| books.cuts.len());
        assert_eq!(cuts, 0, "{site} commits nothing");
        assert!(after.1.is_ok(), "{site} reads the store's time");
        assert_eq!(
            (after.0.records(), &after.1),
            (before.0.records(), &before.1),
            "{site} moves no time and no record"
        );
        let pending = self
            .created
            .iter()
            .filter(|(key, _)| key.0 == *source && !self.handled.contains(key));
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
        let (stored, _) = cursor(records, source);
        let evidence = (answer.position, answer.checked_at, &answer.last_failure);
        assert_eq!(
            evidence,
            (stored.position, checked, &None),
            "the cursor's position, last good check and failure in {site}"
        );
        self.watch.with(|books| {
            books.oracle.judge(&before.0, &site);
            books.oracle.probe(&after.0, source, &answer, &site);
        });
    }

    /// With `spare`, the first pending event of each source in scan order stays pending.
    fn handle(&mut self, spare: bool) {
        let records = &self.watch.records;
        let rows = records
            .scan(RecordKind::Event)
            .expect("a scan of the events");
        let mut spared = BTreeSet::new();
        let mut fixture = Transaction::new();
        for row in rows {
            let version = row.version();
            let Record::Event(mut event) = row.into_record() else {
                panic!("a scan of events holds events");
            };
            let source = event.delivery_id.source().clone();
            let pending = event.status == EventStatus::Pending;
            if !pending || (spare && spared.insert(source.clone())) {
                continue;
            }
            self.handled
                .insert((source, event.delivery_id.key().clone()));
            let puts = if event.correlation_id.is_some() { 3 } else { 1 };
            if fixture.puts().len() + puts > TRANSACTION_BOUND {
                records.commit(fixture).expect("the fixture commit");
                fixture = Transaction::new();
            }
            if let Some(correlation) = event.correlation_id {
                let id = event.task.expect("the correlated arrival's task");
                let (scope, compartment, at) = (event.scope, event.compartment, event.created_at);
                let task = Task::new(id, Serves::Goal, scope, compartment, at);
                let mut wait = Wait::new(
                    correlation,
                    id,
                    Trigger::CompletionEvent,
                    Timestamp::from_millis(self.clock + HOUR),
                    CancelRule::WithTask,
                    scope,
                    compartment,
                    at,
                );
                wait.state = WaitState::Completed;
                fixture = fixture
                    .put(Record::Task(task), Expect::Absent)
                    .put(Record::Wait(wait), Expect::Absent);
            }
            event.status = EventStatus::Handled;
            fixture = fixture.put(Record::Event(event), Expect::Version(version));
        }
        if !fixture.puts().is_empty() {
            records.commit(fixture).expect("the fixture commit");
        }
    }
}

fn role(role: &str) -> (usize, usize) {
    let words: Vec<&str> = role.split(' ').collect();
    let ["produce", wave, side] = words[..] else {
        panic!("a producer's role: {role}");
    };
    let index = |word: &str, bound: usize| -> usize {
        let index = word.parse().expect("an index in the role");
        assert!(index < bound, "an index below {bound} in the role {role}");
        index
    };
    (index(wave, 3), index(side, 2))
}

pub fn run(test: &str) {
    let seed = kill::seed();
    let plan = Plan::draw(seed);
    if let Some(role) = kill::role() {
        let (wave, side) = self::role(&role);
        producer(&kill::dir(), &plan.deliveries(wave, side));
    }
    if cfg!(not(target_os = "linux")) {
        crate::shared::unwatched(test);
    }
    let case = Case::new("burst");
    let now = Timestamp::from_millis(plan.now);
    let spool = Arc::new(IntakeSpool::create(&case.spool, now).expect("the spool is made"));
    let host = tod_store_sqlite::system_clock().as_millis();
    let held = Held::new(host - HOUR);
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
    let (records, blobs) = case.stores(&held);
    let (records, blobs) = (Arc::new(records), Arc::new(blobs));
    let compartments =
        [0, 1].map(|side| register(&*records, &plan.sources[side], plan.scopes[side]));
    let reader = FsBlobStore::open(&case.root.join(BLOBS)).expect("a second blob store handle");
    let watch = Arc::new(Watch {
        records: Arc::clone(&records),
        spool: Arc::clone(&spool),
        blobs: reader,
        compartments: plan.sources.iter().cloned().zip(compartments).collect(),
        books: Mutex::new(Books {
            ledger: first_wave,
            ..Books::default()
        }),
    });
    let seen = Arc::clone(&watch);
    let seam = Seam::new(Box::new(move |cut, ordinal, ok, through| {
        if matches!(cut, Cut::Put | Cut::Commit | Cut::Ack) {
            seen.cut(cut, ordinal, ok, through);
        }
    }));
    let ports = seam::ports(&seam, records, blobs, spool, entropy(seed, 0));
    let mut burst = Burst {
        kernel: Kernel::new(ports, worker(seed)),
        plan,
        case,
        watch,
        held,
        clock: host - HOUR,
        consumed: [0; 2],
        duplicates: 0,
        created: BTreeMap::new(),
        handled: BTreeSet::new(),
        checked: [None; 2],
    };
    let first = burst.plan.first;
    let taken = burst.call(0, first);
    assert_eq!(taken, first, "the call with max below 30 takes its window");
    let early = burst.plan.waves[0][1].len();
    let taken = burst.call(1, COMMIT_BOUND);
    assert_eq!(
        taken, early,
        "the call at 30 takes the second source's first wave"
    );
    burst.handle(false);
    for side in 0..2 {
        burst.probe(side);
    }
    burst.produce(test, 1);
    let third = burst.plan.third;
    let unread = burst.unread(0);
    assert!(
        unread > third && third > COMMIT_BOUND,
        "the first source holds more than {third} deliveries, and {third} stands above 30"
    );
    let taken = burst.call(0, third);
    assert_eq!(taken, third, "the call with max above 30 consumes {third}");
    burst.call(0, LARGE);
    burst.call(1, LARGE);
    assert_eq!(
        burst.call(1, LARGE),
        0,
        "an empty intake refreshes the check"
    );
    burst.handle(true);
    for side in 0..2 {
        let source = &burst.plan.sources[side];
        let left = burst.created.keys().filter(|key| key.0 == *source);
        let left = left.filter(|key| !burst.handled.contains(key)).count();
        assert_eq!(left, 1, "one event of {source:?} stays pending");
        burst.probe(side);
    }
    burst.produce(test, 2);
    let stored = burst.created.len();
    let taken = burst.call(0, LARGE);
    let alone = (taken, burst.created.len() - stored);
    assert_eq!(alone, (2, 0), "a read of two repeats stores no event");
    let taken = burst.call(1, LARGE);
    assert_eq!(taken, 1, "the last call takes the largest arrival in");
    let repeats = burst.plan.repeats;
    assert_eq!(
        burst.duplicates, repeats,
        "every repeat was taken in as a duplicate"
    );
    burst.handle(false);
    for side in 0..2 {
        burst.probe(side);
    }
    let last = burst.watch.view();
    let handled = i3_a(&last);
    assert!(
        handled.premise_count("i3_a") > 0,
        "a correlated event was handled"
    );
    assert!(
        handled.is_clean(),
        "handled events have settled waits: {:?}",
        handled.violations
    );
    burst.watch.with(|books| {
        books.oracle.end(&last, "the case's end");
        books.oracle.close(&["i1_a", "i1_b", "end_intake", "i5_e"]);
    });
    let Burst {
        case,
        kernel,
        watch,
        ..
    } = burst;
    drop((kernel, seam, watch));
    case.remove(&compartments);
}
