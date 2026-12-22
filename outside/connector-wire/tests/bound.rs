//! These tests exercise kernel reads and questions through `Bounded`; `SourceConnector` reaches the source process
//! over a Unix socket.

use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use connector_wire::bounded::{Bounded, Form, Slip};
use connector_wire::connector::SourceConnector;
use connector_wire::flaw::Flaw;
use connector_wire::rows::{Lay, further};
use connector_wire::source::{Asks, Mode, Query, Reply, Source};
use connector_wire::wire::Remote;
use connector_wire::world::{Told, World, asked, at};
use tod_core::ports::connector::{Connector, Cover, Fault, Freshness, Read, Stage, conformance};
use tod_core::ports::record_store::RecordStore;
use tod_core::records::{Locator, Timestamp};
use tod_core::retention::{Content, Retention};
use tod_kernel::{KernelError, Reuse};
use tod_store_sqlite::SqliteStore;

const API: &str = "deploys/api";
const WEB: &str = "deploys/web";
const SPAN: Option<(u64, u64)> = Some((100, 200));
const BOUND: u64 = 50;
const AT_THE_BOUND: &str = "ok answered Unavailable window=none observed=400000 revision=none kept=- bytes=- \
                            || read telemetry - 100 200 | unchecked telemetry unavailable";

fn wall() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as u64)
}

struct Bench {
    world: World,
    remote: Arc<Remote>,
    bounded: Arc<Bounded>,
    child: Child,
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.remote.stop();
        let _ = self.child.wait();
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

impl Bench {
    fn new(name: &str, bound: u64, form: Form, slip: Option<Slip>, at_once: bool) -> Self {
        Self::made(name, bound, form, (slip, usize::MAX), at_once)
    }

