//! The tests measure elapsed time and count source calls as a question reads missing parts in sequence during an
//! outage. With `CONNECTOR_WIRE_STOPS` set, the tests expect the kernel to return from the question at the first
//! `Unavailable` part.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use connector_wire::bounded::{Bounded, Form};
use connector_wire::connector::SourceConnector;
use connector_wire::source::{Asks, Mode, Query, Reply, Source};
use connector_wire::world::{Told, World, asked, at};
use tod_core::ports::record_store::RecordStore;
use tod_core::retention::Retention;
use tod_kernel::{KernelError, Reuse};
use tod_store_sqlite::SqliteStore;

const BOUND: u64 = 50;
const PARTS: [usize; 4] = [1, 2, 4, 9];
const STORES: [(&str, bool); 2] = [("memory", false), ("sqlite", true)];

fn wall() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as u64)
}

fn stops() -> bool {
    std::env::var_os("CONNECTOR_WIRE_STOPS").is_some()
}

#[derive(Default)]
struct Gated {
    source: Source,
    held: Mutex<bool>,
    freed: Condvar,
    sent: AtomicU64,
}

impl Gated {
    fn hold(&self, on: bool) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = on;
        self.freed.notify_all();
    }
}

impl Asks for Gated {
    fn ask(&self, query: &Query) -> Reply {
        self.sent.fetch_add(1, Ordering::SeqCst);
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        while *held {
            let waited = self.freed.wait(held);
            held = waited.unwrap_or_else(PoisonError::into_inner);
        }
        drop(held);
        self.source.ask(query)
    }
}

struct Desk {
    world: World,
    gated: Arc<Gated>,
    bounded: Arc<Bounded>,
}

fn desk(name: &str, sqlite: bool, form: Form) -> Desk {
    let store = sqlite.then(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("stops-{name}-{}", wall()));
        std::fs::create_dir_all(&dir).expect("the play's directory");
        let store = SqliteStore::create(&dir.join("store"), Arc::new(|| at(wall())));
        Arc::new(store.expect("the directory takes a store")) as Arc<dyn RecordStore>
    });
    let (gated, clock) = (
        Arc::new(Gated::default()),
        Arc::new(AtomicU64::new(400_000)),
    );
    let connector = SourceConnector::new(gated.clone(), clock.clone(), None).reading_at_once();
    let reads = clock.clone();
    let observes = Arc::new(move || reads.load(Ordering::SeqCst));
    let bound = Duration::from_millis(BOUND);
    let bounded = Bounded::new(Arc::new(connector), Arc::new(wall), observes, bound, form);
    let bounded = Arc::new(bounded);
    let unused = Arc::new(Source::default());
    let world = World::around(store, unused, clock, bounded.clone(), Retention::Durable);
    Desk {
        world,
        gated,
        bounded,
    }
}

fn question(parts: usize) -> Option<(u64, u64)> {
    Some((0, 200 * (parts as u64 - 1) + 100))
}

impl Desk {
    fn ask(&self, name: &str, window: Option<(u64, u64)>) -> Result<Told, KernelError> {
        self.world.ask(asked(name, window), 0, Reuse::Shared)
    }

    /// `lay` keeps alternating 100 ms windows so `question(parts)` spans exactly `parts` gaps of 100 ms each.
    fn lay(&self, name: &str, parts: usize) {
        for row in 0..18_u64 {
            let body = format!("r{row};").into_bytes();
            self.gated.source.write(name, 50 + 100 * row, body);
        }
        for kept in 0..parts as u64 - 1 {
            let window = Some((100 + 200 * kept, 200 + 200 * kept));
            let told = self.ask(name, window).expect("the source is up");
            assert!(told.readings[0].contains("kept=n"), "{told:?}");
        }
    }

