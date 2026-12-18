use record_log::clock::fixed_clock;
use record_log::concurrent::{racing_puts, scan_beside_commits};
use record_log::mutant::Mutant;
use record_log::scratch::Scratch;
use record_log::{Durability, LogStore};
use tod_core::ports::record_store::{InMemoryRecordStore, RecordStore};
use tod_core::records::Timestamp;

const AT: Timestamp = Timestamp::from_millis(1_800_000_000_123);
const ROUNDS: u64 = 2_000;

/// `both` returns `(distance, (total_scans, wrong_scans))`.
fn both(store: &dyn RecordStore, other: &dyn RecordStore, run: u64) -> (u64, (u64, u64)) {
    (
        racing_puts(store, other, run, ROUNDS),
        scan_beside_commits(store, other, run + 1, ROUNDS),
    )
}

fn new_log(scratch: &Scratch) -> LogStore {
    LogStore::create(&scratch.log(), fixed_clock(AT), Durability::Unsynced).expect("a new log")
}

#[test]
fn the_log_adapter_keeps_both_rules() {
    let scratch = Scratch::new("concurrent");
    let store = new_log(&scratch);
    let (distance, (scans, wrong)) = both(&store, &store.handle(), 1);
    println!("handles of one value: distance {distance}, {wrong} wrong of {scans} scans");
    assert_eq!((distance, wrong), (0, 0), "handles of one value");
    let open =
        LogStore::open(&scratch.log(), fixed_clock(AT), Durability::Unsynced).expect("the log");
    let (distance, (scans, wrong)) = both(&store, &open, 3);
    println!("two opens: distance {distance}, {wrong} wrong of {scans} scans");
    assert_eq!((distance, wrong), (0, 0), "two opens of one file");
}

#[test]
fn the_in_memory_adapter_keeps_both_rules() {
    let store = InMemoryRecordStore::new();
    store.set(AT);
    let (distance, (scans, wrong)) = both(&store, &store.worker(), 1);
    println!("in memory: distance {distance}, {wrong} wrong of {scans} scans");
    assert_eq!((distance, wrong), (0, 0));
}

fn runs_until_wrong(mutant: Mutant, wrong: impl Fn(&LogStore, &LogStore) -> u64) -> Option<u64> {
    (1..=20).find(|_| {
        let scratch = Scratch::new("concurrent-variant");
        drop(new_log(&scratch));
        let clock = fixed_clock(AT);
        let store = LogStore::open_broken(&scratch.log(), clock, Durability::Unsynced, mutant)
            .expect("the log");
        wrong(&store, &store.handle()) > 0
    })
}

#[test]
fn the_two_variants_give_wrong_answers() {
    let racing = runs_until_wrong(Mutant::CommitJudgesOutsideTheLock, |store, other| {
        racing_puts(store, other, 1, ROUNDS)
    });
    println!("CommitJudgesOutsideTheLock: a wrong version in run {racing:?}");
    let scanning = runs_until_wrong(Mutant::ScanReadsTwoStates, |store, other| {
        scan_beside_commits(store, other, 1, ROUNDS).1
    });
    println!("ScanReadsTwoStates: a scan of two states in run {scanning:?}");
    assert!(
        racing.is_some(),
        "racing puts show a commit judged outside the lock"
    );
    assert!(
        scanning.is_some(),
        "a scan beside commits shows a scan of two states"
    );
}
