use record_log::clock::fixed_clock;
use record_log::further::update_stores_every_field;
use record_log::scratch::Scratch;
use record_log::{Durability, LogStore};
use tod_core::ports::record_store::InMemoryRecordStore;
use tod_core::records::Timestamp;

const AT: Timestamp = Timestamp::from_millis(1_800_000_000_123);

#[test]
fn over_the_log_adapter() {
    let scratch = Scratch::new("further");
    let path = scratch.log();
    let store = LogStore::create(&path, fixed_clock(AT), Durability::Unsynced).expect("a new log");
    update_stores_every_field(&store, &store.handle(), 1);
    let open = LogStore::open(&path, fixed_clock(AT), Durability::Unsynced).expect("the log");
    update_stores_every_field(&store, &open, 2);
    update_stores_every_field(&open, &store, 3);
}

#[test]
fn over_the_in_memory_adapter() {
    let store = InMemoryRecordStore::new();
    store.set(AT);
    update_stores_every_field(&store, &store.worker(), 1);
    update_stores_every_field(&store.worker(), &store, 2);
}
