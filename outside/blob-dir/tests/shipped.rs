//! The port's suite and the further cases over the workspace's local blob store, through its public
//! `create` and `open`.

use blob_dir::further::{further, second_handle};
use blob_dir::scratch::Scratch;
use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::ports::blob_store::conformance;

#[test]
fn local_blob_store() {
    let scratch = Scratch::new("shipped");
    let root = scratch.path().join("root");
    let created = FsBlobStore::create(&root, Durability::Full).expect("create a store");
    conformance(&created, 1);
    further(&created, 1);
    drop(created);
    let opened = FsBlobStore::open(&root).expect("open the store again");
    conformance(&opened, 2);
    further(&opened, 2);
    let second = FsBlobStore::open(&root).expect("open a second handle");
    second_handle(&opened, &second, 1);
}