    fn made(
        name: &str,
        bound: u64,
        form: Form,
        (slip, cap): (Option<Slip>, usize),
        at_once: bool,
    ) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("b-{name}-{}", wall()));
        std::fs::create_dir_all(&dir).expect("the play's directory");
        let socket = dir.join("s.sock");
        let child = Command::new(env!("CARGO_BIN_EXE_source"))
            .arg(&socket)
            .spawn()
            .expect("the source process starts");
        let remote = Arc::new(Remote::new(socket, None));
        let began = Instant::now();
        while !remote.up() {
            let waited = began.elapsed() < Duration::from_secs(5);
            assert!(waited, "the source serves");
            std::thread::sleep(Duration::from_millis(5));
        }
        let store = SqliteStore::create(&dir.join("store"), Arc::new(|| at(wall())));
        let store = Arc::new(store.expect("the directory takes a store")) as Arc<dyn RecordStore>;
        let observed = Arc::new(AtomicU64::new(400_000));
        let connector = SourceConnector::new(remote.clone(), observed.clone(), None);
        let connector = if at_once {
            connector.reading_at_once()
        } else {
            connector
        };
        let reads = observed.clone();
        let observes = Arc::new(move || reads.load(Ordering::SeqCst));
        let bound = Duration::from_millis(bound);
        let bounded = Bounded::new(Arc::new(connector), Arc::new(wall), observes, bound, form);
        let bounded = bounded.capped(cap);
        let bounded = Arc::new(match slip {
            Some(slip) => bounded.slipping(slip),
            None => bounded,
        });
        let source = Arc::new(Source::default());
        let class = Retention::Durable;
        let world = World::around(Some(store), source, observed, bounded.clone(), class);
        for (time, body) in [(100, "a;"), (150, "b;"), (250, "c;")] {
            remote.write(API, time, body.as_bytes());
        }
        Self {
            world,
            remote,
            bounded,
            child,
        }
    }

    fn ask(&self, resource: &str, window: Option<(u64, u64)>) -> (String, u128) {
        let began = Instant::now();
        let told = self.world.ask(asked(resource, window), 0, Reuse::Shared);
        (outcome(&told), began.elapsed().as_micros())
    }

    fn counted(&self, resource: &str, window: Option<(u64, u64)>) -> (u64, String) {
        let before = self.remote.queries();
        let (told, _) = self.ask(resource, window);
        (self.remote.queries() - before, told)
    }

    fn settled(&self) {
        let began = Instant::now();
        while self.bounded.threads().1 > 0 {
            let waited = began.elapsed() < Duration::from_secs(10);
            assert!(waited, "every inner read returns");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// `puts` counts the kept forms, the kept forms that hold `a;`, and the statements among the blobs put.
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

#[test]
fn at_the_bound_the_caller_is_handed_unavailable_under_the_reference_and_the_time_read_ahead() {
    for name in ["late", "held", "gone"] {
        let bench = Bench::new(name, BOUND, Form::AThreadARead, None, true);
        match name {
            "late" => bench.remote.delay(150),
            "held" => bench.remote.hold(),
            _ => {
                bench.remote.stop();
                while bench.remote.up() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
        let (told, micros) = bench.ask(API, SPAN);
        let (over, puts) = (bench.bounded.past(), bench.puts());
        eprintln!("a {name}: {told} in {micros} us; past the bound {over:?} us; blobs {puts:?}");
        assert_eq!(told, AT_THE_BOUND, "{name}");
        assert_eq!(puts, (0, 0, 1), "{name}: the statement alone is written");
        let read = bench.world.read(&asked(API, SPAN)).expect("a source read");
        let unavailable =
            "answered Unavailable window=none observed=400000 revision=none kept=- bytes=-";
        assert_eq!(read, unavailable, "{name}");
        if name == "gone" {
            assert!(micros < u128::from(BOUND) * 1_000, "{micros}");
            assert!(
                over.is_empty(),
                "a source that is gone answers ahead of the bound"
            );
        } else {
            let bound = u128::from(BOUND) * 1_000;
            assert!(micros + 1_000 >= bound, "{micros}");
            assert!(over.iter().all(|micros| *micros < 25_000), "{over:?}");
        }
        if name == "held" {
            bench.remote.release();
        }
        bench.settled();
    }
}

fn spread(mut micros: Vec<u64>) -> String {
    micros.sort_unstable();
    let at = |share: usize| micros[(micros.len() - 1) * share / 100];
    format!(
        "{} calls: least {} median {} p99 {} greatest {} us",
        micros.len(),
        micros[0],
        at(50),
        at(99),
        micros[micros.len() - 1]
    )
}

#[test]
fn a_call_at_its_bound_returns_inside_25_ms_of_it() {
    for (name, form) in [("m-thread", Form::AThreadARead), ("m-turn", Form::InTurn)] {
        let bench = Bench::new(name, 40, form, None, true);
        bench.remote.delay(80);
        let (mut calls, mut early) = (Vec::new(), Vec::new());
        for _ in 0..150 {
            let began = Instant::now();
            let read = bench.world.read(&asked(API, SPAN)).expect("a source read");
            let micros = began.elapsed().as_micros() as u64;
            assert!(read.starts_with("answered Unavailable"), "{read}");
            calls.push(micros.saturating_sub(40_000));
            early.extend((micros < 40_000).then(|| 40_000 - micros));
        }
        let (ahead, soonest) = (early.len(), early.iter().max().copied().unwrap_or(0));
        eprintln!(
            "margin {name}: {ahead} source reads returned ahead of the bound, by at most {soonest} us"
        );
        assert!(soonest < 1_000, "the host's clock reads whole milliseconds");
        let own = bench.bounded.past();
        let threads = bench.bounded.threads();
        eprintln!(
            "margin {name}: the kernel's source read past the bound, {}",
            spread(calls.clone())
        );
        eprintln!(
            "margin {name}: the wrapper's call past the bound, {}",
            spread(own.clone())
        );
        eprintln!("margin {name}: threads started, standing, late {threads:?}");
        assert_eq!(own.len(), 150);
        assert!(own.iter().all(|micros| *micros < 25_000), "{own:?}");
        bench.settled();
    }
}

/// The held source makes the first `API` call reach `BOUND` before its inner read completes.
fn late(name: &str, slip: Option<Slip>) -> (Bench, String) {
    let bench = Bench::new(name, BOUND, Form::AThreadARead, slip, false);
    bench.remote.write(WEB, 100, b"w;");
    bench.remote.hold();
    let (first, _) = bench.ask(API, SPAN);
    bench.remote.release();
    bench.settled();
    bench.remote.write(API, 160, b"d;");
    bench.world.clock.store(400_500, Ordering::SeqCst);
    (bench, first)
}

#[test]
fn an_answer_behind_the_bound_reaches_no_blob_no_note_and_no_later_call() {
    let (bench, first) = late("drop", None);
    assert_eq!(first, AT_THE_BOUND);
    let (threads, puts) = (bench.bounded.threads(), bench.puts());
    eprintln!("b right: threads started, standing, late {threads:?}; blobs {puts:?}");
    assert_eq!((threads, puts), ((1, 0, 1), (0, 0, 1)));
    assert_eq!(bench.remote.queries(), 1);
    let (queries, second) = bench.counted(API, SPAN);
    let (again, third) = bench.counted(API, SPAN);
    let (other, web) = bench.counted(WEB, SPAN);
    eprintln!("b right: second, {queries} queries: {second}");
    eprintln!("b right: third, {again} queries: {third}");
    eprintln!("b right: another resource, {other} queries: {web}");
    let whole = "ok answered Whole(Unstated) window=100..200 observed=400500 revision=w4 kept=n1 \
                 bytes=\"a;b;d;\" || read telemetry n1 100 200";
    assert_eq!((queries, second.as_str()), (1, whole));
    assert_eq!(again, 0);
    assert!(
        third.contains("bytes=\"a;b;d;\" || reused telemetry n1 100 200"),
        "{third}"
    );
    assert!(web.contains("kept=n2 bytes=\"w;\""), "{web}");
    assert_eq!(bench.puts(), (2, 1, 4));
}

#[test]
fn a_wrapper_that_hands_a_late_answer_to_the_next_call_has_it_kept_as_that_call_s_read() {
    let handed = "answered Whole(Unstated) window=100..200 observed=400000 revision=w3 kept=n1 \
                  bytes=\"a;b;\"";
    let slip = Some(Slip::HandsOnALateAnswer);
    let (bench, first) = late("equal", slip);
    assert_eq!(first, AT_THE_BOUND);
    let (queries, second) = bench.counted(API, SPAN);
    let (again, third) = bench.counted(API, SPAN);
    eprintln!("b hands on, an equal read: {queries} queries: {second}");
    eprintln!("b hands on, an equal read again: {again} queries: {third}");
    assert_eq!(second, format!("ok {handed} || read telemetry n1 100 200"));
    assert_eq!((queries, again), (0, 0));
    assert!(
        third.contains("bytes=\"a;b;\" || reused telemetry n1 100 200"),
        "{third}"
    );

    let (bench, _) = late("window", slip);
    let (queries, second) = bench.counted(API, Some((150, 300)));
    let (again, third) = bench.counted(API, Some((150, 300)));
    eprintln!("b hands on, another window: {queries} queries: {second}");
    eprintln!("b hands on, another window again: {again} queries: {third}");
    assert_eq!(second, format!("ok {handed} || read telemetry n1 150 300"));
    assert_eq!(queries, 0);

    let (bench, _) = late("other", slip);
    let before = bench.remote.queries();
    let world = &bench.world;
    let read = asked(WEB, SPAN);
    let reading = world
        .kernel
        .read_connector(&world.list, &world.lease, &world.connection, &read);
    let reading = reading.expect("a source read");
    let (states, told) = (
        reading.resource().map(Locator::as_str),
        world.told(&reading),
    );
    let queries = bench.remote.queries() - before;
    let (again, third) = bench.counted(WEB, SPAN);
    eprintln!("b hands on, another resource: {queries} queries: reference {states:?}: {told}");
    eprintln!("b hands on, another resource again: {again} queries: {third}");
    assert_eq!((queries, states, told.as_str()), (0, Some(API), handed));
    assert!(
        third.contains("kept=n2 bytes=\"w;\" || read telemetry n2 100 200"),
        "{third}"
    );
}

#[test]
fn a_wrapper_that_answers_whole_or_denied_at_the_bound() {
    let (bench, first) = late("empty", Some(Slip::BoundReadsAsEmpty));
    let puts = bench.puts();
    let (queries, second) = bench.counted(API, SPAN);
    eprintln!("b empty at the bound: {first}; blobs {puts:?}");
    eprintln!("b empty at the bound, the next question: {queries} queries: {second}");
    let kept = "ok answered Whole(Unstated) window=100..200 observed=400000 revision=none kept=n1 \
                bytes=\"\" || read telemetry n1 100 200";
    assert_eq!((first.as_str(), puts), (kept, (1, 0, 1)));
    assert_eq!(queries, 0);
    assert!(
        second.contains("bytes=\"\" || reused telemetry n1 100 200"),
        "{second}"
    );

    let (bench, first) = late("denied", Some(Slip::BoundReadsAsDenied));
    let (queries, second) = bench.counted(API, SPAN);
    eprintln!("b denied at the bound: {first}");
    eprintln!("b denied at the bound, the next question: {queries} queries: {second}");
    let denied = "ok answered Denied window=none observed=400000 revision=none kept=- bytes=- \
                  || read telemetry - 100 200 | unchecked telemetry denied";
    assert_eq!(first, denied);
    assert!(second.contains("kept=n1 bytes=\"a;b;d;\""), "{second}");
}

/// The row holds the source's queries received and waiting, and the wrapper's threads started, standing and late.
fn counts(bench: &Bench) -> (u64, u64, (u64, u64, u64)) {
    (
        bench.remote.queries(),
        bench.remote.waiting(),
        bench.bounded.threads(),
    )
}

fn second(name: &str, form: Form, at_once: bool) -> Vec<(u64, u64, (u64, u64, u64))> {
    let bench = Bench::new(name, BOUND, form, None, at_once);
    bench.remote.hold();
    let mut rows = Vec::new();
    for (call, window) in [(1, SPAN), (2, SPAN), (3, Some((150, 300)))] {
        let (told, micros) = bench.ask(API, window);
        let row = counts(&bench);
        eprintln!("c {name}: question {call} in {micros} us: {told}; {row:?}");
        assert!(told.contains("unchecked telemetry unavailable"), "{told}");
        let (bound, own) = (u128::from(BOUND) * 1_000, bench.bounded.past());
        assert!(micros + 1_000 >= bound, "{micros}");
        assert!(own.iter().all(|micros| *micros < 25_000), "{own:?}");
        rows.push(row);
    }
    bench.remote.release();
    bench.settled();
    let row = counts(&bench);
    eprintln!(
        "c {name}: behind the release: {row:?}; blobs {:?}",
        bench.puts()
    );
    rows.push(row);
    assert_eq!(bench.puts(), (0, 0, 3), "three statements and no kept form");
    let (queries, fourth) = bench.counted(API, SPAN);
    let (again, fifth) = bench.counted(API, SPAN);
    eprintln!("c {name}: question 4, {queries} queries: {fourth}");
    eprintln!("c {name}: question 5, {again} queries: {fifth}");
    let whole = "ok answered Whole(Unstated) window=100..200 observed=400000 revision=w3 kept=n1 \
                 bytes=\"a;b;\" || read telemetry n1 100 200";
    assert_eq!((queries, fourth.as_str(), again), (1, whole, 0));
    assert!(fifth.contains("reused telemetry n1 100 200"), "{fifth}");
    rows
}

#[test]
fn a_second_question_while_the_first_inner_read_stands() {
    let rows = second("c-thread-turn", Form::AThreadARead, false);
    let expected = [
        (1, 1, (1, 1, 0)),
        (1, 1, (2, 2, 0)),
        (1, 1, (3, 3, 0)),
        (3, 0, (3, 0, 3)),
    ];
    assert_eq!(
        rows, expected,
        "the inner connector takes its reads in turn"
    );
    let rows = second("c-thread-once", Form::AThreadARead, true);
    let expected = [
        (1, 1, (1, 1, 0)),
        (2, 2, (2, 2, 0)),
        (3, 3, (3, 3, 0)),
        (3, 0, (3, 0, 3)),
    ];
    assert_eq!(
        rows, expected,
        "the inner connector sends each read at once"
    );
    let rows = second("c-turn", Form::InTurn, true);
    let expected = [
        (1, 1, (1, 1, 0)),
        (1, 1, (1, 1, 0)),
        (1, 1, (1, 1, 0)),
        (1, 0, (1, 0, 1)),
    ];
    assert_eq!(rows, expected, "the wrapper runs one inner read at a time");
    let rows = second("c-each", Form::InTurnAResource, true);
    assert_eq!(rows, expected, "one inner read at a time for the resource");
}

#[test]
fn twenty_resources_behind_a_held_source() {
    let cells = [
        ("r-thread", Form::AThreadARead, usize::MAX, 20),
        ("r-turn", Form::InTurn, usize::MAX, 1),
        ("r-each", Form::InTurnAResource, usize::MAX, 20),
        ("r-four", Form::InTurnAResource, 4, 4),
    ];
    for (name, form, cap, running) in cells {
        let bench = Bench::made(name, BOUND, form, (None, cap), true);
        bench.remote.write(WEB, 100, b"w;");
        bench.remote.hold_only(API);
        let (first, _) = bench.ask(API, SPAN);
        let (other, _) = bench.ask(WEB, SPAN);
        eprintln!("resources {name}: beside one held read, a second resource: {other}");
        assert_eq!(first, AT_THE_BOUND);
        let served = form != Form::InTurn;
        assert_eq!(other.contains("kept=n1 bytes=\"w;\""), served, "{other}");
        bench.remote.release();
        bench.settled();
        let before = counts(&bench);
        bench.remote.hold();
        for place in 0..20 {
            let (told, _) = bench.ask(&format!("deploys/s{place}"), SPAN);
            assert!(told.contains("unchecked telemetry unavailable"), "{told}");
        }
        let row = counts(&bench);
        let (queries, started) = (row.0 - before.0, row.2.0 - before.2.0);
        eprintln!(
            "resources {name}: behind 20 questions on 20 resources: queries {queries}, threads started \
             {started}, inner reads running {}",
            row.2.1
        );
        assert_eq!((queries, started, row.2.1), (running, running, running));
        bench.remote.release();
        bench.settled();
    }
}

#[test]
fn a_question_with_two_missing_parts_waits_two_bounds() {
    for (name, form) in [("p-thread", Form::AThreadARead), ("p-turn", Form::InTurn)] {
        let bench = Bench::new(name, BOUND, form, None, true);
        for window in [Some((100, 120)), Some((140, 160))] {
            let (told, _) = bench.ask(API, window);
            assert!(told.contains("kept=n"), "{told}");
        }
        bench.remote.hold();
        let (told, micros) = bench.ask(API, SPAN);
        let row = counts(&bench);
        eprintln!("parts {name}: in {micros} us: {told}; {row:?}");
        let words = "read telemetry - 120 140 | read telemetry - 160 200 | \
                     unchecked telemetry unavailable | unchecked telemetry unavailable";
        assert!(told.ends_with(words), "{told}");
        let (bound, own) = (u128::from(2 * BOUND) * 1_000, bench.bounded.past());
        assert!(micros + 2_000 >= bound, "{micros}");
        assert_eq!(own.len(), 2, "each missing part ends at its bound");
        assert!(own.iter().all(|micros| *micros < 25_000), "{own:?}");
        bench.remote.release();
        bench.settled();
    }
}

#[test]
fn twenty_questions_behind_a_source_that_answers_in_three_bounds() {
    let cells = [
        ("q-thread-turn", Form::AThreadARead, false),
        ("q-thread-once", Form::AThreadARead, true),
        ("q-turn", Form::InTurn, true),
        ("q-each", Form::InTurnAResource, true),
    ];
    for (name, form, at_once) in cells {
        let bench = Bench::new(name, BOUND, form, None, at_once);
        bench.remote.delay(3 * BOUND);
        let (mut most, began) = (0, Instant::now());
        for _ in 0..20 {
            let (told, _) = bench.ask(API, SPAN);
            assert_eq!(told, AT_THE_BOUND);
            most = most.max(bench.bounded.threads().1);
        }
        let (asked, row) = (began.elapsed().as_millis(), counts(&bench));
        bench.settled();
        let (drained, after) = (began.elapsed().as_millis() - asked, counts(&bench));
        eprintln!(
            "queue {name}: 20 questions in {asked} ms, most inner reads standing {most}; at the end {row:?}; \
             drained {drained} ms later: {after:?}; blobs {:?}",
            bench.puts()
        );
        assert_eq!(bench.puts(), (0, 0, 20), "no answer is kept");
        bench.remote.delay(0);
        let (queries, told) = bench.counted(API, SPAN);
        eprintln!("queue {name}: the source fast again, {queries} queries: {told}");
        assert!(told.contains("kept=n1 bytes=\"a;b;\""), "{told}");
    }
}

#[derive(Default)]
struct Gated {
    source: Source,
    held: Mutex<bool>,
    freed: Condvar,
}

impl Gated {
    fn hold(&self, on: bool) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = on;
        self.freed.notify_all();
    }
}

impl Asks for Gated {
    fn ask(&self, query: &Query) -> Reply {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        while *held {
            held = self
                .freed
                .wait(held)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(held);
        self.source.ask(query)
    }
}

type Wrapped = (Arc<Gated>, Arc<AtomicU64>, Arc<Bounded>);

fn wrapped(form: Form, slip: Option<Slip>) -> Wrapped {
    let (source, clock) = (Arc::new(Gated::default()), Arc::new(AtomicU64::new(0)));
    let connector = SourceConnector::new(source.clone(), clock.clone(), None).reading_at_once();
    let reads = clock.clone();
    let observes = Arc::new(move || reads.load(Ordering::SeqCst));
    let bound = Duration::from_millis(20);
    let bounded = Bounded::new(Arc::new(connector), Arc::new(wall), observes, bound, form);
    let bounded = match slip {
        Some(slip) => bounded.slipping(slip),
        None => bounded,
    };
    (source, clock, Arc::new(bounded))
}

fn staged(source: &Source, clock: &AtomicU64, stage: Stage) {
    match stage {
        Stage::Point {
            resource,
            at,
            bytes,
        } => source.write(resource.as_str(), at.as_millis(), bytes),
        Stage::Clock(at) => clock.store(at.as_millis(), Ordering::SeqCst),
        Stage::Fault(Fault::Denied) => source.set(Mode::Refuses),
        Stage::Fault(Fault::Down) => source.set(Mode::Down),
        Stage::Fault(Fault::InPart) => source.set(Mode::Cut),
        Stage::Fault(Fault::Lag) => source.set(Mode::Lagging),
    }
}

fn held_row((source, clock, bounded): &Wrapped) {
    let resource = Locator::new("bound-held").expect("a short locator");
    let read = Read {
        resource: resource.clone(),
        window: None,
    };
    source.source.write(resource.as_str(), 10, b"a".to_vec());
    clock.store(1_000, Ordering::SeqCst);
    source.hold(true);
    let ended = bounded.read(&read);
    let readings = (
        ended.reference(),
        ended.observed(),
        ended.cover(),
        ended.window(),
        ended.revision(),
        ended.content(),
    );
    let staged = Timestamp::from_millis(1_000);
    let expected = (&resource, staged, Cover::Unavailable, None, None, None);
    let message = "behind a source that holds its reply a read answers unavailable under the reference asked \
                   and the time staged";
    assert_eq!(readings, expected, "{message}");
    source.hold(false);
    while bounded.threads().1 > 0 {
        std::thread::sleep(Duration::from_millis(1));
    }
    clock.store(2_000, Ordering::SeqCst);
    let whole = bounded.read(&read);
    let readings = (whole.observed(), whole.cover(), whole.content());
    let (later, content) = (Timestamp::from_millis(2_000), Content::new(b"a".to_vec()));
    let expected = (later, Cover::Whole(Freshness::Unstated), Some(&content));
    let message = "behind the release the next read holds the content under the time staged then";
    assert_eq!(readings, expected, "{message}");
}

#[test]
fn the_suite_and_the_rows_pass_each_wrapper_and_a_row_with_a_held_reply_fails_each_slip() {
    std::panic::set_hook(Box::new(|_| {}));
    let cells = [
        (Form::AThreadARead, None),
        (Form::InTurn, None),
        (Form::InTurnAResource, None),
        (Form::AThreadARead, Some(Slip::HandsOnALateAnswer)),
        (Form::AThreadARead, Some(Slip::BoundReadsAsEmpty)),
        (Form::AThreadARead, Some(Slip::BoundReadsAsDenied)),
    ];
    for (form, slip) in cells {
        let passed = |play: &dyn Fn(&Wrapped, u64)| {
            [0, 1, 7, 4_096].into_iter().all(|run| {
                let made = wrapped(form, slip);
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| play(&made, run))).is_ok()
            })
        };
        let suite = passed(&|(source, clock, bounded), run| {
            let stage = |stage: Stage| staged(&source.source, clock, stage);
            conformance(bounded.as_ref(), &stage, run);
        });
        let rows = passed(&|(source, clock, bounded), run| {
            let lay = |lay: Lay| {
                match lay {
                    Lay::Stage(stage) => staged(&source.source, clock, stage),
                    Lay::Unreadable => source.source.set(Mode::Garbled),
                    Lay::During(millis) => source.source.takes(clock.clone(), millis),
                }
                true
            };
            assert!(further(bounded.as_ref(), &lay, run).is_empty());
        });
        let held = passed(&|made, _| held_row(made));
        eprintln!(
            "suite {form:?} {slip:?}: the port's suite {suite}, the nine rows {rows}, the held reply {held}"
        );
        assert!(suite && rows, "{form:?} {slip:?}");
        assert_eq!(held, slip.is_none(), "{form:?} {slip:?}");
    }
}

fn cost(name: &str, form: Option<Form>, sqlite: bool) -> u128 {
    const READS: u32 = 5_000;
    let (source, clock) = (
        Arc::new(Source::default()),
        Arc::new(AtomicU64::new(400_000)),
    );
    let inner = Arc::new(SourceConnector::new(source.clone(), clock.clone(), None));
    let reads = clock.clone();
    let observes = Arc::new(move || reads.load(Ordering::SeqCst));
    let bound = Duration::from_millis(BOUND);
    let connector: Arc<dyn Connector> = match form {
        Some(form) => Arc::new(Bounded::new(inner, Arc::new(wall), observes, bound, form)),
        None => inner,
    };
    let store = sqlite.then(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("bc-{name}-{}", wall()));
        let store = SqliteStore::create(&dir, Arc::new(|| at(wall())));
        Arc::new(store.expect("the directory takes a store")) as Arc<dyn RecordStore>
    });
    let world = World::around(store, source.clone(), clock, connector, Retention::Durable);
    source.write(API, 100, b"a;".to_vec());
    source.set(Mode::Cut);
    let read = asked(API, SPAN);
    let mut rounds = Vec::new();
    for _ in 0..7 {
        let began = Instant::now();
        for _ in 0..READS {
            let told = world.read(&read).expect("a source read in part");
            assert!(told.starts_with("answered Part(Unstated)"), "{told}");
        }
        rounds.push(began.elapsed().as_nanos() / u128::from(READS));
    }
    rounds.sort_unstable();
    eprintln!("cost {name}: ns a source read in part, seven rounds of {READS}: {rounds:?}");
    rounds[3]
}

