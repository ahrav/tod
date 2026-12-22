use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use connector_wire::clocked::Clocked;
use connector_wire::connector::SourceConnector;
use connector_wire::source::{Mode, Source};
use connector_wire::wire::Remote;
use connector_wire::world::{Told, World, asked, at};
use tod_core::ports::connector::{Connector, Cover, Freshness};
use tod_core::ports::record_store::{InMemoryRecordStore, RecordStore};
use tod_core::retention::Retention;
use tod_core::verbs::Lease;
use tod_kernel::{Kernel, KernelError, Reuse};
use tod_store_sqlite::SqliteStore;

const API: &str = "deploys/api";
const SPAN: Option<(u64, u64)> = Some((100, 200));

fn wall() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as u64)
}

/// Setting `CONNECTOR_WIRE_LEASE_CHECK` selects test expectations for a lease recheck after the connector call
/// returns.
fn checked() -> bool {
    std::env::var_os("CONNECTOR_WIRE_LEASE_CHECK").is_some()
}

/// Setting `CONNECTOR_WIRE_MEMORY` makes `Bench::new` use `InMemoryRecordStore` even when `sqlite` is true.
fn on_disk() -> bool {
    std::env::var_os("CONNECTOR_WIRE_MEMORY").is_none()
}

struct Bench {
    world: World,
    remote: Arc<Remote>,
    clocked: Arc<Clocked>,
    other: Kernel,
    skew: Arc<AtomicU64>,
    memory: Option<Arc<InMemoryRecordStore>>,
    ticking: Arc<AtomicBool>,
    child: Child,
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.ticking.store(false, Ordering::SeqCst);
        self.remote.stop();
        let _ = self.child.wait();
    }
}

fn ticked(memory: &InMemoryRecordStore, on: &AtomicBool) {
    let mut last = Instant::now();
    while on.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(1));
        let millis = last.elapsed().as_millis() as u64;
        memory.advance(millis);
        last += Duration::from_millis(millis);
    }
}

impl Bench {
    fn new(name: &str, class: Retention, wait: Option<Duration>, sqlite: bool) -> Self {
        Self::made(name, class, wait, sqlite && on_disk(), false)
    }

    fn made(
        name: &str,
        class: Retention,
        wait: Option<Duration>,
        sqlite: bool,
        at_once: bool,
    ) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("s-{name}-{}", wall()));
        std::fs::create_dir_all(&dir).expect("the play's directory");
        let socket = dir.join("s.sock");
        let child = Command::new(env!("CARGO_BIN_EXE_source"))
            .arg(&socket)
            .spawn()
            .expect("the source process starts");
        let remote = Arc::new(Remote::new(socket, wait));
        let began = Instant::now();
        while !remote.up() {
            assert!(
                began.elapsed() < Duration::from_secs(5),
                "the source serves"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let skew = Arc::new(AtomicU64::new(0));
        let moved = skew.clone();
        let clock = move || at(wall() + moved.load(Ordering::SeqCst));
        let memory = (!sqlite).then(|| Arc::new(InMemoryRecordStore::new()));
        let ticking = Arc::new(AtomicBool::new(true));
        let store = match memory.clone() {
            Some(memory) => {
                let (ticks, on) = (memory.clone(), ticking.clone());
                std::thread::spawn(move || ticked(&ticks, &on));
                memory as Arc<dyn RecordStore>
            }
            None => {
                let store = SqliteStore::create(&dir.join("store"), Arc::new(clock));
                Arc::new(store.expect("the directory takes a store")) as Arc<dyn RecordStore>
            }
        };
        let store = Some(store);
        let observed = Arc::new(AtomicU64::new(400_000));
        let connector = SourceConnector::new(remote.clone(), observed.clone(), None);
        let connector = if at_once {
            connector.reading_at_once()
        } else {
            connector
        };
        let source = Arc::new(Source::default());
        let clocked = Arc::new(Clocked::new(Arc::new(connector)));
        let world = World::around(store, source, observed, clocked.clone(), class);
        for (time, body) in [(100, "a;"), (150, "b;"), (250, "c;")] {
            remote.write(API, time, body.as_bytes());
        }
        let other = world.second();
        Self {
            world,
            remote,
            clocked,
            other,
            skew,
            memory,
            ticking,
            child,
        }
    }

    fn left(&self) -> u64 {
        let now = self.world.store.now().expect("the store reads its clock");
        let expires = self.world.lease.expires_at.as_millis();
        expires.saturating_sub(now.as_millis())
    }

    fn step(&self, millis: u64) {
        self.skew.fetch_add(millis, Ordering::SeqCst);
        if let Some(memory) = &self.memory {
            memory.advance(millis);
        }
    }

    fn ask(&self, resource: &str, window: Option<(u64, u64)>) -> Result<Told, KernelError> {
        self.world.ask(asked(resource, window), 0, Reuse::Shared)
    }

    fn next(&self, lease: &Lease, window: Option<(u64, u64)>) -> String {
        let before = self.remote.queries();
        let read = asked(API, window);
        let told = self
            .world
            .ask_as(&self.other, lease, read, 0, Reuse::Shared);
        let queries = self.remote.queries() - before;
        format!("{queries} queries, {}", outcome(&told))
    }

    fn puts(&self) -> (usize, usize, usize) {
        let puts = self.world.blobs.puts();
        let count = |head: &str, body: &str| {
            let held = |put: &&Vec<u8>| {
                put.starts_with(head.as_bytes()) && String::from_utf8_lossy(put).contains(body)
            };
            puts.iter().filter(held).count()
        };
        let kept = "tod kept read v1";
        (
            count(kept, ""),
            count(kept, "a;"),
            count("tod reuse v1", ""),
        )
    }
}

