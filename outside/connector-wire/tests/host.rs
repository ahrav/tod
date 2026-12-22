//! The kernel's source read and question over `SourceConnector`, alone and under each flaw that the suite passes.

use std::cell::RefCell;
use std::sync::atomic::Ordering;

use connector_wire::connector::SourceConnector;
use connector_wire::flaw::Flaw;
use connector_wire::source::Mode;
use connector_wire::world::{Told, World, asked};
use tod_core::retention::Retention;
use tod_kernel::Reuse;

const API: &str = "deploys/api";
const ROWS: [(u64, &str); 3] = [(100, "a;"), (150, "b;"), (250, "c;")];

thread_local! {
    static SAID: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn say(line: String) {
    eprintln!("{line}");
    SAID.with(|said| said.borrow_mut().push(line));
}

fn said(lines: &[&str]) {
    SAID.with(|said| {
        for line in lines {
            let held = said.borrow().iter().any(|held| held == line);
            assert!(held, "no line reads: {line}");
        }
    });
}

fn world(flaw: Option<Flaw>, class: Retention, rows: &[(u64, &str)]) -> World {
    let world = World::with(None, flaw, class);
    for (at, body) in rows {
        world.source.write(API, *at, body.as_bytes().to_vec());
    }
    world.clock.store(1_000, Ordering::SeqCst);
    world
}

fn read(world: &World, label: &str, resource: &str, window: Option<(u64, u64)>) {
    let reading = world.read(&asked(resource, window));
    say(format!(
        "{label}: {}",
        reading.expect("the source read returns a reading")
    ));
}

fn ask(world: &World, label: &str, resource: &str, window: Option<(u64, u64)>, reuse: Reuse) {
    let before = world.source.queries().len();
    let told = world.ask(asked(resource, window), 0, reuse);
    let Told {
        readings,
        statement,
    } = told.expect("the question returns its readings");
    let calls = world.source.queries().len() - before;
    say(format!("{label}: {calls} queries"));
    for reading in readings {
        say(format!("{label}: {reading}"));
    }
    say(format!("{label}: statement {}", statement.join(" | ")));
}

fn later(world: &World, label: &str, resource: &str, window: Option<(u64, u64)>) {
    world.source.set(Mode::Up);
    ask(
        world,
        &format!("{label} later"),
        resource,
        window,
        Reuse::Shared,
    );
}

#[test]
fn the_five_ends_over_the_connector() {
    let classes = [
        Retention::Durable,
        Retention::ReferenceOnly,
        Retention::Transient,
    ];
    for class in classes {
        let w = world(None, class, &ROWS);
        read(&w, &format!("{class:?} window"), API, Some((100, 200)));
        read(&w, &format!("{class:?} whole"), API, None);
        read(&w, &format!("{class:?} empty"), API, Some((300, 400)));
        let modes = [
            Mode::Cut,
            Mode::Lagging,
            Mode::CutAndLagging,
            Mode::Refuses,
            Mode::Down,
            Mode::Garbled,
        ];
        for mode in modes {
            w.source.set(mode);
            let label = format!("{class:?} {mode:?}");
            ask(&w, &label, API, Some((0, 50)), Reuse::Shared);
        }
        w.source.set(Mode::Up);
        let label = format!("{class:?} shared");
        ask(&w, &label, API, Some((100, 200)), Reuse::Shared);
        ask(&w, &label, API, None, Reuse::Shared);
        if class != Retention::Transient {
            say(format!(
                "{class:?} n1 stored: {}",
                w.stored("n1").join(" | ")
            ));
        }
    }
    said(&[
        "Durable window: answered Whole(Unstated) window=100..200 observed=1000 revision=w3 kept=n1 bytes=\"a;b;\"",
        "Durable whole: answered Whole(Unstated) window=none observed=1000 revision=w3 kept=n2 bytes=\"a;b;c;\"",
        "Durable empty: answered Whole(Unstated) window=300..400 observed=1000 revision=w3 kept=n3 bytes=\"\"",
        "Durable Cut: statement read telemetry - 0 50 | unchecked telemetry part",
        "Durable Lagging: statement read telemetry - 0 50 | unchecked telemetry stale",
        "Durable CutAndLagging: statement read telemetry - 0 50 | unchecked telemetry part | unchecked telemetry stale",
        "Durable Refuses: statement read telemetry - 0 50 | unchecked telemetry denied",
        "Durable Down: statement read telemetry - 0 50 | unchecked telemetry unavailable",
        "Durable Garbled: statement read telemetry - 0 50 | unchecked telemetry unavailable",
        "Durable shared: statement reused telemetry n1 100 200",
        "Durable shared: statement reused telemetry n2 - -",
        "Durable n1 stored: tod kept read v1 | answer | observed 1000 | freshness unstated | window 100 200 | reference 11 deploys/api | revision 2 w3 | a;b;",
        "ReferenceOnly shared: statement read telemetry n4 100 200 | unchecked telemetry withheld",
        "ReferenceOnly n1 stored: tod kept read v1 | notice | observed 1000 | freshness unstated | window 100 200 | reference 11 deploys/api | revision 2 w3",
        "Transient shared: answered Whole(Unstated) window=none observed=1000 revision=w3 kept=- bytes=withheld(Transient)",
        "Transient shared: statement read telemetry - - - | unchecked telemetry withheld",
    ]);
}

#[test]
fn a_wrong_complete_answer_is_kept_and_reused_with_no_query() {
    let durable = |flaw| world(Some(flaw), Retention::Durable, &ROWS);
    let w = durable(Flaw::TruncatedGivenWhole);
    w.source.set(Mode::Cut);
    read(&w, "cut", API, None);
    later(&w, "cut", API, None);

    let w = durable(Flaw::LagUnstatedWithNoWindow);
    w.source.set(Mode::Lagging);
    read(&w, "lag", API, None);
    later(&w, "lag", API, None);

    let w = world(
        Some(Flaw::LagUnstatedOnAnEmptyView),
        Retention::Durable,
        &[(150, "b;")],
    );
    w.source.set(Mode::Lagging);
    read(&w, "empty lag", API, Some((100, 200)));
    later(&w, "empty lag", API, Some((100, 200)));

    let w = durable(Flaw::GarbledReadsAsEmpty);
    w.source.set(Mode::Garbled);
    read(&w, "garbled", API, Some((100, 200)));
    later(&w, "garbled", API, Some((100, 200)));

    let w = durable(Flaw::ReadsByPrefix);
    w.source
        .write("deploys/api-internal", 120, b"secret;".to_vec());
    read(&w, "prefix", API, Some((100, 200)));
    later(&w, "prefix", API, Some((100, 200)));

    let w = world(Some(Flaw::TruncatesLongContent), Retention::Durable, &[]);
    w.source.write(API, 100, vec![b'x'; 5_000]);
    let _ = w.read(&asked(API, None));
    let kept = w.stored("n1").last().map_or(0, String::len);
    say(format!("long: {kept} bytes kept"));

    said(&[
        "cut: answered Whole(Unstated) window=none observed=1000 revision=w3 kept=n1 bytes=\"a;b;\"",
        "cut later: 0 queries",
        "cut later: reused n1 window=none observed=1000 revision=w3 bytes=\"a;b;\"",
        "cut later: statement reused telemetry n1 - -",
        "lag: answered Whole(Unstated) window=none observed=1000 revision=w2 kept=n1 bytes=\"a;b;\"",
        "lag later: 0 queries",
        "lag later: statement reused telemetry n1 - -",
        "empty lag: answered Whole(Unstated) window=100..200 observed=1000 revision=w0 kept=n1 bytes=\"\"",
        "empty lag later: 0 queries",
        "empty lag later: reused n1 window=100..200 observed=1000 revision=w0 bytes=\"\"",
        "garbled: answered Whole(Unstated) window=100..200 observed=1000 revision=none kept=n1 bytes=\"\"",
        "garbled later: 0 queries",
        "garbled later: statement reused telemetry n1 100 200",
        "prefix: answered Whole(Unstated) window=100..200 observed=1000 revision=w4 kept=n1 bytes=\"a;secret;b;\"",
        "prefix later: 0 queries",
        "prefix later: reused n1 window=100..200 observed=1000 revision=w4 bytes=\"a;secret;b;\"",
        "long: 4096 bytes kept",
    ]);
}

#[test]
fn the_statement_under_a_wrong_revision_a_cut_reference_and_a_silent_connector() {
    let plays = [
        (None, "right"),
        (Some(Flaw::RevisionIsConstant), "constant"),
        (Some(Flaw::RevisionNamesTheCall), "call"),
    ];
    for (flaw, label) in plays {
        let w = world(flaw, Retention::Durable, &ROWS);
        read(&w, label, API, Some((100, 200)));
        later(&w, &format!("{label} no write"), API, Some((100, 300)));
        w.source.write(API, 320, b"d;".to_vec());
        later(&w, &format!("{label} one write"), API, Some((100, 400)));
    }
    let w = world(Some(Flaw::TrimsTheReference), Retention::Durable, &[]);
    w.source.write("deploys/api/", 150, b"b;".to_vec());
    for round in 1..=9 {
        let label = format!("trimmed {round}");
        read(&w, &label, "deploys/api/", Some((100, 200)));
    }
    later(&w, "trimmed", "deploys/api/", Some((100, 200)));

    let w = world(
        Some(Flaw::StopsCallingBehindAnOutage),
        Retention::Durable,
        &ROWS,
    );
    w.source.set(Mode::Down);
    read(&w, "silent", API, None);
    later(&w, "silent", API, None);

    let w = world(
        Some(Flaw::PartAndLagStatesPartAlone),
        Retention::Durable,
        &ROWS,
    );
    w.source.set(Mode::CutAndLagging);
    ask(&w, "part and lag", API, Some((100, 200)), Reuse::Fresh);

    for (flaw, label) in [(None, "counter"), (Some(Flaw::RevisionIsADigest), "digest")] {
        for body in ["a;", "z;"] {
            let w = world(flaw, Retention::ReferenceOnly, &[(100, body)]);
            let _ = w.read(&asked(API, None));
            let stored = w.stored("n1");
            say(format!(
                "{label} notice of {body}: {}",
                stored.last().map_or("", String::as_str)
            ));
        }
    }
    said(&[
        "right no write later: statement reused telemetry n1 100 200 | read telemetry n2 200 300",
        "right one write later: statement reused telemetry n1 100 200 | reused telemetry n2 200 300 | read telemetry n3 300 400 | changed telemetry n2",
        "constant one write later: statement reused telemetry n1 100 200 | reused telemetry n2 200 300 | read telemetry n3 300 400",
        "call no write later: statement reused telemetry n1 100 200 | read telemetry n2 200 300 | changed telemetry n1",
        "trimmed 8: answered Whole(Unstated) window=100..200 observed=1000 revision=w1 kept=n8 bytes=\"b;\"",
        "trimmed 9: answered Whole(Unstated) window=100..200 observed=1000 revision=w1 kept=- bytes=\"b;\"",
        "trimmed later: 1 queries",
        "trimmed later: statement read telemetry - 100 200",
        "silent later: 0 queries",
        "silent later: statement read telemetry - - - | unchecked telemetry unavailable",
        "part and lag: statement read telemetry - 100 200 | unchecked telemetry part",
        "counter notice of a;: revision 2 w1",
        "counter notice of z;: revision 2 w1",
        "digest notice of a;: revision 16 089c0d07b5453af5",
        "digest notice of z;: revision 16 08f78d07b592c022",
    ]);
}

#[test]
fn two_guesses_decide_what_a_later_question_reuses() {
    for (after, label) in [(false, "ahead"), (true, "behind")] {
        let (source, clock) = Default::default();
        let make = |source, clock| {
            let connector = SourceConnector::new(source, clock, None);
            if after {
                connector.observing_after_the_reply()
            } else {
                connector
            }
        };
        let w = World::over(None, source, clock, make, Retention::Durable);
        w.source.write(API, 100, b"a;".to_vec());
        w.clock.store(1_000, Ordering::SeqCst);
        w.source.takes(w.clock.clone(), 500);
        read(&w, label, API, Some((0, 2_000)));
        w.source.write(API, 1_200, b"late;".to_vec());
        later(&w, label, API, Some((0, 1_500)));
    }
    let w = world(None, Retention::Durable, &ROWS);
    read(&w, "missing", "deploys/web", None);
    w.source.write("deploys/web", 500, b"first;".to_vec());
    later(&w, "missing", "deploys/web", None);
    ask(&w, "missing fresh", "deploys/web", None, Reuse::Fresh);
    said(&[
        "ahead: answered Whole(Unstated) window=0..2000 observed=1000 revision=w1 kept=n1 bytes=\"a;\"",
        "ahead later: 1 queries",
        "ahead later: statement reused telemetry n1 0 1000 | read telemetry n2 1000 1500 | changed telemetry n1",
        "behind: answered Whole(Unstated) window=0..2000 observed=1500 revision=w1 kept=n1 bytes=\"a;\"",
        "behind later: 0 queries",
        "behind later: statement reused telemetry n1 0 1500",
        "missing: answered Whole(Unstated) window=none observed=1000 revision=none kept=n1 bytes=\"\"",
        "missing later: 0 queries",
        "missing later: statement reused telemetry n1 - -",
        "missing fresh: answered Whole(Unstated) window=none observed=1000 revision=w1 kept=n2 bytes=\"first;\"",
        "missing fresh: statement read telemetry n2 - -",
    ]);
}

#[test]
fn a_missing_resource_answered_unavailable_is_not_kept() {
    let (source, clock) = Default::default();
    let make = |source, clock| {
        SourceConnector::new(source, clock, None).answering_a_missing_resource_as_unavailable()
    };
    let w = World::over(None, source, clock, make, Retention::Durable);
    w.clock.store(1_000, Ordering::SeqCst);
    read(&w, "missing", "deploys/web", None);
    w.source.write("deploys/web", 500, b"first;".to_vec());
    later(&w, "missing", "deploys/web", None);
    later(&w, "missing again", "deploys/web", None);
    said(&[
        "missing: answered Unavailable window=none observed=1000 revision=none kept=- bytes=-",
        "missing later: 1 queries",
        "missing later: answered Whole(Unstated) window=none observed=1000 revision=w1 kept=n1 bytes=\"first;\"",
        "missing later: statement read telemetry n1 - -",
        "missing again later: 0 queries",
        "missing again later: statement reused telemetry n1 - -",
    ]);
}

#[test]
fn a_restricted_declaration_leaves_no_byte_of_content_in_a_blob_under_any_flaw() {
    let tokens = ["tok-a1;", "tok-b2;", "tok-c3;", "tok-d4;"];
    let rows: Vec<(u64, &str)> = [100, 150, 250].into_iter().zip(tokens).collect();
    let mut plays = 0;
    for class in [Retention::ReferenceOnly, Retention::Transient] {
        for flaw in [None].into_iter().chain(Flaw::ALL.map(Some)) {
            let w = world(flaw, class, &rows);
            w.source
                .write("deploys/api-internal", 120, tokens[3].as_bytes().to_vec());
            let modes = [
                Mode::Up,
                Mode::Cut,
                Mode::Lagging,
                Mode::CutAndLagging,
                Mode::Garbled,
            ];
            for mode in modes {
                w.source.set(mode);
                for window in [Some((100, 200)), Some((60_000, 180_000)), None] {
                    let _ = w.read(&asked(API, window));
                    let _ = w.ask(asked(API, window), 0, Reuse::Shared);
                    plays += 2;
                }
            }
            for put in w.blobs.puts() {
                let text = String::from_utf8_lossy(&put).into_owned();
                let held = tokens.iter().any(|token| text.contains(token));
                assert!(!held, "{class:?} under {flaw:?}: a blob holds {text}");
            }
        }
    }
    let w = world(None, Retention::Durable, &rows);
    let _ = w.read(&asked(API, None));
    let found = |put: &Vec<u8>| String::from_utf8_lossy(put).contains(tokens[0]);
    assert!(
        w.blobs.puts().iter().any(found),
        "the scan finds a kept answer under a durable declaration"
    );
    say(format!("restricted plays: {plays}"));
    said(&["restricted plays: 1860"]);
}