#[test]
fn the_wrapper_costs_a_quiet_read_one_thread() {
    for sqlite in [true, false] {
        let store = if sqlite { "sqlite" } else { "memory" };
        let bare = cost(&format!("{store}-bare"), None, sqlite);
        let thread = cost(&format!("{store}-thread"), Some(Form::AThreadARead), sqlite);
        let turn = cost(&format!("{store}-turn"), Some(Form::InTurn), sqlite);
        eprintln!(
            "cost {store}: the median round: bare {bare} ns, a thread a read {thread} ns (+{}), one at a \
             time {turn} ns (+{})",
            thread.saturating_sub(bare),
            turn.saturating_sub(bare)
        );
        assert!(bare > 0 && thread > bare && turn > bare);
    }
}

#[test]
fn the_bound_falls_at_the_earlier_of_the_host_s_clock_and_the_timer() {
    let built = wall();
    for (name, step, from, to) in [
        ("stands still", None, 50_000, 75_000),
        ("steps 1 s ahead at 10 ms", Some(1_000_i64), 10_000, 35_000),
        ("steps 1 s back at 10 ms", Some(-1_000), 50_000, 75_000),
    ] {
        let (source, clock) = (Arc::new(Gated::default()), Arc::new(AtomicU64::new(7)));
        let connector = SourceConnector::new(source.clone(), clock.clone(), None);
        let observes = Arc::new(move || clock.load(Ordering::SeqCst));
        let began = Instant::now();
        let host = move || match step {
            Some(step) if began.elapsed() >= Duration::from_millis(10) => {
                wall().saturating_add_signed(step)
            }
            Some(_) => wall(),
            None => built,
        };
        let bound = Duration::from_millis(BOUND);
        let form = Form::AThreadARead;
        let bounded = Bounded::new(Arc::new(connector), Arc::new(host), observes, bound, form);
        source.hold(true);
        let answer = bounded.read(&asked(API, SPAN));
        let micros = began.elapsed().as_micros();
        eprintln!("host clock {name}: {:?} at {micros} us", answer.cover());
        assert_eq!(answer.cover(), Cover::Unavailable, "{name}");
        assert!((from..to).contains(&micros), "{name}: {micros}");
        source.hold(false);
    }
}