    fn settled(&self) {
        let began = Instant::now();
        while self.bounded.threads().1 > 0 {
            assert!(
                began.elapsed() < Duration::from_secs(10),
                "every inner read returns"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn timed(&self, name: &str, parts: usize) -> (Counted, u128, u64, usize) {
        let sent = self.gated.sent.load(Ordering::SeqCst);
        let answered = self.gated.source.queries().len();
        let began = Instant::now();
        let told = self.ask(name, question(parts));
        let micros = began.elapsed().as_micros();
        let told = told.expect("the question answers");
        let sent = self.gated.sent.load(Ordering::SeqCst) - sent;
        let answered = self.gated.source.queries().len() - answered;
        (Counted::of(&told), micros, sent, answered)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Counted {
    reused: usize,
    read: usize,
    kept: usize,
    unchecked: usize,
    readings: usize,
    text: String,
}

impl Counted {
    fn of(told: &Told) -> Self {
        let lines = |word: &str| {
            let starts = |line: &&String| line.starts_with(word);
            told.statement.iter().filter(starts).count()
        };
        let kept = |line: &&String| line.starts_with("read ") && !line.contains(" - ");
        Self {
            reused: lines("reused "),
            read: lines("read "),
            kept: told.statement.iter().filter(kept).count(),
            unchecked: lines("unchecked telemetry unavailable"),
            readings: told.readings.len(),
            text: format!(
                "{} || {}",
                told.readings.join(" ; "),
                told.statement.join(" | ")
            ),
        }
    }

    fn row(&self) -> String {
        format!(
            "reused {} read {} kept {} unchecked {} readings {}",
            self.reused, self.read, self.kept, self.unchecked, self.readings
        )
    }
}

#[test]
fn behind_a_held_source_a_question_waits_one_bound_a_missing_part() {
    for (store, sqlite) in STORES {
        for (word, form) in [("turn", Form::InTurn), ("thread", Form::AThreadARead)] {
            for parts in PARTS {
                let desk = desk(&format!("held-{store}-{word}-{parts}"), sqlite, form);
                desk.lay("deploys/held", parts);
                desk.gated.hold(true);
                let (told, micros, sent, _) = desk.timed("deploys/held", parts);
                desk.gated.hold(false);
                desk.settled();
                eprintln!(
                    "stops held {store} {word} parts {parts}: {micros} us, {sent} queries sent, {}",
                    told.row()
                );
                let reads = if stops() { 1 } else { parts };
                assert_eq!((told.reused, told.read), (parts - 1, reads), "{told:?}");
                assert_eq!((told.kept, told.unchecked), (0, reads), "{told:?}");
                let bounds = reads as u128 * u128::from(BOUND) * 1_000;
                assert!(micros + 2_000 >= bounds, "{micros}");
                let past = desk.bounded.past();
                eprintln!("stops held {store} {word} parts {parts}: past the bound {past:?} us");
                assert_eq!(past.len(), reads, "each read ends at its bound");
                assert!(past.iter().all(|micros| *micros < 25_000), "{past:?}");
                let queries = if form == Form::InTurn {
                    1
                } else {
                    reads as u64
                };
                assert_eq!(sent, queries, "{told:?}");
            }
        }
    }
}

#[test]
fn behind_a_source_that_is_gone_a_question_sends_one_query_a_missing_part() {
    for (store, sqlite) in STORES {
        for parts in PARTS {
            let desk = desk(&format!("gone-{store}-{parts}"), sqlite, Form::InTurn);
            desk.lay("deploys/gone", parts);
            desk.gated.source.set(Mode::Down);
            let (told, micros, sent, answered) = desk.timed("deploys/gone", parts);
            eprintln!(
                "stops gone {store} parts {parts}: {micros} us, {sent} queries sent, {}",
                told.row()
            );
            let reads = if stops() { 1 } else { parts };
            assert_eq!((told.reused, told.read), (parts - 1, reads), "{told:?}");
            assert_eq!((told.kept, told.unchecked), (0, reads), "{told:?}");
            assert_eq!((sent, answered), (reads as u64, reads), "{told:?}");
            desk.gated.source.set(Mode::Up);
            let (again, _, sent, _) = desk.timed("deploys/gone", parts);
            eprintln!(
                "stops gone {store} parts {parts}, the source up again: {sent} queries sent, {}",
                again.row()
            );
            assert_eq!((again.read, again.unchecked), (parts, 0), "{again:?}");
            assert_eq!(sent, parts as u64, "{again:?}");
        }
    }
}

#[test]
fn over_a_source_that_is_up_a_question_reads_every_missing_part() {
    for (store, sqlite) in STORES {
        for parts in PARTS {
            let desk = desk(&format!("up-{store}-{parts}"), sqlite, Form::InTurn);
            desk.lay("deploys/up", parts);
            let (told, _, sent, _) = desk.timed("deploys/up", parts);
            eprintln!("stops up {store} parts {parts}: {}", told.text);
            assert_eq!((told.reused, told.read), (parts - 1, parts), "{told:?}");
            assert_eq!((told.unchecked, sent), (0, parts as u64), "{told:?}");
            assert_eq!(told.readings, 2 * parts - 1, "{told:?}");
            let (again, _, sent, _) = desk.timed("deploys/up", parts);
            eprintln!("stops up {store} parts {parts}, again: {}", again.text);
            assert_eq!(again.unchecked, 0, "{again:?}");
            let free = 2 * parts - 1 <= 8;
            assert_eq!(sent, if free { 0 } else { parts as u64 }, "{again:?}");
        }
    }
}

#[test]
fn an_outage_that_ends_inside_a_question_of_four_missing_parts() {
    for (store, sqlite) in STORES {
        let desk = desk(&format!("ends-{store}"), sqlite, Form::InTurn);
        desk.lay("deploys/ends", 4);
        desk.gated.hold(true);
        let gate = desk.gated.clone();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(BOUND + 25));
            gate.hold(false);
        });
        let (told, micros, sent, _) = desk.timed("deploys/ends", 4);
        release.join().expect("the release runs");
        desk.settled();
        eprintln!(
            "stops ends {store}: {micros} us, {sent} queries sent, {}",
            told.row()
        );
        let (again, _, queries, _) = desk.timed("deploys/ends", 4);
        eprintln!(
            "stops ends {store}, the next question: {queries} queries sent, {}",
            again.row()
        );
        assert_eq!((told.reused, told.unchecked), (3, 1), "{told:?}");
        if stops() {
            assert_eq!((told.read, told.kept, sent), (1, 0, 1), "{told:?}");
            assert_eq!((again.read, queries), (4, 4), "{again:?}");
        } else {
            assert_eq!((told.read, told.kept, sent), (4, 3, 4), "{told:?}");
            assert_eq!((again.read, queries), (1, 1), "{again:?}");
        }
        assert_eq!(again.unchecked, 0, "{again:?}");
    }
}
