//! The cases check which engine check reports a record store whose index lacks a row.
//!
//! `damaged` writes the first cancel's store image with the `record_claimable_from` root page from the second
//! cancel. The table then holds the child task as claimable, and the index holds no entry for it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use rusqlite::Connection;
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{Task, TaskId, TaskState};
use tod_store_sqlite::SqliteStore;

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");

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

fn cancel(store: &SqliteStore, pick: impl Fn(&Task) -> bool) {
    let tasks = store.scan(RecordKind::Task).expect("scan the tasks");
    let found = tasks.iter().find_map(|row| match row.record() {
        Record::Task(task) if pick(task) => Some((task.clone(), row.version())),
        _ => None,
    });
    let (mut task, version) = found.expect("the fixture's task");
    task.state = TaskState::Cancelled;
    let put = Transaction::new().put(Record::Task(task), Expect::Version(version));
    store.commit(put).expect("commit the cancel");
}

fn text(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}

fn damaged(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    harness(&["scratch", text(&dir)]);
    let root = dir.join("world/root");
    let printed = harness(&["root", text(&root)]);
    let task: TaskId = printed.trim().parse().expect("a task id");
    let records = root.join("records");
    let (file, log) = (records.join("store.db"), records.join("store.db-wal"));
    let cancelled = |pick: &dyn Fn(&Task) -> bool| {
        let store = SqliteStore::open(&records, Arc::new(tod_store_sqlite::system_clock))
            .expect("open the record store");
        cancel(&store, pick);
        drop(store);
        assert!(!log.exists(), "the close removes the log");
        fs::read(&file).expect("read the store file")
    };
    let mut first = cancelled(&|held| held.id == task);
    let second = cancelled(&|held| held.parent_task == Some(task));
    assert_eq!(
        first.len(),
        second.len(),
        "the second cancel keeps the file's length"
    );
    let probe = dir.join("probe.db");
    fs::write(&probe, &second).expect("write the copy");
    let connection = Connection::open(&probe).expect("open the copy");
    let number = |sql: &str| -> usize {
        let read: i64 = connection.query_row(sql, [], |row| row.get(0)).expect(sql);
        usize::try_from(read).expect("a page number or a page size")
    };
    let size = number("PRAGMA main.page_size");
    let page =
        number("SELECT rootpage FROM main.sqlite_schema WHERE name = 'record_claimable_from'");
    let at = (page - 1) * size;
    first[at..at + size].copy_from_slice(&second[at..at + size]);
    fs::write(&file, first).expect("write the damaged store file");
    root
}

fn answer(root: &Path, check: &str) -> String {
    let line = harness(&["price", text(root), check]);
    let fields: Vec<&str> = line.trim_end().split('\t').collect();
    assert_eq!(fields[..2], ["price", check], "the line of {check}: {line}");
    fields[3].to_owned()
}

#[test]
fn the_quick_check_answers_ok_on_a_store_whose_index_lacks_a_row() {
    let root = damaged("index-checks-quick");
    assert_eq!(answer(&root, "quick"), "ok");
}

#[test]
fn the_integrity_check_names_the_missing_index_row() {
    let root = damaged("index-checks-integrity");
    let found = answer(&root, "integrity");
    assert!(
        found.contains("missing from index record_claimable_from"),
        "the integrity check answered {found}"
    );
}

#[test]
fn the_counts_name_the_index_that_lacks_a_row() {
    let root = damaged("index-checks-counts");
    assert_eq!(
        answer(&root, "counts"),
        "record_claimable_from: 0 in the index, 1 by the scan"
    );
}

#[test]
fn the_three_checks_answer_ok_on_a_whole_store() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("index-checks-whole");
    let _ = fs::remove_dir_all(&dir);
    harness(&["scratch", text(&dir)]);
    let root = dir.join("world/root");
    harness(&["root", text(&root)]);
    assert_eq!(answer(&root, "quick"), "ok");
    assert_eq!(answer(&root, "integrity"), "ok");
    assert_eq!(answer(&root, "counts"), "ok, 13 indexes");
}
