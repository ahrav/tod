#[path = "support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

mod conformance {
    mod blob_store {
        use std::path::Path;

        use tod_blob_fs::{Durability, FsBlobStore};
        use tod_core::ports::blob_store::conformance;
        use tod_core::records::{ScopeId, Timestamp};

        use crate::scratch::Scratch;

        #[test]
        fn fresh_store_and_after_reopen() {
            let dir = Scratch::new(
                Path::new(env!("CARGO_TARGET_TMPDIR")),
                "conformance-blob-store",
                None,
            );
            let root = dir.made_dir(dir.join("root"));
            dir.made_file(root.join("LAYOUT"));
            for run in [1, 2] {
                for draw in [1, 2] {
                    let scope = ScopeId::mint(Timestamp::from_millis(0), (run << 16) | draw)
                        .expect("time 0 lies inside the id range");
                    let hex: String = scope
                        .to_bytes()
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect();
                    dir.made_database(root.join(hex + ".db"));
                }
            }
            let created = FsBlobStore::create(&root, Durability::Full).expect("create a store");
            dir.made_dir(&root);
            conformance(&created, 1);
            drop(created);
            conformance(&FsBlobStore::open(&root).expect("open the store again"), 2);
            dir.finish();
        }
    }
}
