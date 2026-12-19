//! The test compares SQLite VM step counts for the spool's calls across two spools with different delivery
//! counts, allowing a difference of at most `SLACK` steps per call.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::ports::intake::Intake;
use tod_core::records::{Position, SourceId, Timestamp};

use super::{BASE, NOW, Scratch, arrival, at, case, source};
use crate::{IntakeSpool, connect};

const FILL: u64 = 200;
const CHUNK: u64 = 4;
const SLACK: u64 = 64;

fn batch(spool: &IntakeSpool, sql: &str) {
    let slot = spool.lock();
    let connection = slot.as_ref().expect("a live connection");
    connection.execute_batch(sql).expect("run the statement");
}

fn filled(case: &mut Scratch, name: &str, count: u64) -> PathBuf {
    let dir = case.spool(name);
    let spool = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
    batch(&spool, "PRAGMA synchronous = OFF");
    for n in 1..=count {
        for name in ["source-a", "source-b"] {
            let appended = spool.append(&source(name), &arrival(&format!("key-{n:08}")));
            assert_eq!(appended, Ok(at(BASE + n)));
        }
    }
    batch(&spool, "PRAGMA synchronous = FULL");
    dir
}

fn opened(dir: &Path) -> (IntakeSpool, Arc<AtomicU64>) {
    let operations = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&operations);
    let counting = move |path: &Path| {
        let mut connection = connect(path)?;
        let counter = Arc::clone(&counter);
        let count = move || {
            counter.fetch_add(1, Ordering::Relaxed);
            false
        };
        connection
            .progress_handler(1, Some(count))
            .expect("install the progress handler");
        Ok(connection)
    };
    let hold = |dir: &Path| File::open(dir);
    let spool = IntakeSpool::enter(dir, counting, hold, &File::sync_all).expect("open");
    (spool, operations)
}

fn read(spool: &IntakeSpool, source: &SourceId, after: u64, rows: u64) {
    let from = if after == 0 {
        Position::START
    } else {
        at(BASE + after)
    };
    let chunk = usize::try_from(CHUNK).expect("a small chunk");
    let batch = spool.read(source, from, chunk).expect("the read answers");
    assert_eq!(batch.arrivals().len() as u64, rows, "the read's rows");
}

const CALLS: [&str; 13] = [
    "open",
    "read of the first chunk",
    "read of the last chunk",
    "read past the last delivery",
    "last",
    "acked",
    "left",
    "last of an unknown source",
    "append",
    "ack of the first chunk",
    "ack of that chunk again",
    "read of the first chunk behind the ack",
    "read of the other source's first chunk",
];

fn measure(dir: &Path, count: u64) -> (Vec<u64>, u64) {
    let (spool, operations) = opened(dir);
    let mut costs = Vec::new();
    let mut cost = || costs.push(operations.swap(0, Ordering::Relaxed));
    cost();
    let (a, b, unknown) = (source("source-a"), source("source-b"), source("source-c"));
    read(&spool, &a, 0, CHUNK);
    cost();
    read(&spool, &a, count - CHUNK, CHUNK);
    cost();
    read(&spool, &a, count, 0);
    cost();
    assert_eq!(spool.last(&a), Ok(at(BASE + count)));
    cost();
    assert_eq!(spool.acked(&a), Ok(at(BASE)));
    cost();
    assert_eq!(spool.left(&a), Ok((1 << 20) - count));
    cost();
    assert_eq!(spool.last(&unknown), Ok(at(BASE)));
    cost();
    let appended = spool.append(&a, &arrival("key-new"));
    assert_eq!(appended, Ok(at(BASE + count + 1)));
    cost();
    for _ in 0..2 {
        assert_eq!(spool.ack(&a, at(BASE + CHUNK)), Ok(()));
        cost();
    }
    assert_eq!(spool.acked(&a), Ok(at(BASE + CHUNK)));
    operations.store(0, Ordering::Relaxed);
    read(&spool, &a, 0, CHUNK);
    cost();
    read(&spool, &b, 0, CHUNK);
    cost();
    let slot = spool.lock();
    let connection = slot.as_ref().expect("a live connection");
    let rows: i64 = connection
        .query_row("SELECT sum(length(key) > 0) FROM delivery", [], |row| {
            row.get(0)
        })
        .expect("read every delivery");
    assert!(rows > 2, "the control read crosses the fill");
    (costs, operations.load(Ordering::Relaxed))
}

/// The control read verifies that `SLACK` is small enough to detect a full-table scan.
#[test]
fn a_call_costs_alike_after_ten_times_the_deliveries() {
    let mut case = case("cost");
    let mut measured = Vec::new();
    for (name, count) in [("a", FILL), ("b", 10 * FILL)] {
        let dir = filled(&mut case, name, count);
        measured.push(measure(&dir, count));
    }
    let (short, long) = (&measured[0], &measured[1]);
    assert_eq!(short.0.len(), CALLS.len(), "spool A costs each call");
    assert_eq!(long.0.len(), CALLS.len(), "spool B costs each call");
    let mut grown = Vec::new();
    for (name, (a, b)) in CALLS.iter().zip(short.0.iter().zip(&long.0)) {
        println!("spool_cost: {name}: {a} steps on A, {b} on B");
        assert!(*a > 0 && *b > 0, "{name} costs engine steps: {a}, {b}");
        if a.abs_diff(*b) > SLACK {
            grown.push(format!("{name}: {a}, {b}"));
        }
    }
    assert!(
        grown.is_empty(),
        "each call costs alike after ten times the deliveries: {grown:?}"
    );
    println!(
        "spool_cost: read of every delivery: {} steps on A, {} on B",
        short.1, long.1
    );
    assert!(
        long.1 > short.1 + SLACK,
        "a read of every delivery grows past the slack: {} against {}",
        long.1,
        short.1
    );
    case.remove();
}
