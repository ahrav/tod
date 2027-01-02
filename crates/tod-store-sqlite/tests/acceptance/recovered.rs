use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{CompartmentId, ScopeId, Subject, SubjectId, SubjectKind, Timestamp};
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore, system_clock};

use crate::harness::{self, Child};

const CASE: &str = "open_rests_on_a_killed_writer_s_log";
pub const TEST: &str = "acceptance::p1::open_rests_on_a_killed_writer_s_log::kills_the_writer";
const ROLE: &str = "recovered writer";
const AT: u64 = 1_700_000_000_000;
const SITE: &str = "the child's commit";

fn clock() -> HostClock {
    Arc::new(system_clock)
}

fn record(seed: u64, number: u128) -> Record {
    let at = Timestamp::from_millis(AT);
    let scope = ScopeId::mint(at, u128::from(seed) << 32).expect("an id time inside the id range");
    let draw = (u128::from(seed) << 32) | number;
    let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
    let kind = SubjectKind::new("finding").expect("a valid label");
    Record::Subject(Subject::new(id, kind, scope, CompartmentId::of(scope), at))
}

fn put(record: Record) -> Transaction {
    Transaction::new().put(record, Expect::Absent)
}

fn log_len(dir: &Path) -> Option<u64> {
    match fs::symlink_metadata(dir.join(format!("{FILE_NAME}-wal"))) {
        Ok(found) => Some(found.len()),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => panic!("read the log's metadata: {error}"),
    }
}

fn read_live(path: &Path) -> Vec<u8> {
    let child = Command::new("cat")
        .arg(path)
        .output()
        .expect("read the live file in another process");
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
    child.stdout
}

fn child(role: &str, seed: u64) -> ! {
    assert_eq!(role, ROLE, "the child's role");
    let dir = harness::child_dir().join("store");
    harness::plain_store_files(&dir);
    let store = SqliteStore::open(&dir, clock()).expect("the child opens the store");
    let landed = store.commit(put(record(seed, 2)));
    harness::report(&format!("committed {}", landed.is_ok()));
    harness::block()
}

pub fn case() {
    let seed = harness::seed();
    if let Some(role) = harness::role() {
        child(&role, seed);
    }
    let mut scratch = harness::case_dir(CASE, seed);
    let dir = scratch.store("store");
    let store = SqliteStore::create(&dir, clock()).expect("create");
    store
        .commit(put(record(seed, 1)))
        .expect("commit one record");
    drop(store);
    let cut = log_len(&dir).unwrap_or(0);
    assert_eq!(cut, 0, "the clean close leaves no bytes in the log");
    let child = Child::spawn(TEST, ROLE, seed, scratch.path());
    assert_eq!(child.line(SITE), "committed true", "the child commits");
    assert_eq!(child.kill(SITE), 1, "the child is killed at {SITE}");
    assert!(
        log_len(&dir) > Some(cut),
        "the killed writer's commit stands in the log"
    );
    let store = SqliteStore::open(&dir, clock()).expect("open beside the killed writer's log");
    assert_eq!(
        log_len(&dir),
        Some(0),
        "the open emptied the killed writer's log"
    );
    let image = scratch.store("image");
    harness::owner_dir(&image);
    let main = read_live(&dir.join(FILE_NAME));
    harness::owner_file(&image.join(FILE_NAME), &main);
    harness::owner_file(&image.join(format!("{FILE_NAME}-wal")), &[]);
    let imaged = SqliteStore::open(&image, clock()).expect("the image opens");
    let key = record(seed, 2).key();
    for (name, handle) in [("the image", &imaged), ("the handle", &store)] {
        let held = handle.get(&key).expect("get");
        assert!(held.is_some(), "{name} reads the child's record");
    }
    drop((imaged, store));
    scratch.remove();
}

#[cfg(target_os = "linux")]
#[test]
fn a_handle_of_open_reads_its_transaction_state_with_no_mutex_of_the_engine() {
    use rusqlite::{Connection, OpenFlags};
    use tod_core::ports::record_store::CommitError;

    use crate::engine_mutex;

    let seed = harness::seed();
    let mut scratch = harness::case_dir("opened-handle-mutex", seed);
    let dir = scratch.store("store");
    drop(SqliteStore::create(&dir, clock()).expect("create"));
    let twice = || put(record(seed, 1)).put(record(seed, 1), Expect::Absent);
    let entries = || engine_mutex::entries().expect("the count stands on a Linux target");
    let opened = SqliteStore::open(&dir, clock()).expect("open");
    let entered = entries();
    let refused = opened.commit(twice());
    assert_eq!(
        (refused, entries() - entered),
        (Err(CommitError::Invalid), 0),
        "the handle that open returns refuses an invalid commit behind a read of its transaction state"
    );
    drop(opened);
    let flags = (OpenFlags::default() - OpenFlags::SQLITE_OPEN_NO_MUTEX)
        | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
    let connection = Connection::open_with_flags(dir.join(FILE_NAME), flags)
        .expect("a connection with the engine's mutex");
    let adopted = SqliteStore::from_connection(connection, clock()).expect("adopt");
    let entered = entries();
    let refused = adopted.commit(twice());
    assert_eq!(refused, Err(CommitError::Invalid), "the adopted handle");
    assert!(
        entries() > entered,
        "the same read enters the mutex of a connection that has one"
    );
    drop(adopted);
    scratch.remove();
}
