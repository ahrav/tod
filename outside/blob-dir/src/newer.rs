//! Each `get_within` or `put_batch` case panics at the first broken rule and writes only into compartments
//! it mints from `run`.

use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::records::{CompartmentId, ContentHash};

use crate::further::{compartment, long_blob};

/// # Panics
///
/// `newer` panics at the first broken rule. The panic message names the rule.
pub fn newer(store: &dyn BlobStore, run: u64) {
    within_cases(store, run);
    batch_cases(store, run);
}

fn len(bytes: &[u8]) -> u64 {
    bytes.len() as u64
}

/// # Panics
///
/// `within_cases` panics at the first broken rule. The panic message names the rule.
pub fn within_cases(store: &dyn BlobStore, run: u64) {
    let within = |compartment: CompartmentId, hash: &ContentHash, bound: u64| {
        store
            .get_within(compartment, hash, bound)
            .expect("get_within answers")
    };
    let home = compartment(run, 0, 6);

    let late = format!("conformance blob {run:x} read within a bound before its put").into_bytes();
    let late_hash = ContentHash::of(&late);
    for bound in [0, len(&late), u64::MAX] {
        assert_eq!(
            within(home, &late_hash, bound),
            BoundedBlob::Absent,
            "a read within a bound is absent before the key's put"
        );
    }
    assert_eq!(store.put(home, &late), Ok(late_hash), "the blob is put");
    assert_eq!(
        within(home, &late_hash, len(&late)),
        BoundedBlob::Within(late.clone()),
        "a key that a read within a bound missed answers its bytes after its put"
    );
    assert_eq!(
        within(home, &late_hash, len(&late) - 1),
        BoundedBlob::Longer(len(&late)),
        "a key that a read within a bound missed answers its length after its put"
    );

    let long = long_blob(run);
    let long_hash = ContentHash::of(&long);
    assert_eq!(store.put(home, &long), Ok(long_hash), "a long blob is put");
    for bound in [len(&long), len(&long) + 1, 1 << 32, (1 << 32) + 7, u64::MAX] {
        assert_eq!(
            within(home, &long_hash, bound),
            BoundedBlob::Within(long.clone()),
            "a long blob read within its length or more answers all its bytes"
        );
    }
    for bound in [0, 4_096, 65_535, 65_536, len(&long) - 1] {
        assert_eq!(
            within(home, &long_hash, bound),
            BoundedBlob::Longer(len(&long)),
            "a long blob read within less than its length answers that length"
        );
    }

    let text = format!("conformance blob {run:x} of the characters \u{e9}, \u{20ac} and \u{1f600}");
    let text_hash = ContentHash::of(text.as_bytes());
    assert_eq!(
        store.put(home, text.as_bytes()),
        Ok(text_hash),
        "text is put"
    );
    assert_eq!(
        within(home, &text_hash, len(text.as_bytes()) - 1),
        BoundedBlob::Longer(len(text.as_bytes())),
        "text of several bytes a character answers its length in bytes"
    );
    assert_eq!(
        within(home, &text_hash, len(text.as_bytes())),
        BoundedBlob::Within(text.clone().into_bytes()),
        "text of several bytes a character read within its length in bytes answers its bytes"
    );

    let empty = ContentHash::of(b"");
    assert_eq!(store.put(home, b""), Ok(empty), "empty bytes are put");
    for bound in [0, 1, u64::MAX] {
        assert_eq!(
            within(home, &empty, bound),
            BoundedBlob::Within(Vec::new()),
            "the empty blob read within any bound answers no bytes"
        );
    }

    let many: Vec<Vec<u8>> = (0..300)
        .map(|number| format!("conformance blob {run:x} number {number} of 300").into_bytes())
        .collect();
    for blob in &many {
        assert_eq!(
            store.put(home, blob),
            Ok(ContentHash::of(blob)),
            "each of 300 blobs is put"
        );
    }
    for blob in &many {
        let hash = ContentHash::of(blob);
        assert_eq!(
            within(home, &hash, len(blob)),
            BoundedBlob::Within(blob.clone()),
            "each of 300 blobs of one compartment read within its length answers its bytes"
        );
        assert_eq!(
            within(home, &hash, len(blob) - 1),
            BoundedBlob::Longer(len(blob)),
            "each of 300 blobs of one compartment read within less answers its length"
        );
    }
}

