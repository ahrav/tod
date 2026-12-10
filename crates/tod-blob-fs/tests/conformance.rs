mod conformance {
    mod blob_store {
        use std::fs;
        use std::path::PathBuf;

        use tod_blob_fs::{Durability, FsBlobStore};
        use tod_core::ports::blob_store::conformance;

        #[test]
        fn fresh_store_and_after_reopen() {
            let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("conformance-blob-store");
            if root.exists() {
                fs::remove_dir_all(&root).expect("remove the last run's root");
            }
            conformance(
                &FsBlobStore::create(&root, Durability::Full).expect("create a store"),
                1,
            );
            conformance(&FsBlobStore::open(&root).expect("open the store again"), 2);
            fs::remove_dir_all(&root).expect("remove the root");
        }
    }
}
