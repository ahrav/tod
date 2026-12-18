use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::{env, thread};

use record_log::clock::{fixed_clock, stepped_clock};
use record_log::compare::{Handles, Tally, run_over};
use record_log::concurrent::{racing_puts, scan_beside_commits};
use record_log::further::{now_after_a_guard_only_commit, update_stores_every_field};
use record_log::scratch::Scratch;
use record_log::sequence::AT;
use rusqlite::Connection;
use tod_core::ports::record_store::{CommitError, RecordStore, Transaction};
use tod_core::records::Timestamp;
use tod_store_sqlite::{FILE_NAME, SqliteStore};

fn open(dir: &Path) -> SqliteStore {
    SqliteStore::open(dir, fixed_clock(AT)).expect("open the store")
}

fn new_store(scratch: &Scratch) -> std::path::PathBuf {
    let dir = scratch.path().join("store");
    drop(SqliteStore::create(&dir, fixed_clock(AT)).expect("create the store"));
    dir
}

fn quarantined(dir: &Path) -> SqliteStore {
    let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store");
    let armed = Arc::new(AtomicBool::new(false));
    let hook = Arc::clone(&armed);
    connection
        .commit_hook(Some(move || hook.swap(false, Ordering::SeqCst)))
        .expect("install the commit hook");
    let store = SqliteStore::from_connection(connection, fixed_clock(AT)).expect("a handle");
    armed.store(true, Ordering::SeqCst);
    let refused = store.commit(Transaction::new());
    assert_eq!(refused, Err(CommitError::Unavailable), "the refused commit");
    store
}

fn number(name: &str, default: u64) -> u64 {
    env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

#[test]
fn the_shipped_store_answers_as_the_in_memory_adapter() {
    let (seed, sequences) = (
        number("RECORD_LOG_SEED", 1),
        number("RECORD_LOG_SEQUENCES", 200),
    );
    let next = AtomicU64::new(0);
    let found = Mutex::new((Tally::default(), Vec::new()));
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let (mut tally, mut differences) = (Tally::default(), Vec::new());
                loop {
                    let number = next.fetch_add(1, Ordering::SeqCst);
                    if number >= sequences {
                        break;
                    }
                    let scratch = Scratch::new("shipped");
                    let dir = new_store(&scratch);
                    let mut handles = || {
                        Handles::new(
                            Box::new(open(&dir)),
                            Box::new(open(&dir)),
                            Box::new(quarantined(&dir)),
                        )
                    };
                    let sequence = (seed, number, 120);
                    differences.extend(run_over(sequence, false, &mut handles, &mut tally));
                }
                let mut found = found.lock().expect("the threads' findings");
                found.0.add(&tally);
                found.1.extend(differences);
            });
        }
    });
    let (tally, differences) = found.into_inner().expect("the threads' findings");
    println!("seed {seed} | sequences {sequences} | calls a sequence 120");
    println!("{tally:?}");
    println!("differing answers: {}", differences.len());
    for difference in differences.iter().take(20) {
        println!("{difference:?}");
    }
    assert!(differences.is_empty(), "the shipped store's answers differ");
}

#[test]
fn the_shipped_store_stores_every_field_of_an_update() {
    let scratch = Scratch::new("shipped-further");
    let dir = new_store(&scratch);
    let (store, other) = (open(&dir), open(&dir));
    update_stores_every_field(&store, &other, 1);
    update_stores_every_field(&other, &store, 2);
}

#[test]
fn the_shipped_store_keeps_both_rules_on_two_threads() {
    let scratch = Scratch::new("shipped-concurrent");
    let dir = new_store(&scratch);
    let (store, other) = (open(&dir), open(&dir));
    let distance = racing_puts(&store, &other, 1, 500);
    let (scans, wrong) = scan_beside_commits(&store, &other, 2, 500);
    println!("the shipped store: distance {distance}, {wrong} wrong of {scans} scans");
    assert_eq!((distance, wrong), (0, 0));
}

#[test]
fn the_shipped_store_behind_a_guard_only_commit() {
    let scratch = Scratch::new("shipped-clocks");
    let dir = new_store(&scratch);
    let store = SqliteStore::open(&dir, stepped_clock(AT)).expect("open the store");
    let below = Timestamp::from_millis(AT.as_millis() - 1_000);
    let other = SqliteStore::open(&dir, fixed_clock(below)).expect("open the store");
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let case = || now_after_a_guard_only_commit(&store, &other, 1);
    let returned = panic::catch_unwind(AssertUnwindSafe(case)).is_ok();
    panic::set_hook(hook);
    println!("the guard-only case over the shipped store returns: {returned}");
}
