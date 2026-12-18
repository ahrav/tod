//! The further cases over the directory adapter and the in-memory adapter, each behind the port's suite.

use blob_dir::further::{further, second_handle};
use blob_dir::newer::newer;
use blob_dir::scratch::Scratch;
use blob_dir::{DirBlobStore, Durability};
use tod_core::ports::blob_store::{BlobStore, InMemoryBlobStore, conformance};

fn both(store: &dyn BlobStore) {
    for run in [1, 2] {
        conformance(store, run);
        further(store, run);
        newer(store, run);
    }
}

#[test]
fn in_memory() {
    let store = InMemoryBlobStore::new();
    both(&store);
    second_handle(&store, &store, 1);
}

#[test]
fn directory_full() {
    let scratch = Scratch::new("further");
    both(&DirBlobStore::new(
        scratch.path().join("root"),
        Durability::Full,
    ));
}

#[test]
fn directory_no_sync() {
    let scratch = Scratch::new("further");
    both(&DirBlobStore::new(
        scratch.path().join("root"),
        Durability::NoSync,
    ));
}

#[test]
fn directory_two_handles() {
    let scratch = Scratch::new("further");
    let root = scratch.path().join("root");
    let handle = || DirBlobStore::new(&root, Durability::Full);
    second_handle(&handle(), &handle(), 1);
}
