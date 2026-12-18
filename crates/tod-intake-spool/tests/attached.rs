//! These cases run the first `IntakeSpool::open` beside an idle SQLite connection of the same process and beside
//! a plain SQLite reader in another process. Both stand apart from the graded filters.

#[path = "support/kill.rs"]
mod kill;
#[path = "support/scratch.rs"]
mod scratch;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId, Timestamp};
use tod_intake_spool::{IntakeSpool, OpenError};

use kill::Child;
use scratch::Scratch;

const NOW: u64 = 1_790_000_000_000;
const IDLE: &str = "an_idle_connection_leaves_the_first_handle_on_the_shared_index";
const READER: &str = "a_first_open_beside_another_process_reader_answers_within_its_bound";
const PRODUCER: &str = "an_open_beside_a_producer_of_another_process_joins_and_runs_no_step";

fn source() -> SourceId {
    SourceId::new("producer").expect("a source")
}

fn arrival(key: &str) -> Arrival {
    Arrival::new(
        DeliveryKey::new(key).expect("a key"),
        EventKind::new("failure-bundle").expect("a kind"),
        Vec::new(),
        key.as_bytes().to_vec(),
    )
}

fn keys(handle: &IntakeSpool) -> String {
    let batch = handle.read(&source(), Position::START, 8).expect("read");
    let keys: Vec<&str> = batch.arrivals().iter().map(|a| a.key().as_str()).collect();
    keys.join(",")
}

/// `plain` models an independent SQLite client: the default VFS and no busy timeout.
fn plain(dir: &Path) -> Connection {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(dir.join("spool.db"), flags).expect("open the file")
}

/// `keeper` holds a handle, `peer` reads, appends and reads again, and `plain` reads once.
fn child() -> ! {
    let dir = kill::dir();
    match kill::role().as_deref() {
        Some("keeper") => {
            let _handle = IntakeSpool::open(&dir).expect("open");
            kill::report("held");
            kill::block();
        }
        Some("peer") => {
            let handle = IntakeSpool::open(&dir).expect("open");
            kill::report(&keys(&handle));
            handle.append(&source(), &arrival("c")).expect("append");
            kill::report(&keys(&handle));
            kill::block();
        }
        Some("plain") => {
            let connection = plain(&dir);
            let count: i64 = connection
                .query_row("SELECT count(*) FROM delivery", [], |row| row.get(0))
                .expect("read once");
            kill::report(&count.to_string());
            kill::block();
        }
        role => panic!("no child role {role:?}"),
    }
}

/// `hot_spool` leaves one delivery in the log's frames: a keeper child holds the last handle when the creator
/// closes, and SIGKILL ends the keeper before its own close.
fn hot_spool(case: &mut Scratch, test: &str) -> PathBuf {
    let dir = case.spool("spool");
    let created = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
    created.append(&source(), &arrival("a")).expect("append");
    let keeper = Child::spawn(test, "keeper", kill::seed(), &dir);
    assert_eq!(keeper.line("the keeper's open"), "held");
    drop(created);
    keeper.kill("the keeper's hold");
    let log = std::fs::metadata(dir.join("spool.db-wal")).expect("read the log's length");
    assert!(log.len() > 0, "the log holds frames");
    dir
}

/// The directory's names with the bytes of each file.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("list the spool")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let name = entry.file_name().to_string_lossy().into_owned();
            (name, std::fs::read(entry.path()).expect("read the entry"))
        })
        .collect();
    entries.sort();
    entries
}

#[test]
fn an_idle_connection_leaves_the_first_handle_on_the_shared_index() {
    if kill::role().is_some() {
        child();
    }
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "attached-idle");
    let dir = hot_spool(&mut case, IDLE);
    let idle = plain(&dir);
    let first = IntakeSpool::open(&dir).expect("the first handle opens beside the idle connection");
    first.append(&source(), &arrival("b")).expect("append");
    let peer = Child::spawn(IDLE, "peer", kill::seed(), &dir);
    assert_eq!(
        peer.line("the peer's first read"),
        "a,b",
        "the peer reads the first handle's append"
    );
    assert_eq!(peer.line("the peer's append"), "a,b,c");
    assert_eq!(
        keys(&first),
        "a,b,c",
        "the first handle reads the peer's append"
    );
    let count: i64 = idle
        .query_row("SELECT count(*) FROM delivery", [], |row| row.get(0))
        .expect("read");
    assert_eq!(count, 3, "the idle connection reads every append");
    peer.finish("the peer's end");
    drop((first, idle));
    let cold = IntakeSpool::open(&dir).expect("a cold reopen");
    assert_eq!(
        keys(&cold),
        "a,b,c",
        "every append stands after a cold reopen"
    );
    drop(cold);
    case.remove();
}

