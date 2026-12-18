use record_log::clock::fixed_clock;
use record_log::scratch::Scratch;
use record_log::{Durability, LogStore};
use tod_core::ports::record_store::{
    RecordStore, conformance, conformance_indexed, conformance_max_version,
};
use tod_core::records::{Key, Timestamp};

const AT: Timestamp = Timestamp::from_millis(1_800_000_000_123);

fn suite(store: &LogStore, other: &dyn Fn() -> LogStore, stopped: &dyn Fn() -> LogStore) {
    for run in [1, 1 | 1 << 63, 2] {
        conformance(store, &other(), run);
    }
    for run in [3, 4] {
        conformance_indexed(store, &other(), &stopped(), run);
    }
    let plant = |key: &Key, version: u64| {
        assert!(store.plant(key, version), "the fixture route finds the row");
    };
    conformance_max_version(store, &plant, 5);
    assert_eq!(
        store.now(),
        Ok(AT),
        "commits and reads leave the clock alone"
    );
}

#[test]
fn handles_of_one_value() {
    let scratch = Scratch::new("conformance");
    let store =
        LogStore::create(&scratch.log(), fixed_clock(AT), Durability::Unsynced).expect("a new log");
    suite(&store, &|| store.handle(), &|| store.stopped());
}

#[test]
fn handles_of_one_value_synced() {
    let scratch = Scratch::new("conformance-synced");
    let store =
        LogStore::create(&scratch.log(), fixed_clock(AT), Durability::Synced).expect("a new log");
    suite(&store, &|| store.handle(), &|| store.stopped());
}

#[test]
fn opens_of_one_file() {
    let scratch = Scratch::new("conformance-opens");
    let path = scratch.log();
    let open = || LogStore::open(&path, fixed_clock(AT), Durability::Unsynced).expect("the log");
    let store = LogStore::create(&path, fixed_clock(AT), Durability::Unsynced).expect("a new log");
    suite(&store, &open, &|| open().stopped());
}

#[test]
fn reopened_between_calls() {
    let scratch = Scratch::new("conformance-reopened");
    let path = scratch.log();
    let open = || LogStore::open(&path, fixed_clock(AT), Durability::Unsynced).expect("the log");
    drop(LogStore::create(&path, fixed_clock(AT), Durability::Unsynced).expect("a new log"));
    for run in [1, 2] {
        let store = open();
        conformance(&store, &store.handle(), run);
    }
    for run in [3, 4] {
        let store = open();
        conformance_indexed(&store, &open(), &open().stopped(), run);
    }
    let store = open();
    let plant = |key: &Key, version: u64| {
        assert!(store.plant(key, version), "the fixture route finds the row");
    };
    conformance_max_version(&store, &plant, 5);
}