#[test]
fn a_question_on_another_resource_beside_a_held_read() {
    let cells = [
        ("o-thread-turn", Form::AThreadARead, false),
        ("o-thread-once", Form::AThreadARead, true),
        ("o-turn", Form::InTurn, true),
        ("o-each", Form::InTurnAResource, true),
    ];
    for (name, form, at_once) in cells {
        let bench = Bench::new(name, BOUND, form, None, at_once);
        bench.remote.write(WEB, 100, b"w;");
        bench.remote.hold_only(API);
        let (first, _) = bench.ask(API, SPAN);
        assert_eq!(first, AT_THE_BOUND);
        let (other, micros) = bench.ask(WEB, SPAN);
        let row = counts(&bench);
        eprintln!("other {name}: the second resource in {micros} us: {other}; {row:?}");
        let served = at_once && form != Form::InTurn;
        assert_eq!(other.contains("kept=n1 bytes=\"w;\""), served, "{other}");
        let word = "unchecked telemetry unavailable";
        assert_eq!(other.contains(word), !served, "{other}");
        bench.remote.release();
        bench.settled();
        let (queries, later) = bench.counted(WEB, SPAN);
        eprintln!("other {name}: behind the release, {queries} queries: {later}");
        assert_eq!(queries, u64::from(!served), "{later}");
    }
}

