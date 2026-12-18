//! On Linux, `rchar` in `/proc/self/io` counts bytes read by the process.

use std::fs;

use blob_dir::defaults::DefaultBodies;
use blob_dir::scratch::Scratch;
use blob_dir::{DirBlobStore, Durability};
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::records::{CompartmentId, ContentHash, ScopeId};

const LEN: u64 = 8 << 20;

fn read_so_far() -> Option<u64> {
    let io = fs::read_to_string("/proc/self/io").ok()?;
    io.lines()
        .find_map(|line| line.strip_prefix("rchar: ")?.trim().parse().ok())
}

fn read_by(store: &dyn BlobStore, hash: &ContentHash, bound: u64) -> (BoundedBlob, u64) {
    let compartment = CompartmentId::of(ScopeId::STORE);
    let before = read_so_far().expect("the count of bytes read");
    let answer = store.get_within(compartment, hash, bound);
    let after = read_so_far().expect("the count of bytes read");
    (answer.expect("get_within answers"), after - before)
}

#[test]
fn a_read_within_less_than_the_blobs_length_reads_the_length_alone() {
    if read_so_far().is_none() {
        println!("this host gives no /proc/self/io; the case measures nothing");
        return;
    }
    let scratch = Scratch::new("copies");
    let store = DirBlobStore::new(scratch.path().join("root"), Durability::NoSync);
    let blob = vec![7_u8; usize::try_from(LEN).expect("8 MiB fit a usize")];
    let hash = store
        .put(CompartmentId::of(ScopeId::STORE), &blob)
        .expect("the put answers");

    let (longer, longer_read) = read_by(&store, &hash, LEN - 1);
    let (within, within_read) = read_by(&store, &hash, LEN);
    let defaults = DefaultBodies(store);
    let (default_longer, default_read) = read_by(&defaults, &hash, LEN - 1);
    println!(
        "bytes read: {longer_read} for `Longer`, {within_read} for `Within`, {default_read} for `Longer` under the default body"
    );

    assert_eq!(longer, BoundedBlob::Longer(LEN));
    assert_eq!(within, BoundedBlob::Within(blob));
    assert_eq!(default_longer, BoundedBlob::Longer(LEN));
    assert!(longer_read < 65_536, "`Longer` reads less than 64 KiB");
    assert!(within_read >= LEN, "`Within` reads the blob");
    assert!(default_read >= LEN, "the default body reads the blob");
}
