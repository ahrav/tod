//! The kernel's source read and question over `SourceConnector`, alone and under each flaw that the suite passes.

use std::sync::atomic::Ordering;

use connector_wire::flaw::Flaw;
use connector_wire::source::Mode;
use connector_wire::world::{Told, World, asked};
use tod_core::retention::Retention;
use tod_kernel::Reuse;

const API: &str = "deploys/api";

fn world(flaw: Option<Flaw>, class: Retention, rows: &[(u64, &str)]) -> World {
    let world = World::with(None, flaw, class);
    for (at, body) in rows {
        world.source.write(API, *at, body.as_bytes().to_vec());
    }
    world.clock.store(1_000, Ordering::SeqCst);
    world
}

fn read(world: &World, resource: &str, window: Option<(u64, u64)>) -> String {
    world
        .read(&asked(resource, window))
        .expect("the source read returns a reading")
}

fn ask(world: &World, resource: &str, window: Option<(u64, u64)>, reuse: Reuse) -> Told {
    let told = world.ask(asked(resource, window), 0, reuse);
    told.expect("the question returns its readings")
}

fn show(label: &str, told: &Told) {
    eprintln!("{label}: readings {:?}", told.readings);
    eprintln!("{label}: statement {:?}", told.statement);
}

const ROWS: [(u64, &str); 3] = [(100, "a;"), (150, "b;"), (250, "c;")];

#[test]
fn the_five_ends_over_the_connector() {
    for class in [
        Retention::Durable,
        Retention::ReferenceOnly,
        Retention::Transient,
    ] {
        let world = world(None, class, &ROWS);
        eprintln!("{class:?} window: {}", read(&world, API, Some((100, 200))));
        eprintln!("{class:?} whole: {}", read(&world, API, None));
        eprintln!("{class:?} empty: {}", read(&world, API, Some((300, 400))));
        eprintln!("{class:?} missing: {}", read(&world, "deploys/none", None));
        let modes = [
            Mode::Cut,
            Mode::Lagging,
            Mode::CutAndLagging,
            Mode::Refuses,
            Mode::Down,
            Mode::Garbled,
        ];
        for mode in modes {
            world.source.set(mode);
            eprintln!(
                "{class:?} {mode:?}: {}",
                read(&world, API, Some((100, 200)))
            );
            show(
                &format!("{class:?} {mode:?} asked"),
                &ask(&world, API, Some((0, 50)), Reuse::Shared),
            );
        }
        world.source.set(Mode::Up);
        show(
            &format!("{class:?} shared window"),
            &ask(&world, API, Some((100, 200)), Reuse::Shared),
        );
        show(
            &format!("{class:?} shared whole"),
            &ask(&world, API, None, Reuse::Shared),
        );
        show(
            &format!("{class:?} shared wider"),
            &ask(&world, API, Some((50, 300)), Reuse::Shared),
        );
        if class != Retention::Transient {
            eprintln!("{class:?} n1 stored: {:?}", world.stored("n1"));
        }
        eprintln!("{class:?} source queries: {}", world.source.queries().len());
    }
}

fn later(world: &World, label: &str, resource: &str, window: Option<(u64, u64)>) {
    world.source.set(Mode::Up);
    let before = world.source.queries().len();
    let told = ask(world, resource, window, Reuse::Shared);
    let calls = world.source.queries().len() - before;
    show(
        &format!("{label} later question, {calls} source queries"),
        &told,
    );
}

