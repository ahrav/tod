//! The test compares SQLite VM step counts for `adopt`, `put`, and `get` across two roots with different
//! payload counts, allowing a difference of at most `SLACK` steps per call.

#[path = "support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, OpenFlags};
use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

use crate::scratch::Scratch;

const FILL: usize = 300;
const SLACK: u64 = 64;
const LAST: &[u8] = b"the last payload of the fill";
const FRESH: &[u8] = b"a payload no root holds";
const ABSENT: &[u8] = b"a payload no call stores";

fn payload(n: usize) -> Vec<u8> {
    format!("payload-{n:08}").into_bytes()
}

fn file_of(root: &Path, at: CompartmentId) -> PathBuf {
    let hex: String = at
        .scope()
        .to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    root.join(hex + ".db")
}

/// Counts the connection's progress callbacks at period 1: about one per virtual-machine step.
fn counted(path: &Path) -> (Connection, Arc<AtomicU64>) {
    let mut connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .expect("open a compartment's file");
    let operations = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&operations);
    let count = move || {
        counter.fetch_add(1, Ordering::Relaxed);
        false
    };
    connection
        .progress_handler(1, Some(count))
        .expect("install the progress handler");
    (connection, operations)
}

fn filled(dir: &Scratch, name: &str, at: CompartmentId, count: usize) -> PathBuf {
    let root = dir.made_dir(dir.join(name));
    dir.made_file(root.join("LAYOUT"));
    dir.made_database(file_of(&root, at));
    let store = FsBlobStore::create(&root, Durability::NoSync).expect("create a store");
    dir.made_dir(&root);
    for n in 0..count {
        let bytes = payload(n);
        assert_eq!(store.put(at, &bytes), Ok(ContentHash::of(&bytes)));
    }
    assert_eq!(store.put(at, LAST), Ok(ContentHash::of(LAST)));
    root
}

fn measure(root: &Path, at: CompartmentId) -> (Vec<u64>, u64) {
    let store = FsBlobStore::open(root).expect("open the store");
    let (connection, operations) = counted(&file_of(root, at));
    let mut costs = Vec::new();
    let mut cost = || costs.push(operations.swap(0, Ordering::Relaxed));
    store.adopt(at, connection).expect("adopt the connection");
    cost();
    let first = payload(0);
    for bytes in [LAST, &first, FRESH, FRESH] {
        assert_eq!(store.put(at, bytes), Ok(ContentHash::of(bytes)));
        cost();
    }
    for bytes in [LAST, &first, FRESH] {
        let stored = store.get(at, &ContentHash::of(bytes));
        assert_eq!(stored, Ok(Some(bytes.to_vec())));
        cost();
    }
    assert_eq!(store.get(at, &ContentHash::of(ABSENT)), Ok(None));
    cost();
    assert_eq!(store.fault(), None, "the handle stays usable");
    drop(store);
    let (reader, operations) = counted(&file_of(root, at));
    let rows: i64 = reader
        .query_row("SELECT sum(length(hash) = 32) FROM blob", [], |row| {
            row.get(0)
        })
        .expect("read every row");
    assert!(rows > 2, "the control read crosses the fill");
    (costs, operations.load(Ordering::Relaxed))
}

const CALLS: [&str; 9] = [
    "adopt",
    "put of the last stored payload",
    "put of the first stored payload",
    "put of a new payload",
    "put of that payload again",
    "get of the last stored payload",
    "get of the first stored payload",
    "get of the new payload",
    "get of an absent payload",
];

/// `LAST` is the last row of each fill, so a search in insertion order visits every earlier payload before
/// it matches. The control read verifies that `SLACK` is small enough to detect a full-table scan.
#[test]
fn a_call_costs_alike_after_ten_times_the_payloads() {
    let dir = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "blob-cost", None);
    let at = CompartmentId::of(
        ScopeId::mint(Timestamp::from_millis(9), 41).expect("time 9 lies inside the id range"),
    );
    let (a, b) = (
        filled(&dir, "a", at, FILL),
        filled(&dir, "b", at, 10 * FILL),
    );
    let (short, long) = (measure(&a, at), measure(&b, at));
    assert_eq!(short.0.len(), CALLS.len(), "root A costs each call");
    assert_eq!(long.0.len(), CALLS.len(), "root B costs each call");
    let mut grown = Vec::new();
    for (name, (a, b)) in CALLS.iter().zip(short.0.iter().zip(&long.0)) {
        println!("blob_cost: {name}: {a} steps on A, {b} on B");
        assert!(*a > 0 && *b > 0, "{name} costs engine steps: {a}, {b}");
        if a.abs_diff(*b) > SLACK {
            grown.push(format!("{name}: {a}, {b}"));
        }
    }
    assert!(
        grown.is_empty(),
        "each call costs alike after ten times the payloads: {grown:?}"
    );
    println!(
        "blob_cost: read of every row: {} steps on A, {} on B",
        short.1, long.1
    );
    assert!(
        long.1 > short.1 + SLACK,
        "a read of every row grows past the slack with the payloads: {} against {}",
        long.1,
        short.1
    );
    dir.finish();
}
