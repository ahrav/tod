//! The port's suite, the further cases and the seeded call sequences over the workspace's local blob store,
//! through its public `create` and `open`.

use std::cell::Cell;
use std::env;

use blob_dir::compare::{Tally, run};
use blob_dir::further::{further, second_handle};
use blob_dir::newer::newer;
use blob_dir::scratch::Scratch;
use blob_dir::sequence::sequence;
use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::ports::blob_store::conformance;

#[test]
fn local_blob_store() {
    let scratch = Scratch::new("shipped");
    let root = scratch.path().join("root");
    let created = FsBlobStore::create(&root, Durability::Full).expect("create a store");
    conformance(&created, 1);
    further(&created, 1);
    newer(&created, 1);
    drop(created);
    let opened = FsBlobStore::open(&root).expect("open the store again");
    conformance(&opened, 2);
    further(&opened, 2);
    newer(&opened, 2);
    let second = FsBlobStore::open(&root).expect("open a second handle");
    second_handle(&opened, &second, 1);
}

fn number(name: &str, default: u64) -> u64 {
    let value = env::var(name).ok().and_then(|value| value.parse().ok());
    value.unwrap_or(default)
}

/// `BLOB_DIR_SEED` and `BLOB_DIR_SEQUENCES` set the seed and the count of sequences; the case takes seed 1
/// and 300 sequences without them.
#[test]
fn local_blob_store_answers_as_the_in_memory_adapter() {
    let (seed, sequences) = (
        number("BLOB_DIR_SEED", 1),
        number("BLOB_DIR_SEQUENCES", 300),
    );
    let mut tally = Tally::default();
    for index in 0..sequences {
        let scratch = Scratch::new("shipped");
        let root = scratch.path().join("root");
        let created = Cell::new(false);
        let open = || {
            if created.replace(true) {
                FsBlobStore::open(&root).expect("open the store again")
            } else {
                FsBlobStore::create(&root, Durability::Full).expect("create a store")
            }
        };
        tally.add(run(index, &sequence(seed, index), &open));
    }
    for line in &tally.differing {
        println!("{line}");
    }
    println!(
        "seed {seed}: {} sequences, {} puts, {} batch puts, {} gets, {} bounded reads, {} reopens, {} differing answers",
        tally.sequences,
        tally.puts,
        tally.batches,
        tally.gets,
        tally.withins,
        tally.reopens,
        tally.differing.len()
    );
    assert_eq!(tally.differing.len(), 0);
}