#[test]
fn the_host_over_each_green_flaw() {
    let durable = |flaw| world(Some(flaw), Retention::Durable, &ROWS);
    let w = durable(Flaw::TruncatedGivenWhole);
    w.source.set(Mode::Cut);
    eprintln!("TruncatedGivenWhole: {}", read(&w, API, None));
    later(&w, "TruncatedGivenWhole", API, None);

    let w = durable(Flaw::LagUnstatedWithNoWindow);
    w.source.set(Mode::Lagging);
    eprintln!("LagUnstatedWithNoWindow: {}", read(&w, API, None));
    later(&w, "LagUnstatedWithNoWindow", API, None);

    let w = world(
        Some(Flaw::LagUnstatedOnAnEmptyView),
        Retention::Durable,
        &[(150, "b;")],
    );
    w.source.set(Mode::Lagging);
    eprintln!(
        "LagUnstatedOnAnEmptyView: {}",
        read(&w, API, Some((100, 200)))
    );
    later(&w, "LagUnstatedOnAnEmptyView", API, Some((100, 200)));

    let w = durable(Flaw::GarbledReadsAsEmpty);
    w.source.set(Mode::Garbled);
    eprintln!("GarbledReadsAsEmpty: {}", read(&w, API, Some((100, 200))));
    later(&w, "GarbledReadsAsEmpty", API, Some((100, 200)));

    let w = durable(Flaw::ReadsByPrefix);
    w.source
        .write("deploys/api-internal", 120, b"secret;".to_vec());
    eprintln!("ReadsByPrefix: {}", read(&w, API, Some((100, 200))));
    eprintln!("ReadsByPrefix n1 stored: {:?}", w.stored("n1"));
    later(&w, "ReadsByPrefix", API, Some((100, 200)));

    let w = durable(Flaw::FoldsCase);
    eprintln!("FoldsCase: {}", read(&w, "Deploys/API", Some((100, 200))));
    eprintln!("FoldsCase n1 stored: {:?}", w.stored("n1"));

    let w = durable(Flaw::TrimsTheReference);
    for round in 1..=9 {
        eprintln!(
            "TrimsTheReference read {round}: {}",
            read(&w, "deploys/api/", Some((100, 200)))
        );
    }
    later(&w, "TrimsTheReference", "deploys/api/", Some((100, 200)));

    let w = durable(Flaw::StopsCallingBehindAnOutage);
    w.source.set(Mode::Down);
    eprintln!("StopsCallingBehindAnOutage down: {}", read(&w, API, None));
    later(&w, "StopsCallingBehindAnOutage", API, None);

    for flaw in [
        None,
        Some(Flaw::RevisionIsConstant),
        Some(Flaw::RevisionNamesTheCall),
    ] {
        let w = world(flaw, Retention::Durable, &ROWS);
        eprintln!("{flaw:?} first: {}", read(&w, API, Some((100, 200))));
        later(
            &w,
            &format!("{flaw:?} no write between"),
            API,
            Some((100, 300)),
        );
        w.source.write(API, 320, b"d;".to_vec());
        later(
            &w,
            &format!("{flaw:?} one write between"),
            API,
            Some((100, 400)),
        );
    }

    let w = world(Some(Flaw::TruncatesLongContent), Retention::Durable, &[]);
    w.source.write(API, 100, vec![b'x'; 5_000]);
    let told = read(&w, API, None);
    eprintln!(
        "TruncatesLongContent: {} bytes in the reading's text",
        told.len()
    );
    eprintln!(
        "TruncatesLongContent n1 stored: {} bytes in its last line",
        w.stored("n1").last().map_or(0, String::len)
    );

    for flaw in [None, Some(Flaw::RevisionIsADigest)] {
        for body in ["a;", "z;"] {
            let w = world(flaw, Retention::ReferenceOnly, &[(100, body)]);
            eprintln!(
                "{flaw:?} notice of {body:?}: {} {:?}",
                read(&w, API, None),
                w.stored("n1")
            );
        }
    }

    let w = durable(Flaw::PartAndLagStatesPartAlone);
    w.source.set(Mode::CutAndLagging);
    show(
        "PartAndLagStatesPartAlone",
        &ask(&w, API, Some((100, 200)), Reuse::Fresh),
    );

    let w = durable(Flaw::ReadsTwice);
    eprintln!(
        "ReadsTwice: {} and {} source queries",
        read(&w, API, None),
        w.source.queries().len()
    );

    for after in [false, true] {
        let (source, clock) = Default::default();
        let make = |source, clock| {
            let connector = connector_wire::connector::SourceConnector::new(source, clock, None);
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
        eprintln!(
            "observed after the reply {after}: {}",
            read(&w, API, Some((0, 2_000)))
        );
        w.source.write(API, 1_200, b"late;".to_vec());
        later(
            &w,
            &format!("observed after the reply {after}"),
            API,
            Some((0, 1_500)),
        );
    }
}
