use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::time::Instant;

use retrieval_port::adapter::Wired;
use retrieval_port::flaw::Flaw;
use retrieval_port::frames::BIND;
use retrieval_port::seeded::principals;
use retrieval_socket::desk::{Desk, list, wall};
use retrieval_socket::relay::{DEAF, Relay};
use retrieval_socket::remote::Remote;
use retrieval_socket::routed::Routed;
use retrieval_socket::scene::{entry, query, told};
use retrieval_socket::served::SILENT;
use retrieval_socket::timed::Timed;
use tod_core::ports::record_store::RecordStore;
use tod_core::ports::retrieval::{Retrieval, Staging};
use tod_kernel::Retriever;
use tod_store_sqlite::SqliteStore;

const DROPPED: &str = "partial [] more=false gaps: notes unavailable dropped";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the test's directory");
    dir
}

struct Pair {
    remote: Remote,
    relay: Relay,
    ports: Arc<Timed>,
    desks: Vec<(Desk, Retriever)>,
}

fn pair(name: &str, relayed: bool) -> Pair {
    let dir = scratch(name);
    let remote = Remote::start(Path::new(env!("CARGO_BIN_EXE_provider")), &dir);
    let relay = Relay::start(Path::new(env!("CARGO_BIN_EXE_relay")), &dir);
    let path = if relayed {
        relay.path.clone()
    } else {
        remote.data()
    };
    let routed = Routed::new(path, Arc::new(wall));
    let ports = Arc::new(Timed::new(Arc::new(Wired::new(routed, Flaw::None))));
    let port: Arc<dyn Retrieval> = ports.clone();
    let people = [(principals()[0], "a"), (principals()[2], "b")];
    let mut desks = Vec::new();
    for (place, (identity, letter)) in people.iter().enumerate() {
        for number in 1..=2 {
            let key = format!("{letter}{number}");
            remote.lay(&Staging::Record(entry(
                *identity,
                "notes",
                &key,
                "qzvkt text",
            )));
        }
        let store = SqliteStore::create(&dir.join(format!("store{place}")), Arc::new(wall));
        let store: Arc<dyn RecordStore> = Arc::new(store.expect("the directory takes a store"));
        let retriever = Retriever::new(Some(port.clone()), list());
        retriever.enable();
        desks.push((
            Desk::new(Some(store), &[*identity], 7 + place as u64),
            retriever,
        ));
    }
    Pair {
        remote,
        relay,
        ports,
        desks,
    }
}

fn round(pair: &mut Pair, deadlines: [u64; 2]) -> Vec<(String, u128, u64)> {
    let (barrier, ports) = (Barrier::new(2), pair.ports.clone());
    std::thread::scope(|scope| {
        let calls = pair.desks.iter_mut().zip(deadlines);
        let threads = calls.map(|((desk, retriever), deadline)| {
            let (barrier, ports) = (&barrier, &ports);
            scope.spawn(move || {
                let asked = query("qzvkt", 8, deadline, &["notes"]);
                barrier.wait();
                let began = Instant::now();
                let result = desk.gather(retriever, 0, &asked);
                (told(&result), began.elapsed().as_millis(), ports.taken().1)
            })
        });
        let threads: Vec<_> = threads.collect();
        let joined = threads.into_iter().map(|thread| thread.join());
        joined.map(|row| row.expect("the thread ends")).collect()
    })
}

#[test]
fn two_calls_at_once_each_return_their_own_items() {
    let mut pair = pair("own", false);
    for _ in 0..50 {
        let rows = round(&mut pair, [200, 200]);
        assert_eq!(rows[0].0, "whole [notes:a1@r1,notes:a2@r1] more=false");
        assert_eq!(rows[1].0, "whole [notes:b1@r1,notes:b2@r1] more=false");
    }
}

#[test]
fn a_short_call_beside_a_long_call_returns_by_its_own_deadline() {
    let mut pair = pair("short", false);
    let (mut furthest, mut slowest) = (0, 0);
    for _ in 0..6 {
        (0..2).for_each(|_| pair.remote.arm(SILENT, BIND, 0));
        let rows = round(&mut pair, [300, 20]);
        assert_eq!((rows[0].0.as_str(), rows[1].0.as_str()), (DROPPED, DROPPED));
        assert!(rows[0].1 >= 300, "the long call waits: {} ms", rows[0].1);
        let past = rows[1].2;
        assert!(past < 130_000, "the short call: a port call {past} us past");
        (furthest, slowest) = (furthest.max(past), slowest.max(rows[1].1));
    }
    eprintln!(
        "short: the furthest port call {furthest} us past its deadline; the longest gather {slowest} ms of 20"
    );
}

#[test]
fn behind_a_relay_that_stops_reading_each_call_ends_near_its_deadline_and_a_later_pair_is_whole() {
    let mut pair = pair("deaf", true);
    pair.relay.arm(DEAF, 0, 0);
    let (mut whole, mut furthest, mut slowest) = (0, 0, 0);
    for _ in 0..160 {
        let rows = round(&mut pair, [20, 20]);
        for (told, ms, past) in &rows {
            assert!(
                *past < 130_000,
                "a port call {past} us past its deadline: {told}"
            );
            (furthest, slowest) = (furthest.max(*past), slowest.max(*ms));
        }
        whole += usize::from(rows.iter().all(|(told, _, _)| told.starts_with("whole")));
    }
    eprintln!(
        "deaf pair: the furthest port call {furthest} us past its deadline; the longest gather {slowest} ms of 20"
    );
    assert!(whole >= 10, "{whole} whole pairs behind the full buffer");
}
