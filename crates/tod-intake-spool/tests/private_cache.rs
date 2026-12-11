//! This binary holds one case, because the case turns on the engine's shared cache for the whole process.
//! Connections that take the process's default then share one cache and its table locks on a file.

#[path = "support/scratch.rs"]
mod scratch;

use std::path::Path;

use rusqlite::{Connection, OpenFlags, params};
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId, Timestamp};
use tod_intake_spool::{FILE_NAME, IntakeSpool};

use scratch::Scratch;

const NOW: u64 = 1_790_000_000_000;
const BASE: u64 = NOW << 20;

/// A peer on the process's default cache writes a source row and holds its transaction open. A handle on a
/// private cache reads the committed state through the write-ahead log. A connection on the shared cache
/// meets the peer's table lock, which the engine answers at once with code 262.
#[test]
fn a_handle_keeps_a_private_cache_where_the_process_turned_the_shared_cache_on() {
    // SAFETY: `sqlite3_enable_shared_cache` takes an integer and sets a flag of the engine that each later
    // open reads. The call is this binary's first use of the engine, and the binary holds this one case.
    let status = unsafe { rusqlite::ffi::sqlite3_enable_shared_cache(1) };
    assert_eq!(status, 0, "the engine turns the shared cache on");
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "private-cache");
    let dir = case.spool("spool");
    let created = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
    let opened = IntakeSpool::open(&dir).expect("open");
    let name = SourceId::new("producer").expect("a source");
    let at = |value| Position::new(value).expect("a position above 0");
    let arrival = Arrival::new(
        DeliveryKey::new("a").expect("a key"),
        EventKind::new("failure-bundle").expect("a kind"),
        Vec::new(),
        b"bytes".to_vec(),
    );
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let open = || Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("open a peer");
    let (peer, second) = (open(), open());
    peer.execute_batch("BEGIN IMMEDIATE").expect("begin");
    peer.execute(
        "INSERT INTO source (name, last, acked) VALUES (?1, ?2 + 1, ?2)",
        params![name.as_str().as_bytes(), i64::try_from(BASE).expect("fits")],
    )
    .expect("write a source row and keep the transaction open");
    // The control: a second connection on the default cache shares the peer's cache and meets its table lock.
    let locked = second
        .query_row("SELECT count(*) FROM source", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect_err("the shared cache is on");
    assert_eq!(
        locked.sqlite_error().map(|error| error.extended_code),
        Some(262),
        "a connection on the shared cache meets the peer's table lock"
    );
    drop(second);
    for (what, handle) in [("create", &created), ("open", &opened)] {
        assert_eq!(
            (handle.last(&name), handle.acked(&name)),
            (Ok(at(BASE)), Ok(at(BASE))),
            "a handle of {what} reads the committed positions beside the peer's open write"
        );
        let batch = handle.read(&name, Position::START, 4).expect("read");
        assert_eq!(batch.arrivals(), [], "a handle of {what} reads no delivery");
    }
    peer.execute_batch("ROLLBACK").expect("release the lock");
    drop(peer);
    assert_eq!(
        created.append(&name, &arrival),
        Ok(at(BASE + 1)),
        "the first handle goes on"
    );
    let batch = opened.read(&name, Position::START, 4).expect("read");
    assert_eq!(
        batch.arrivals(),
        [arrival],
        "the second handle reads the delivery"
    );
    drop((created, opened));
    case.remove();
}
