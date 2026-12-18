//! `put_batch` returns `Ok(Vec::new())` for an empty batch even when `put` returns `Unavailable`. If the second
//! payload fails, `put_batch` returns its error kind and preserves the first blob.

use std::fs;

use blob_dir::scratch::Scratch;
use blob_dir::{DirBlobStore, Durability, blob_name, compartment_name};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::records::{CompartmentId, ContentHash, ScopeId};

fn home() -> CompartmentId {
    CompartmentId::of(ScopeId::STORE)
}

#[test]
fn an_empty_batch_answers_ok_where_a_put_is_unavailable() {
    let scratch = Scratch::new("batch");
    let file = scratch.path().join("file");
    fs::write(&file, b"a file where the root's parent should be").expect("write the file");
    let store = DirBlobStore::new(file.join("root"), Durability::Full);

    let put = store.put(home(), b"payload").map_err(|error| error.kind());
    assert_eq!(put, Err(PortErrorKind::Unavailable));
    let batch = store
        .put_batch(home(), &[b"payload"])
        .map_err(|error| error.kind());
    assert_eq!(batch, Err(PortErrorKind::Unavailable));
    assert_eq!(store.put_batch(home(), &[]), Ok(Vec::new()));
}

#[test]
fn a_batch_that_fails_at_its_second_payload_keeps_the_first_and_answers_the_steps_kind() {
    for durability in [Durability::Full, Durability::NoSync] {
        let scratch = Scratch::new("batch");
        let root = scratch.path().join("root");
        let store = DirBlobStore::new(&root, durability);
        let batch: [&[u8]; 3] = [b"first", b"second", b"third"];
        let hashes = batch.map(ContentHash::of);
        let blocked = root
            .join(compartment_name(home()))
            .join(blob_name(&hashes[1]));
        fs::create_dir_all(&blocked).expect("make a directory under the second payload's name");

        let answer = store
            .put_batch(home(), &batch)
            .map_err(|error| error.kind());
        assert_eq!(answer, Err(PortErrorKind::Unavailable));
        assert_eq!(store.get(home(), &hashes[0]), Ok(Some(b"first".to_vec())));
        assert_eq!(
            store.get_within(home(), &hashes[0], 5),
            Ok(BoundedBlob::Within(b"first".to_vec()))
        );
        assert_eq!(store.get(home(), &hashes[2]), Ok(None));

        fs::remove_dir(&blocked).expect("remove the directory");
        assert_eq!(store.put_batch(home(), &batch), Ok(hashes.to_vec()));
        for (payload, hash) in batch.iter().zip(&hashes) {
            assert_eq!(store.get(home(), hash), Ok(Some(payload.to_vec())));
        }
    }
}
