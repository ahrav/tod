use std::fs;
use std::io::ErrorKind;
use std::path::Path;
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

fn log_len(dir: &Path) -> u64 {
    match fs::metadata(dir.join(format!("{FILE_NAME}-wal"))) {
        Ok(found) => found.len(),
        Err(error) if error.kind() == ErrorKind::NotFound => 0,
        Err(error) => panic!("read the log's metadata: {error}"),
    }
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
    let cut = log_len(&dir);
    assert_eq!(cut, 0, "the clean close leaves no bytes in the log");
    let child = Child::spawn(TEST, ROLE, seed, scratch.path());
    assert_eq!(child.line(SITE), "committed true", "the child commits");
    assert_eq!(child.kill(SITE), 1, "the child is killed at {SITE}");
    assert!(
        log_len(&dir) > cut,
        "the killed writer's commit stands in the log"
    );
    let store = SqliteStore::open(&dir, clock()).expect("open beside the killed writer's log");
    let emptied =
        fs::symlink_metadata(dir.join(format!("{FILE_NAME}-wal"))).map(|found| found.len());
    assert_eq!(
        emptied.ok(),
        Some(0),
        "the open emptied the killed writer's log"
    );
    let image = scratch.store("image");
    harness::owner_dir(&image);
    let main = fs::read(dir.join(FILE_NAME)).expect("read the store file");
    harness::owner_file(&image.join(FILE_NAME), &main);
    let mut tail = fs::read(dir.join(format!("{FILE_NAME}-wal"))).unwrap_or_default();
    tail.truncate(usize::try_from(cut).expect("a length that fits usize"));
    harness::owner_file(&image.join(format!("{FILE_NAME}-wal")), &tail);
    let imaged = SqliteStore::open(&image, clock()).expect("the image opens");
    let key = record(seed, 2).key();
    for (name, handle) in [("the image", &imaged), ("the handle", &store)] {
        let held = handle.get(&key).expect("get");
        assert!(held.is_some(), "{name} reads the child's record");
    }
    drop((imaged, store));
    scratch.remove();
}
