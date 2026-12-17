//! `BlobStore` addresses payloads by compartment and content hash.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::port_error::PortError;
use crate::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

/// Each compartment exposes only the blobs stored in it.
///
/// The default `get_within` loads the full payload even when it returns `BoundedBlob::Longer`. An adapter with
/// access to the stored length can override `get_within` to return `BoundedBlob::Longer` before copying a payload
/// that exceeds `bound`.
pub trait BlobStore: Send + Sync {
    /// `put` stores `bytes` in `compartment` and returns [`ContentHash::of`] the bytes. A second put of the same
    /// bytes in the same compartment returns the same hash and keeps one blob.
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError>;

    /// `get` returns `Some(bytes)` for a matching `(compartment, hash)` and `None` for a missing key.
    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError>;

    fn get_within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        Ok(match self.get(compartment, hash)? {
            None => BoundedBlob::Absent,
            Some(bytes) if bytes.len() as u64 > bound => BoundedBlob::Longer(bytes.len() as u64),
            Some(bytes) => BoundedBlob::Within(bytes),
        })
    }
}

/// Callers can sum exact payload sizes using `bytes.len()` for `Within(bytes)` and the stored length for `Longer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoundedBlob {
    /// The `(compartment, hash)` key is missing.
    Absent,
    /// The blob's bytes, at most the bound.
    Within(Vec<u8>),
    /// The blob is longer than the bound; the value is its length in bytes.
    Longer(u64),
}

type Blobs = BTreeMap<(CompartmentId, ContentHash), Vec<u8>>;

#[derive(Debug, Default)]
pub struct InMemoryBlobStore {
    blobs: Mutex<Blobs>,
}

impl InMemoryBlobStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Blobs> {
        self.blobs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl BlobStore for InMemoryBlobStore {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let hash = ContentHash::of(bytes);
        self.lock()
            .entry((compartment, hash))
            .or_insert_with(|| bytes.to_vec());
        Ok(hash)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        Ok(self.lock().get(&(compartment, *hash)).cloned())
    }

    fn get_within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        Ok(match self.lock().get(&(compartment, *hash)) {
            None => BoundedBlob::Absent,
            Some(bytes) if bytes.len() as u64 > bound => BoundedBlob::Longer(bytes.len() as u64),
            Some(bytes) => BoundedBlob::Within(bytes.clone()),
        })
    }
}

/// The suite panics at the first broken rule. It writes only into compartments it mints from `run`, so a caller
/// over a shared store passes a fresh `run` for each call.
pub fn conformance(store: &dyn BlobStore, run: u64) {
    let compartment = |draw: u16| {
        let draw = (u128::from(run) << 16) | u128::from(draw);
        CompartmentId::of(
            ScopeId::mint(Timestamp::from_millis(0), draw)
                .expect("time 0 lies inside the id range"),
        )
    };
    let (home, other) = (compartment(1), compartment(2));
    let get = |compartment: CompartmentId, hash: &ContentHash| {
        store.get(compartment, hash).expect("get answers")
    };
    let mut bytes = format!("conformance blob {run:x}").into_bytes();
    bytes.extend_from_slice(b"\0\xff\xfe\r\n");
    let hash = ContentHash::of(&bytes);

    assert_eq!(get(home, &hash), None, "a fresh compartment holds nothing");
    for _ in 0..2 {
        assert_eq!(
            store.put(home, &bytes),
            Ok(hash),
            "the same bytes put twice in one compartment give one hash"
        );
    }
    assert_eq!(get(home, &hash), Some(bytes.clone()), "the bytes read back");
    assert_eq!(
        get(other, &hash),
        None,
        "a hash put in one compartment is absent from another"
    );

    let empty = ContentHash::of(b"");
    assert_eq!(
        get(home, &empty),
        None,
        "empty bytes are absent before their put"
    );
    assert_eq!(
        store.put(home, b""),
        Ok(empty),
        "empty bytes are a blob too"
    );
    assert_eq!(get(home, &empty), Some(Vec::new()), "empty bytes read back");
    assert_eq!(
        get(other, &empty),
        None,
        "empty bytes put in one compartment are absent from another"
    );
    assert_eq!(
        get(home, &hash),
        Some(bytes.clone()),
        "a second blob leaves the first"
    );

    let within = |compartment: CompartmentId, hash: &ContentHash, bound: u64| {
        store
            .get_within(compartment, hash, bound)
            .expect("get_within answers")
    };
    let len = bytes.len() as u64;
    for bound in [len, len + 1, u64::MAX] {
        assert_eq!(
            within(home, &hash, bound),
            BoundedBlob::Within(bytes.clone()),
            "a read within the blob's length or more answers its bytes"
        );
    }
    for bound in [len - 1, 0] {
        assert_eq!(
            within(home, &hash, bound),
            BoundedBlob::Longer(len),
            "a read within less than the blob's length answers that length"
        );
    }
    assert_eq!(
        within(home, &empty, 0),
        BoundedBlob::Within(Vec::new()),
        "the empty blob read within 0 answers no bytes"
    );
    let missing = ContentHash::of(format!("conformance blob {run:x} never put").as_bytes());
    for bound in [0, len, u64::MAX] {
        for (compartment, key) in [(home, &missing), (other, &hash)] {
            assert_eq!(
                within(compartment, key, bound),
                BoundedBlob::Absent,
                "a read within a bound of a missing key or of a hash of the other compartment is absent"
            );
        }
    }
    assert_eq!(
        get(home, &hash),
        Some(bytes.clone()),
        "get answers the bytes after reads within a bound"
    );

    let own = format!("conformance blob {run:x} of the other compartment").into_bytes();
    let own_hash = ContentHash::of(&own);
    assert_eq!(
        store.put(other, &own),
        Ok(own_hash),
        "the other compartment takes its own blob"
    );
    assert_eq!(
        get(home, &own_hash),
        None,
        "a blob of the other compartment is absent from the first"
    );
    let own_len = own.len() as u64;
    for (compartment, key, key_len) in [
        (home, &own_hash, own_len),
        (other, &hash, len),
        (other, &empty, 0),
    ] {
        for bound in [0, key_len, u64::MAX] {
            assert_eq!(
                within(compartment, key, bound),
                BoundedBlob::Absent,
                "a read within a bound of a hash that only the other compartment holds is absent"
            );
        }
    }
    assert_eq!(
        store.put(other, &bytes),
        Ok(hash),
        "the same bytes put in a second compartment give the same hash"
    );
    for compartment in [home, other] {
        assert_eq!(
            get(compartment, &hash),
            Some(bytes.clone()),
            "the same bytes in two compartments are two blobs, each read back"
        );
    }
    assert_eq!(
        get(other, &own_hash),
        Some(own),
        "the other compartment keeps its own blob"
    );
}