fn outcome(told: &Result<Told, KernelError>) -> String {
    match told {
        Ok(told) => format!(
            "ok {} || {}",
            told.readings.join(" ; "),
            told.statement.join(" | ")
        ),
        Err(error) => format!("err {error:?}"),
    }
}

#[test]
fn a_source_slower_than_the_lease_with_no_seeker_and_with_a_bounded_wait() {
    let bench = Bench::new("slow", Retention::Durable, None, true);
    bench.remote.delay(400);
    bench.step(bench.left().saturating_sub(150));
    let began = Instant::now();
    let first = outcome(&bench.ask(API, SPAN));
    let (millis, left) = (began.elapsed().as_millis(), bench.left());
    eprintln!("slow, no seeker: {first} in {millis} ms, lease left {left} ms");
    assert!(first.starts_with("ok answered Whole(Unstated)"), "{first}");
    assert!(first.contains("kept=n1"), "{first}");
    assert_eq!((left, bench.remote.queries()), (0, 1));
    let again = outcome(&bench.ask(API, SPAN));
    let renewed = bench.world.kernel.renew(&bench.world.lease).is_ok();
    eprintln!("slow, no seeker, again: {again}; a renewal behind the term {renewed}");
    assert!(again.contains("reused telemetry n1 100 200"), "{again}");

    let bench = Bench::new(
        "bound",
        Retention::Durable,
        Some(Duration::from_millis(100)),
        true,
    );
    bench.remote.delay(400);
    let began = Instant::now();
    let cut = outcome(&bench.ask(API, SPAN));
    let (millis, own) = (began.elapsed().as_millis(), bench.clocked.taken());
    eprintln!(
        "slow, wait bounded at 100 ms: {cut}; the connector's read {own} us, the question {millis} ms"
    );
    assert!(cut.contains("unchecked telemetry unavailable"), "{cut}");
    assert!((100_000..300_000).contains(&own), "{own}");
    bench.remote.delay(0);
    let later = outcome(&bench.ask(API, SPAN));
    eprintln!("slow, wait bounded, later: {later}");
    assert!(later.contains("read telemetry n1 100 200"), "{later}");
}

