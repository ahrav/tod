//! The blob store port's conformance suite over the directory adapter, as the core's case
//! `conformance::blob_store::in_memory` calls it: twice over one store, with the runs 1 and 2.

use blob_dir::defaults::DefaultBodies;
use blob_dir::scratch::Scratch;
use blob_dir::{DirBlobStore, Durability};
use tod_core::ports::blob_store::conformance;

mod conformance_cases {
    use super::{DefaultBodies, DirBlobStore, Durability, Scratch, conformance};

    #[test]
    fn directory_with_the_default_bodies() {
        let scratch = Scratch::new("conformance");
        let store = DefaultBodies(DirBlobStore::new(
            scratch.path().join("root"),
            Durability::Full,
        ));
        conformance(&store, 1);
        conformance(&store, 2);
    }

    fn suite(durability: Durability) {
        let scratch = Scratch::new("conformance");
        let store = DirBlobStore::new(scratch.path().join("root"), durability);
        conformance(&store, 1);
        conformance(&store, 2);
    }

    #[test]
    fn directory_full() {
        suite(Durability::Full);
    }

    #[test]
    fn directory_no_sync() {
        suite(Durability::NoSync);
    }

    /// A second handle on the root, opened after the first handle's run, passes a run of its own, so the
    /// suite passes over a root that holds other blobs.
    #[test]
    fn directory_second_handle() {
        let scratch = Scratch::new("conformance");
        let root = scratch.path().join("root");
        conformance(&DirBlobStore::new(&root, Durability::Full), 1);
        conformance(&DirBlobStore::new(&root, Durability::Full), 2);
    }
}
