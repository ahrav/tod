use std::panic::{self, AssertUnwindSafe};

use record_log::clock::{fixed_clock, stepped_clock};
use record_log::further::{now_after_a_guard_only_commit, update_stores_every_field};
use record_log::mutant::Mutant;
use record_log::scratch::Scratch;
use record_log::{Durability, LogStore};
use tod_core::ports::record_store::InMemoryRecordStore;
use tod_core::records::Timestamp;

const AT: Timestamp = Timestamp::from_millis(1_800_000_000_123);
const BELOW: Timestamp = Timestamp::from_millis(1_800_000_000_123 - 1_000);

#[test]
fn over_the_log_adapter() {
    let scratch = Scratch::new("further");
    let path = scratch.log();
    let store = LogStore::create(&path, fixed_clock(AT), Durability::Unsynced).expect("a new log");
    update_stores_every_field(&store, &store.handle(), 1);
    let open = LogStore::open(&path, fixed_clock(AT), Durability::Unsynced).expect("the log");
    update_stores_every_field(&store, &open, 2);
    update_stores_every_field(&open, &store, 3);
    now_after_a_guard_only_commit(&store, &open, 4);
}

#[test]
fn over_the_in_memory_adapter() {
    let store = InMemoryRecordStore::new();
    store.set(AT);
    update_stores_every_field(&store, &store.worker(), 1);
    update_stores_every_field(&store.worker(), &store, 2);
    now_after_a_guard_only_commit(&store, &store.worker(), 3);
}

fn guard_only_case(mutant: Option<Mutant>) -> bool {
    let scratch = Scratch::new("further-clocks");
    let path = scratch.log();
    drop(LogStore::create(&path, fixed_clock(BELOW), Durability::Unsynced).expect("a new log"));
    let open = |clock| match mutant {
        Some(mutant) => LogStore::open_broken(&path, clock, Durability::Unsynced, mutant),
        None => LogStore::open(&path, clock, Durability::Unsynced),
    };
    let store = open(stepped_clock(AT)).expect("the log");
    let other = open(fixed_clock(BELOW)).expect("the log");
    let case = || now_after_a_guard_only_commit(&store, &other, 1);
    panic::catch_unwind(AssertUnwindSafe(case)).is_ok()
}

#[test]
fn the_guard_only_case_over_two_clocks() {
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let verdicts = (
        guard_only_case(None),
        guard_only_case(Some(Mutant::GuardOnlyCommitWritesNoMark)),
    );
    panic::set_hook(hook);
    assert_eq!(
        verdicts,
        (true, false),
        "the case returns over the adapter and panics over the variant"
    );
}
