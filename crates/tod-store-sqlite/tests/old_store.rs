mod level_1;
mod scratch;

use std::path::Path;

use rusqlite::Connection;
use tod_core::ports::record_store::RecordStore;
use tod_core::records::Key;
use tod_store_sqlite::{FILE_NAME, SqliteStore};

#[test]
fn smoke() {
    let mut case = scratch::Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "old-store-smoke");
    let dir = case.store("store");
    let fixture = level_1::build(&dir);
    let peer = Connection::open(dir.join(FILE_NAME)).unwrap();
    assert_eq!(level_1::form_level(&peer), 1);
    let store = SqliteStore::open(&dir, level_1::clock()).unwrap();
    assert_eq!(level_1::form_level(&peer), 2);
    let got = store.get(&Key::Event(fixture.event.id)).unwrap().unwrap();
    assert_eq!(
        got.record(),
        &tod_core::ports::record_store::Record::Event(fixture.event.clone())
    );
    drop((store, peer));
    case.remove();
}
