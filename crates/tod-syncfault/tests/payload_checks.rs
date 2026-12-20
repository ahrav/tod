//! The cases check that `check` and `pass check` compare the stored record or delivery with the workload's.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, DeliveryKey, EventKind, ScopeId, SourceId, Subject, SubjectId, SubjectKind,
    Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::SqliteStore;

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");
const AT: u64 = 1_700_000_000_000;

fn harness(args: &[&str]) -> String {
    let output = Command::new(EXE)
        .args(args)
        .output()
        .expect("start the harness");
    assert!(
        output.status.success(),
        "{args:?} ended with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn text(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}

fn world(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    harness(&["scratch", text(&dir)]);
    dir.join("world")
}

/// `appended` returns the position of one delivery with `key` and `payload` in a new spool under `world`.
fn appended(world: &Path, key: &str, payload: Vec<u8>) -> u64 {
    let spool = IntakeSpool::create(&world.join("spool"), Timestamp::from_millis(AT))
        .expect("create the spool");
    let key = DeliveryKey::new(key).expect("a valid key");
    let kind = EventKind::new("note").expect("a valid kind");
    let source = SourceId::new("feed").expect("a valid source");
    let arrival = Arrival::new(key, kind, Vec::new(), payload);
    let at = spool
        .append(&source, &arrival)
        .expect("append the delivery");
    at.get()
}

fn spool_check(name: &str, payload: Vec<u8>) -> String {
    let world = world(name);
    let at = appended(&world, "a7", payload);
    let acks = world.with_file_name("acks");
    fs::write(&acks, format!("first\tput\ta7\tOK\t{at}\n")).expect("write the acks");
    harness(&["check", "spool", text(&world), text(&acks)])
}

#[test]
fn check_reads_an_append_with_the_workloads_payload_as_present() {
    let printed = spool_check("payload-spool-same", vec![7; 200]);
    assert!(printed.contains("first\ta7\tPRESENT"), "{printed}");
}

#[test]
fn check_reads_an_append_with_another_payload_at_its_key_and_position_as_absent() {
    let printed = spool_check("payload-spool-other", vec![8; 200]);
    assert!(printed.contains("first\ta7\tABSENT"), "{printed}");
}

fn pass_payload(n: usize) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..3_000)
        .map(|at| ((at * 31 + n * 7) % 251) as u8)
        .collect();
    bytes[..8].copy_from_slice(&(n as u64).to_le_bytes());
    bytes
}

fn spool_pass(name: &str, payload: Vec<u8>) -> String {
    let world = world(name);
    appended(&world, "p5", payload);
    let log = world.with_file_name("log");
    fs::write(&log, "C\t5\tOK\n").expect("write the log");
    harness(&["pass", "check", "spool", text(&world), text(&log)])
}

#[test]
fn pass_check_reads_an_append_with_the_workloads_payload_as_present() {
    let printed = spool_pass("payload-pass-same", pass_payload(5));
    assert!(printed.contains("SUM\tacked=1\tabsent=0"), "{printed}");
}

#[test]
fn pass_check_reads_an_append_with_another_payload_at_its_key_as_absent() {
    let printed = spool_pass("payload-pass-other", pass_payload(6));
    assert!(printed.contains("SUM\tacked=1\tabsent=1"), "{printed}");
}

fn record_check(name: &str, label: &str) -> String {
    let world = world(name);
    let at = Timestamp::from_millis(AT);
    let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
    let id = SubjectId::mint(at, 5).expect("an id time inside the id range");
    let kind = SubjectKind::new(label).expect("a valid label");
    let subject = Subject::new(id, kind, scope, CompartmentId::of(scope), at);
    let clock = Arc::new(tod_store_sqlite::system_clock);
    let store = SqliteStore::create(&world.join("records"), clock).expect("create the store");
    let put = Transaction::new().put(Record::Subject(subject), Expect::Absent);
    store.commit(put).expect("commit the record");
    drop(store);
    let acks = world.with_file_name("acks");
    fs::write(&acks, "first\tput\tr5\tOK\t\n").expect("write the acks");
    harness(&["check", "records", text(&world), text(&acks)])
}

#[test]
fn check_reads_a_record_with_the_workloads_content_as_present() {
    let printed = record_check("payload-record-same", "finding");
    assert!(printed.contains("first\tr5\tPRESENT"), "{printed}");
}

#[test]
fn check_reads_a_record_with_another_content_at_its_key_as_absent() {
    let printed = record_check("payload-record-other", "other");
    assert!(printed.contains("first\tr5\tABSENT"), "{printed}");
}

#[test]
fn the_blob_workload_stores_one_payload_for_each_put() {
    let world = world("payload-blob-each");
    let log = world.with_file_name("log");
    harness(&["pass", "puts", "blobs", text(&world), text(&log), "260"]);
    let files = fs::read_dir(world.join("blobs")).expect("read the blob store's root");
    let file = files
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ending| ending == "db"))
        .expect("the compartment's file");
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let connection = rusqlite::Connection::open_with_flags(&file, flags).expect("open the file");
    let rows: i64 = connection
        .query_one("SELECT count(*) FROM blob", [], |row| row.get(0))
        .expect("count the payloads");
    assert_eq!(rows, 260, "260 puts store 260 payloads");
}