#[test]
fn a_first_open_beside_another_process_reader_answers_within_its_bound() {
    if kill::role().is_some() {
        child();
    }
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "attached-reader");
    let dir = hot_spool(&mut case, READER);
    let reader = Child::spawn(READER, "plain", kill::seed(), &dir);
    assert_eq!(
        reader.line("the reader's read"),
        "1",
        "the reader reads the delivery"
    );
    let before = snapshot(&dir);
    let started = Instant::now();
    let answer = IntakeSpool::open(&dir).map(drop);
    let took = started.elapsed();
    assert_eq!(
        answer,
        Err(OpenError::Failed {
            step: "read the application id, the layout number and the base",
            code: 5,
        }),
        "the first open answers the engine's busy code while the reader holds the file"
    );
    assert!(
        took >= Duration::from_secs(5) && took < Duration::from_secs(10),
        "the answer comes once the five-second busy timeout has passed and within its bound: {took:?}"
    );
    assert_eq!(
        snapshot(&dir),
        before,
        "the refused open changes no name or byte"
    );
    reader.finish("the reader's end");
    let handle = IntakeSpool::open(&dir).expect("open once the reader has left");
    assert_eq!(keys(&handle), "a", "the delivery stands");
    drop(handle);
    case.remove();
}

#[test]
fn an_open_beside_a_producer_of_another_process_joins_and_runs_no_step() {
    if kill::role().is_some() {
        child();
    }
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "attached-producer");
    let dir = case.spool("spool");
    let created = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
    created.append(&source(), &arrival("a")).expect("append");
    drop(created);
    let producer = Child::spawn(PRODUCER, "peer", kill::seed(), &dir);
    assert_eq!(
        producer.line("the producer's first read"),
        "a",
        "the producer opens the spool"
    );
    assert_eq!(
        producer.line("the producer's append"),
        "a,c",
        "the producer appends once and stands"
    );
    let stored = || {
        let named = |(name, _): &(String, Vec<u8>)| name == "spool.db" || name == "spool.db-wal";
        snapshot(&dir).into_iter().filter(named).collect::<Vec<_>>()
    };
    let lengths = |files: &[(String, Vec<u8>)]| {
        let each = |(name, bytes): &(String, Vec<u8>)| (name.clone(), bytes.len());
        files.iter().map(each).collect::<Vec<_>>()
    };
    let before = stored();
    assert!(
        before
            .iter()
            .any(|(name, bytes)| name == "spool.db-wal" && !bytes.is_empty()),
        "the log holds the producer's frames"
    );
    let wal = std::fs::File::open(dir.join("spool.db-wal")).expect("open the producer's log");
    let past = std::time::UNIX_EPOCH + Duration::from_secs(1 << 30);
    wal.set_modified(past)
        .expect("set the log's modification time");
    let joined = IntakeSpool::open(&dir).expect("the open beside the producer");
    assert_eq!(
        wal.metadata()
            .and_then(|m| m.modified())
            .expect("read the log's modification time"),
        past,
        "the join must not rewrite even identical log bytes"
    );
    let after = stored();
    assert_eq!(
        (lengths(&after), after == before),
        (lengths(&before), true),
        "beside a producer of another process that keeps the spool open behind one append, the open joins and \
         runs no step: the spool's file and its log keep their lengths and their bytes"
    );
    assert_eq!(
        keys(&joined),
        "a,c",
        "the joining handle reads the producer's append"
    );
    producer.finish("the producer's end");
    drop(joined);
    case.remove();
}