fn pair(bench: &Bench, resource: &str) -> Vec<(String, u128)> {
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let ask = |_| {
            scope.spawn(|| {
                barrier.wait();
                bench.ask(resource, SPAN)
            })
        };
        let asks: Vec<_> = (0..2).map(ask).collect();
        let joined = asks.into_iter().map(|ask| ask.join());
        joined
            .map(|told| told.expect("a question returns"))
            .collect()
    })
}

#[test]
fn two_questions_at_once_through_the_wrapper() {
    let forms = [
        ("t-thread", Form::AThreadARead),
        ("t-turn", Form::InTurn),
        ("t-each", Form::InTurnAResource),
    ];
    for (name, form) in forms {
        let bench = Bench::new(name, BOUND, form, None, true);
        bench.remote.hold();
        let held = pair(&bench, API);
        eprintln!("two {name}: held: {held:?}; {:?}", counts(&bench));
        for (told, micros) in &held {
            assert_eq!(told, AT_THE_BOUND);
            assert!(micros + 1_000 >= u128::from(BOUND) * 1_000, "{micros}");
        }
        bench.remote.release();
        bench.settled();
        let mut tally = [0; 3];
        for play in 0..40 {
            let resource = format!("deploys/r{play}");
            for (time, body) in [(100, "a;"), (150, "b;")] {
                bench.remote.write(&resource, time, body.as_bytes());
            }
            let told = pair(&bench, &resource);
            let contended = told.iter().filter(|(told, _)| told == "err Contended");
            let kept = told.iter().filter(|(told, _)| told.contains("kept=n"));
            let place = match (contended.count(), kept.count()) {
                (0, 2) => 0,
                (1, 1) => 1,
                _ => 2,
            };
            tally[place] += 1;
            if place == 2 || (place == 1 && tally[1] < 3) {
                eprintln!("two {name} {play}: {told:?}");
            }
        }
        eprintln!(
            "two {name}: a quiet source, 40 plays: both answered and kept {}; one Contended {}; other {}",
            tally[0], tally[1], tally[2]
        );
        assert_eq!(tally[2], 0);
    }
}