/// # Panics
///
/// `batch_cases` panics at the first broken rule. The panic message names the rule.
pub fn batch_cases(store: &dyn BlobStore, run: u64) {
    let get = |compartment: CompartmentId, hash: &ContentHash| {
        store.get(compartment, hash).expect("get answers")
    };
    let within = |compartment: CompartmentId, hash: &ContentHash, bound: u64| {
        store
            .get_within(compartment, hash, bound)
            .expect("get_within answers")
    };
    let (home, other) = (compartment(run, 0, 6), compartment(run, 0, 7));

    let reversed: Vec<u8> = long_blob(run).into_iter().rev().collect();
    let forty: Vec<Vec<u8>> = (0..40)
        .map(|number| match number {
            7 => Vec::new(),
            19 => reversed.clone(),
            23 => format!("conformance batch {run:x} payload 3 of 40").into_bytes(),
            _ => format!("conformance batch {run:x} payload {number} of 40").into_bytes(),
        })
        .collect();
    let payloads: Vec<&[u8]> = forty.iter().map(Vec::as_slice).collect();
    let hashes: Vec<ContentHash> = forty.iter().map(|bytes| ContentHash::of(bytes)).collect();
    assert_eq!(
        store.put_batch(other, &payloads),
        Ok(hashes.clone()),
        "a batch of 40 payloads gives one hash a payload in input order"
    );
    for (payload, hash) in forty.iter().zip(&hashes) {
        assert_eq!(
            get(other, hash).as_ref(),
            Some(payload),
            "each of 40 payloads of a batch reads back"
        );
        assert_eq!(
            within(other, hash, len(payload)),
            BoundedBlob::Within(payload.clone()),
            "each payload of a batch read within its length answers its bytes"
        );
        if !payload.is_empty() {
            assert_eq!(
                within(other, hash, len(payload) - 1),
                BoundedBlob::Longer(len(payload)),
                "each payload of a batch read within less than its length answers that length"
            );
        }
    }
    assert_eq!(
        get(home, &hashes[0]),
        None,
        "a payload of a batch of 40 is absent from another compartment"
    );

    let fresh: Vec<Vec<u8>> = (0..2)
        .map(|number| format!("conformance batch {run:x} new payload {number}").into_bytes())
        .collect();
    let behind: [&[u8]; 3] = [&forty[0], &fresh[0], &fresh[1]];
    let behind_hashes: Vec<ContentHash> =
        behind.iter().map(|bytes| ContentHash::of(bytes)).collect();
    assert_eq!(
        store.put_batch(other, &behind),
        Ok(behind_hashes.clone()),
        "a batch whose first payload the compartment holds gives every hash"
    );
    for (payload, hash) in behind.iter().zip(&behind_hashes) {
        assert_eq!(
            get(other, hash),
            Some(payload.to_vec()),
            "a new payload behind one that the compartment holds reads back"
        );
    }

    let trio: Vec<Vec<u8>> = (0..2)
        .map(|number| {
            format!("conformance batch {run:x} payload {number} of three calls").into_bytes()
        })
        .collect();
    let trio_payloads: [&[u8]; 2] = [&trio[0], &trio[1]];
    let trio_hashes: Vec<ContentHash> = trio.iter().map(|bytes| ContentHash::of(bytes)).collect();
    for call in 1..=3 {
        assert_eq!(
            store.put_batch(home, &trio_payloads),
            Ok(trio_hashes.clone()),
            "a batch called three times gives its hashes on call {call}"
        );
        for (payload, hash) in trio.iter().zip(&trio_hashes) {
            assert_eq!(
                get(home, hash).as_ref(),
                Some(payload),
                "each payload of a batch reads back after call {call} of three"
            );
        }
    }
}
