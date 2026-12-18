//! Concurrent calls over the directory adapter and the in-memory adapter.

use blob_dir::concurrent::{hammer, hammer_batch};
use blob_dir::scratch::Scratch;
use blob_dir::{DirBlobStore, Durability};
use tod_core::ports::blob_store::InMemoryBlobStore;

#[test]
fn eight_threads_see_each_blob_whole_or_absent() {
    let scratch = Scratch::new("concurrent");
    let store = DirBlobStore::new(scratch.path().join("root"), Durability::NoSync);
    assert_eq!(hammer(&store, 8, 200), Vec::<String>::new());
    assert_eq!(
        hammer(&InMemoryBlobStore::new(), 8, 200),
        Vec::<String>::new()
    );
}

#[test]
fn eight_threads_see_each_payload_of_a_batch_whole_or_absent() {
    let scratch = Scratch::new("concurrent");
    let store = DirBlobStore::new(scratch.path().join("root"), Durability::NoSync);
    assert_eq!(hammer_batch(&store, 8, 200), Vec::<String>::new());
    assert_eq!(
        hammer_batch(&InMemoryBlobStore::new(), 8, 200),
        Vec::<String>::new()
    );
}