#[test]
fn a_read_behind_the_end_of_an_outage_fails_the_connector_that_stops_calling() {
    for flaw in [None, Some(Flaw::StopsCallingBehindAnOutage)] {
        let (source, clock) = (Arc::new(Source::default()), Arc::new(AtomicU64::new(1_000)));
        let connector = SourceConnector::new(source.clone(), clock.clone(), flaw);
        let read = asked("bound-ended", None);
        source.write("bound-ended", 10, b"a".to_vec());
        source.set(Mode::Down);
        let down = connector.read(&read);
        source.set(Mode::Up);
        clock.store(2_000, Ordering::SeqCst);
        let up = connector.read(&read);
        let readings = (up.observed(), up.cover(), up.content().cloned());
        let content = Content::new(b"a".to_vec());
        let expected = (
            Timestamp::from_millis(2_000),
            Cover::Whole(Freshness::Unstated),
            Some(content),
        );
        let queries = source.queries().len();
        eprintln!(
            "ended {flaw:?}: behind the outage's end {:?} at {:?}, {queries} queries",
            up.cover(),
            up.observed()
        );
        assert_eq!(down.cover(), Cover::Unavailable);
        assert_eq!(readings == expected, flaw.is_none(), "{flaw:?}");
        assert_eq!(queries, if flaw.is_none() { 2 } else { 1 });
    }
}
