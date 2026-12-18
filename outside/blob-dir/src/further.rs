//! Further cases for the blob store port, in the form of its suite: each panics at the first broken rule and
//! writes only into compartments it mints from `run`. They hold the port's stated rules on inputs the
//! suite leaves out: a long blob, a third put, a second put of empty bytes, 300 blobs in one compartment,
//! a compartment that differs from another in its time bits alone, and a compartment that holds a blob of
//! its own.

use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

/// The compartment of `run` at `millis` with the draw `draw`. The suite takes the draws 1 and 2 at 0.
pub(crate) fn compartment(run: u64, millis: u64, draw: u16) -> CompartmentId {
    let draw = (u128::from(run) << 16) | u128::from(draw);
    let scope = ScopeId::mint(Timestamp::from_millis(millis), draw);
    CompartmentId::of(scope.expect("a time inside the id range"))
}

/// 200,000 bytes that depend on `run`, with a period of 251 bytes.
pub(crate) fn long_blob(run: u64) -> Vec<u8> {
    let start = run.to_le_bytes()[0];
    (0..200_000_u32)
        .map(|n| start.wrapping_add((n % 251).to_le_bytes()[0]))
        .collect()
}

/// The cases over one handle.
///
/// # Panics
///
/// At the first broken rule, with a message that names it.
pub fn further(store: &dyn BlobStore, run: u64) {
    let get = |compartment: CompartmentId, hash: &ContentHash| {
        store.get(compartment, hash).expect("get answers")
    };
    let home = compartment(run, 0, 3);
    let other = compartment(run, 0, 4);
    let later = compartment(run, 1, 3);

    let long = long_blob(run);
    let long_hash = ContentHash::of(&long);
    assert_eq!(
        get(home, &long_hash),
        None,
        "a fresh compartment holds nothing"
    );
    for _ in 0..3 {
        assert_eq!(
            store.put(home, &long),
            Ok(long_hash),
            "a long blob put three times gives the hash of all its bytes each time"
        );
        assert_eq!(
            get(home, &long_hash).as_ref(),
            Some(&long),
            "a long blob reads back whole after each of three puts"
        );
    }

    let empty = ContentHash::of(b"");
    for _ in 0..2 {
        assert_eq!(
            store.put(home, b""),
            Ok(empty),
            "empty bytes put twice give one hash"
        );
    }
    assert_eq!(
        get(home, &empty),
        Some(Vec::new()),
        "empty bytes put twice read back"
    );

    let own =
        format!("conformance blob {run:x} of the compartment that holds its own").into_bytes();
    let own_hash = ContentHash::of(&own);
    assert_eq!(
        store.put(other, &own),
        Ok(own_hash),
        "the other compartment takes its own blob"
    );
    for hash in [&long_hash, &empty] {
        assert_eq!(
            get(other, hash),
            None,
            "a compartment that holds a blob of its own lacks the first compartment's hash"
        );
    }

    let many: Vec<Vec<u8>> = (0..300)
        .map(|number| format!("conformance blob {run:x} number {number}").into_bytes())
        .collect();
    for blob in &many {
        assert_eq!(
            store.put(home, blob),
            Ok(ContentHash::of(blob)),
            "each of 300 blobs put in one compartment gives its hash"
        );
    }
    for blob in &many {
        assert_eq!(
            get(home, &ContentHash::of(blob)).as_ref(),
            Some(blob),
            "each of 300 blobs of one compartment reads back"
        );
    }
    assert_eq!(
        get(home, &long_hash).as_ref(),
        Some(&long),
        "300 further blobs leave the first"
    );
    assert_eq!(
        get(home, &empty),
        Some(Vec::new()),
        "300 further blobs leave the empty blob"
    );

    for hash in [&long_hash, &empty, &own_hash] {
        assert_eq!(
            get(later, hash),
            None,
            "a compartment that differs from another in its time bits alone lacks that one's hash"
        );
    }
    let late = format!("conformance blob {run:x} of the later compartment").into_bytes();
    let late_hash = ContentHash::of(&late);
    assert_eq!(
        store.put(later, &late),
        Ok(late_hash),
        "the later compartment takes its own blob"
    );
    assert_eq!(
        get(later, &late_hash),
        Some(late),
        "the later compartment keeps its own blob"
    );
    for (compartment, absent) in [
        (home, [&own_hash, &late_hash]),
        (other, [&long_hash, &late_hash]),
        (later, [&long_hash, &own_hash]),
    ] {
        for hash in absent {
            assert_eq!(
                get(compartment, hash),
                None,
                "each of three compartments lacks the blobs of the other two"
            );
        }
    }
}

/// The case over two handles on the same blobs: a blob put through one reads back through the other.
///
/// # Panics
///
/// At the first broken rule, with a message that names it.
pub fn second_handle(store: &dyn BlobStore, other: &dyn BlobStore, run: u64) {
    let home = compartment(run, 0, 5);
    let bytes = format!("conformance blob {run:x} of two handles").into_bytes();
    let hash = ContentHash::of(&bytes);
    assert_eq!(
        other.get(home, &hash),
        Ok(None),
        "the second handle lacks a blob before its put"
    );
    assert_eq!(
        store.put(home, &bytes),
        Ok(hash),
        "the first handle takes the blob"
    );
    assert_eq!(
        other.get(home, &hash),
        Ok(Some(bytes.clone())),
        "a blob put through one handle reads back through the other"
    );
    assert_eq!(
        other.put(home, &bytes),
        Ok(hash),
        "the second handle's put of the same bytes is a repeat"
    );
    assert_eq!(
        store.get(home, &hash),
        Ok(Some(bytes)),
        "the blob reads back through the first handle"
    );
}
