use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

use crate::file::open_file;
use crate::{Durability, FsBlobStore, OpenError};

fn fresh(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp/")).join(name);
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("remove the test's directory before use");
    }
    fs::create_dir_all(&dir).expect("make the test's directory");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("set 0700");
    dir
}

fn compartment(draw: u128) -> CompartmentId {
    CompartmentId::of(
        ScopeId::mint(Timestamp::from_millis(7), draw).expect("time 7 lies inside the id range"),
    )
}

fn synchronous(store: &FsBlobStore, compartment: CompartmentId) -> i64 {
    store.lock().open[&compartment]
        .connection
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .expect("read the handle's synchronous setting")
}

#[test]
fn adopt_sets_the_synchronous_level_of_the_marker() {
    for (durability, level) in [(Durability::Full, 2), (Durability::NoSync, 1)] {
        let dir = fresh(&format!(
            "adopt_sets_the_synchronous_level_of_the_marker_{level}"
        ));
        let root = dir.join("root");
        let (adopted, lazy) = (compartment(1), compartment(2));
        {
            let store = FsBlobStore::create(&root, durability).expect("create a store");
            for at in [adopted, lazy] {
                assert_eq!(store.put(at, b"x"), Ok(ContentHash::of(b"x")));
            }
        }
        let store = FsBlobStore::open(&root).expect("open the store");
        assert_eq!(store.durability(), durability);
        let connection = open_file(&store.path(adopted)).expect("open the file");
        connection
            .execute_batch("PRAGMA synchronous = OFF")
            .expect("lower the setting");
        store
            .adopt(adopted, connection)
            .expect("adopt the connection");
        assert_eq!(synchronous(&store, adopted), level, "{durability:?}");
        assert_eq!(
            store.get(lazy, &ContentHash::of(b"x")),
            Ok(Some(b"x".to_vec()))
        );
        assert_eq!(
            synchronous(&store, lazy),
            level,
            "{durability:?}, a lazy open"
        );
        drop(store);
        fs::remove_dir_all(&dir).expect("remove the test's directory");
    }
}

#[test]
fn adopt_refuses_a_compartment_the_handle_holds_open() {
    let dir = fresh("adopt_refuses_a_compartment_the_handle_holds_open");
    let root = dir.join("root");
    let (lazy, adopted) = (compartment(3), compartment(4));
    {
        let store = FsBlobStore::create(&root, Durability::Full).expect("create a store");
        for at in [lazy, adopted] {
            assert_eq!(store.put(at, b"y"), Ok(ContentHash::of(b"y")));
        }
    }
    let store = FsBlobStore::open(&root).expect("open the store");
    assert_eq!(
        store.get(lazy, &ContentHash::of(b"y")),
        Ok(Some(b"y".to_vec()))
    );
    let again = open_file(&store.path(lazy)).expect("open the file");
    assert_eq!(store.adopt(lazy, again), Err(OpenError::AlreadyOpen));
    let first = open_file(&store.path(adopted)).expect("open the file");
    store
        .adopt(adopted, first)
        .expect("adopt a first connection");
    let second = open_file(&store.path(adopted)).expect("open the file");
    assert_eq!(store.adopt(adopted, second), Err(OpenError::AlreadyOpen));
    assert_eq!(
        store.get(adopted, &ContentHash::of(b"y")),
        Ok(Some(b"y".to_vec()))
    );
    drop(store);
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}