#[test]
fn a_source_slower_than_the_lease_with_a_seeker_at_the_term() {
    let bench = Bench::new("seek", Retention::Durable, None, true);
    bench.remote.delay(400);
    bench.step(bench.left().saturating_sub(150));
    let task = bench.world.lease.task;
    let (first, lease) = std::thread::scope(|scope| {
        let seeker = scope.spawn(|| {
            let began = Instant::now();
            loop {
                if let Ok(lease) = bench.other.claim(task) {
                    return (lease, began.elapsed().as_millis());
                }
                assert!(began.elapsed() < Duration::from_secs(5), "the claim lands");
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let began = Instant::now();
        let first = outcome(&bench.ask(API, SPAN));
        let millis = began.elapsed().as_millis();
        let (lease, claimed) = seeker.join().expect("the seeker ends");
        eprintln!("seeker: the claim at {claimed} ms; the first holder: {first} in {millis} ms");
        (first, lease)
    });
    assert_eq!(first, "err LeaseLost");
    let puts = bench.puts();
    eprintln!(
        "seeker: blobs put by the first holder (kept forms, with content, statements): {puts:?}"
    );
    bench.world.clock.store(400_500, Ordering::SeqCst);
    let next = bench.next(&lease, SPAN);
    let puts = bench.puts();
    eprintln!("seeker: the next holder: {next}; blobs put in all: {puts:?}");
    assert!(next.starts_with("1 queries, ok answered"), "{next}");
    assert!(next.contains("read telemetry n1 100 200"), "{next}");
    assert_eq!(bench.remote.queries(), 2);
}

fn cancelled(name: &str, mode: Mode, alone: bool) -> (String, (usize, usize, usize)) {
    let bench = Bench::new(name, Retention::Durable, None, true);
    bench.remote.set(mode);
    bench.remote.hold();
    let task = bench.world.lease.task;
    let first = std::thread::scope(|scope| {
        let asked = || {
            if alone {
                let read = bench.world.read(&asked(API, SPAN));
                read.map_or_else(
                    |error| format!("err {error:?}"),
                    |told| format!("ok {told}"),
                )
            } else {
                outcome(&bench.ask(API, SPAN))
            }
        };
        let first = scope.spawn(asked);
        let began = Instant::now();
        while bench.remote.waiting() == 0 {
            assert!(
                began.elapsed() < Duration::from_secs(5),
                "the query arrives"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        let cancel = bench.other.cancel_task(task);
        cancel.expect("the task is cancelled");
        bench.remote.release();
        first.join().expect("the first holder returns")
    });
    let puts = bench.puts();
    eprintln!("cancelled {name}: the holder: {first}; blobs {puts:?}");
    (first, puts)
}

#[test]
fn a_cancel_inside_a_call() {
    let (kept, puts) = cancelled("c-kept", Mode::Up, false);
    let (part, wrote) = cancelled("c-part", Mode::Cut, false);
    let (read, none) = cancelled("c-read", Mode::Cut, true);
    if checked() {
        for (told, puts) in [(kept, puts), (part, wrote), (read, none)] {
            assert_eq!((told.as_str(), puts), ("err TaskCancelled", (0, 0, 0)));
        }
        return;
    }
    assert_eq!((kept.as_str(), puts), ("err LeaseLost", (1, 1, 0)));
    assert!(part.starts_with("ok answered Part(Unstated)"), "{part}");
    assert_eq!(wrote, (0, 0, 1));
    assert!(read.starts_with("ok answered Part(Unstated)"), "{read}");
    assert_eq!(none, (0, 0, 0));
}

fn taken(name: &str, class: Retention, mode: Mode) -> (String, String, (usize, usize, usize)) {
    let bench = Bench::new(name, class, None, true);
    bench.remote.set(mode);
    bench.remote.hold();
    let task = bench.world.lease.task;
    let (first, lease, puts) = std::thread::scope(|scope| {
        let first = scope.spawn(|| outcome(&bench.ask(API, SPAN)));
        let began = Instant::now();
        while bench.remote.waiting() == 0 {
            assert!(
                began.elapsed() < Duration::from_secs(5),
                "the query arrives"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        bench.step(bench.left() + 1);
        let lease = bench.other.claim(task).expect("a claim behind the term");
        bench.remote.release();
        let first = first.join().expect("the first holder returns");
        (first, lease, bench.puts())
    });
    bench.remote.set(Mode::Up);
    bench.world.clock.store(400_500, Ordering::SeqCst);
    let next = bench.next(&lease, SPAN);
    eprintln!("taken {name}: first holder: {first}");
    eprintln!(
        "taken {name}: blobs put by the first holder (kept forms, with content, statements): {puts:?}"
    );
    eprintln!("taken {name}: next holder: {next}");
    (first, next, puts)
}

#[test]
fn a_taking_inside_a_call_whose_answer_is_kept_ends_the_question_lease_lost() {
    let (first, next, puts) = taken("kept", Retention::Durable, Mode::Up);
    assert_eq!(first, "err LeaseLost");
    let (answer, notice) = if checked() {
        ((0, 0, 0), (0, 0, 0))
    } else {
        ((1, 1, 0), (1, 0, 0))
    };
    assert_eq!(puts, answer, "the blob stands ahead of a refused commit");
    assert!(next.starts_with("1 queries, ok answered"), "{next}");
    let (first, _, puts) = taken("notice", Retention::ReferenceOnly, Mode::Up);
    assert_eq!((first.as_str(), puts), ("err LeaseLost", notice));
}

#[test]
fn a_taking_inside_a_call_whose_answer_is_not_kept_returns_the_answer() {
    let cells = [
        (
            "part",
            Retention::Durable,
            Mode::Cut,
            "unchecked telemetry part",
        ),
        (
            "stale",
            Retention::Durable,
            Mode::Lagging,
            "unchecked telemetry stale",
        ),
        (
            "denied",
            Retention::Durable,
            Mode::Refuses,
            "unchecked telemetry denied",
        ),
        (
            "down",
            Retention::Durable,
            Mode::Down,
            "unchecked telemetry unavailable",
        ),
        (
            "passing",
            Retention::Transient,
            Mode::Up,
            "unchecked telemetry withheld",
        ),
    ];
    for (name, class, mode, word) in cells {
        let (first, next, puts) = taken(name, class, mode);
        assert!(next.starts_with("1 queries, ok"), "{name}: {next}");
        if checked() {
            assert_eq!(
                (first.as_str(), puts),
                ("err LeaseLost", (0, 0, 0)),
                "{name}"
            );
            continue;
        }
        assert!(first.starts_with("ok "), "{name}: {first}");
        assert!(first.contains(word), "{name}: {first}");
        assert_eq!(puts, (0, 0, 1), "{name}: the statement is written");
    }
}

fn at_once(
    name: &str,
    (sqlite, gate): (bool, bool),
    windows: [Option<(u64, u64)>; 2],
    plays: usize,
) -> [usize; 4] {
    let bench = Bench::made(name, Retention::Durable, None, sqlite, gate);
    let mut tally = [0; 4];
    for play in 0..plays {
        let resource = format!("deploys/r{play}");
        for (time, body) in [(100, "a;"), (150, "b;"), (250, "c;")] {
            bench.remote.write(&resource, time, body.as_bytes());
        }
        let (before, barrier) = (bench.remote.queries(), Barrier::new(2));
        if gate {
            bench.remote.hold();
        }
        let told = std::thread::scope(|scope| {
            let ask = |window| {
                let (bench, barrier, resource) = (&bench, &barrier, &resource);
                scope.spawn(move || {
                    barrier.wait();
                    outcome(&bench.ask(resource, window))
                })
            };
            let asks = windows.map(ask);
            let began = Instant::now();
            while gate && bench.remote.waiting() < 2 {
                assert!(
                    began.elapsed() < Duration::from_secs(5),
                    "both queries arrive"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            bench.remote.release();
            asks.map(|ask| ask.join().expect("a question returns"))
        });
        let queries = bench.remote.queries() - before;
        let later = outcome(&bench.ask(&resource, SPAN));
        let refused = told.iter().filter(|told| told.starts_with("err")).count();
        let contended = told.iter().filter(|told| *told == "err Contended").count();
        assert_eq!(refused, contended, "{told:?}");
        let kept = told.iter().filter(|told| told.contains("kept=n")).count();
        let place = match (contended, kept) {
            (0, 2) => 0,
            (0, 1) => 1,
            (1, 1) => 2,
            _ => 3,
        };
        tally[place] += 1;
        if play < 2 || place == 3 || (place == 2 && tally[2] < 3) {
            eprintln!("at once {name} {play}: {queries} queries; {told:?}; later: {later}");
        }
        assert_eq!(queries, 2, "each question at once calls the source");
    }
    eprintln!(
        "at once {name}: {plays} plays; both answered and two notes kept {}; both answered and one note kept \
         {}; one question Contended {}; other {}",
        tally[0], tally[1], tally[2], tally[3]
    );
    tally
}

#[test]
fn two_questions_at_once_on_one_resource() {
    let halves = [Some((100, 150)), Some((150, 200))];
    let tallies = [
        at_once("same", (true, false), [SPAN, SPAN], 40),
        at_once("halves", (true, false), halves, 40),
        at_once("memory", (false, false), [SPAN, SPAN], 40),
        at_once("gate", (true, true), [SPAN, SPAN], 40),
        at_once("gate-halves", (true, true), halves, 40),
        at_once("gate-memory", (false, true), [SPAN, SPAN], 40),
    ];
    for tally in tallies {
        assert_eq!(tally[3], 0);
        assert_eq!(tally.iter().sum::<usize>(), 40);
    }
}

fn spread(mut micros: Vec<u128>) -> String {
    micros.sort_unstable();
    let (first, last) = (micros[0], micros[micros.len() - 1]);
    format!("{first} to {last} us, median {}", micros[micros.len() / 2])
}

#[test]
fn the_adapter_s_wait_ends_at_the_reply_or_at_a_timer_of_its_own() {
    let bound = Duration::from_millis(100);
    for (word, own) in [("socket", false), ("timer", true)] {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("w-{word}-{}", wall()));
        std::fs::create_dir_all(&dir).expect("the play's directory");
        let socket = dir.join("s.sock");
        let mut child = Command::new(env!("CARGO_BIN_EXE_source"))
            .arg(&socket)
            .spawn()
            .expect("the source process starts");
        let control = Remote::new(socket.clone(), None);
        let began = Instant::now();
        while !control.up() {
            assert!(
                began.elapsed() < Duration::from_secs(5),
                "the source serves"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let remote = if own {
            Remote::with_a_timer(socket, bound)
        } else {
            Remote::new(socket, Some(bound))
        };
        let clock = Arc::new(AtomicU64::new(400_000));
        let connector = SourceConnector::new(Arc::new(remote), clock, None);
        control.write(API, 100, b"a;");
        let timed = |cover: Cover| {
            let began = Instant::now();
            let answer = connector.read(&asked(API, None));
            let micros = began.elapsed().as_micros();
            assert_eq!(answer.cover(), cover);
            micros
        };
        let whole = Cover::Whole(Freshness::Unstated);
        let quiet: Vec<u128> = (0..500).map(|_| timed(whole)).collect();
        control.hold();
        let held: Vec<u128> = (0..20).map(|_| timed(Cover::Unavailable)).collect();
        control.release();
        let later = timed(whole);
        eprintln!(
            "own wait {word}: 500 quiet reads {}; 20 held reads {}; the read behind the release {later} us",
            spread(quiet),
            spread(held.clone())
        );
        let limit = if own { 105_000 } else { 300_000 };
        assert!(
            held.iter().all(|micros| (100_000..limit).contains(micros)),
            "{held:?}"
        );
        control.stop();
        let _ = child.wait();
    }
}
