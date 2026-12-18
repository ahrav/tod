#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "store-sqlite",
    feature = "blob-fs"
))]

use std::path::Path;

use tod::burst::{self, Workload};
use tod::stores::Scratch;

const DIR: &str = "TOD_WALK_FILL";

#[test]
fn fill() {
    let Ok(root) = std::env::var(DIR) else {
        return;
    };
    let scratch = Scratch::new(Path::new(&root), "filled").expect("a new directory");
    let dir = scratch.path().to_path_buf();
    let workload = Workload::new(burst::SEED).expect("the burst's workload");
    let (reading, _filled) =
        burst::on_disk(scratch, &workload).expect("the burst fills the stores");
    println!(
        "stored={} duplicates={}",
        reading.stored, reading.duplicates
    );
    println!("filled: {}", dir.display());
}
