//! `BlobStore` addresses payloads by compartment and content hash.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::port_error::PortError;
use crate::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

/// Each compartment exposes only the blobs stored in it.
///
/// The default `get_within` loads the full payload even when it returns `BoundedBlob::Longer`.
/// Adapters that store payloads must override it and check the stored length before copying bytes.
pub trait BlobStore: Send + Sync {
    /// `put` stores `bytes` in `compartment` and returns [`ContentHash::of`] the bytes. A second put of the same
    /// bytes in the same compartment returns the same hash and keeps one blob.
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError>;

    /// On `Ok` every payload of the batch is stored as `put` stores it, the hashes stand in input order, and
    /// the compartment keeps one blob a hash; an `Err` leaves open which of the payloads were stored, as a
    /// failed run of puts does.
    ///
    /// The default body calls `put` once a payload in input order, stops at the first `Err` and returns it, so
    /// the payloads ahead of the failed put stay stored; for an empty batch it answers `Ok` with no hash. See
    /// `docs/decisions/226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`.
    fn put_batch(
        &self,
        compartment: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        payloads
            .iter()
            .map(|bytes| self.put(compartment, bytes))
            .collect()
    }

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
        get(other, &hash),
        None,
        "the other compartment still lacks the first blob"
    );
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

    for compartment in [home, other] {
        assert_eq!(
            store.put_batch(compartment, &[]),
            Ok(Vec::new()),
            "an empty batch gives no hash"
        );
    }
    let new = format!("conformance batch {run:x}").into_bytes();
    let second = format!("conformance batch {run:x}, its second new payload").into_bytes();
    let batch: [&[u8]; 4] = [&new, &bytes, &new, &second];
    let hashes: Vec<ContentHash> = batch
        .iter()
        .map(|payload| ContentHash::of(payload))
        .collect();
    for call in ["first", "second"] {
        assert_eq!(
            store.put_batch(home, &batch),
            Ok(hashes.clone()),
            "a batch gives one hash a payload in input order, on its {call} call"
        );
        for (payload, hash) in batch.iter().zip(&hashes) {
            assert_eq!(
                get(home, hash),
                Some(payload.to_vec()),
                "each payload of a batch reads back after its {call} call"
            );
        }
        for payload in [&new, &second] {
            assert_eq!(
                get(other, &ContentHash::of(payload)),
                None,
                "a batch's new payload is absent from the other compartment after its {call} call"
            );
        }
        assert_eq!(
            get(home, &empty),
            Some(Vec::new()),
            "a blob outside the batch keeps its bytes after its {call} call"
        );
    }
    for (payload, hash) in batch.iter().zip(&hashes) {
        assert_eq!(
            store.put(home, payload),
            Ok(*hash),
            "a put of a batch's payload gives the batch's hash"
        );
    }
    let other_only =
        format!("conformance batch {run:x}, new to the other compartment").into_bytes();
    let other_hash = ContentHash::of(&other_only);
    assert_eq!(
        store.put_batch(other, &[&other_only]),
        Ok(vec![other_hash]),
        "a payload new to every compartment is batched into the other compartment"
    );
    assert_eq!(
        get(other, &other_hash),
        Some(other_only),
        "a payload batched into the other compartment alone reads back from it"
    );
    assert_eq!(
        get(home, &other_hash),
        None,
        "a payload batched into the other compartment alone is absent from the first"
    );
    let new_hash = ContentHash::of(&new);
    assert_eq!(
        store.put_batch(other, &[&new]),
        Ok(vec![new_hash]),
        "a payload held in one compartment is batched into another"
    );
    for compartment in [home, other] {
        assert_eq!(
            get(compartment, &new_hash),
            Some(new.clone()),
            "a payload batched into two compartments reads back from each"
        );
    }
    assert_eq!(
        get(other, &hash),
        Some(bytes.clone()),
        "a blob of the other compartment outside its batch keeps its bytes"
    );
    let second_hash = ContentHash::of(&second);
    assert_eq!(
        get(other, &second_hash),
        None,
        "a payload held in one compartment is absent from the other ahead of its batch there"
    );
    let pair: [&[u8]; 2] = [&second, &bytes];
    assert_eq!(
        store.put_batch(other, &pair),
        Ok(vec![second_hash, hash]),
        "a batch of a payload held in another compartment and one held here gives both hashes in order"
    );
    for compartment in [home, other] {
        for (payload, payload_hash) in pair.iter().zip([second_hash, hash]) {
            assert_eq!(
                get(compartment, &payload_hash),
                Some(payload.to_vec()),
                "each payload of a batch into a second compartment reads back from both"
            );
        }
    }
    assert_eq!(
        get(other, &new_hash),
        Some(new.clone()),
        "a blob outside a batch of two keeps its bytes"
    );
    assert_eq!(
        get(home, &empty),
        Some(Vec::new()),
        "empty bytes stand in the first compartment ahead of their batch into the other"
    );
    assert_eq!(
        get(other, &empty),
        None,
        "empty bytes are absent from the other compartment ahead of its batch"
    );
    assert_eq!(
        store.put_batch(other, &[b""]),
        Ok(vec![empty]),
        "a batch of one empty payload gives one hash"
    );
    for compartment in [home, other] {
        assert_eq!(
            get(compartment, &empty),
            Some(Vec::new()),
            "the empty payload of a batch reads back from both compartments"
        );
    }
    assert_eq!(
        get(other, &new_hash),
        Some(new),
        "a blob outside a batch of one empty payload keeps its bytes"
    );

    let long: Vec<u8> = bytes.iter().copied().cycle().take(65_537).collect();
    let long_hash = ContentHash::of(&long);
    for put in 1..=3 {
        assert_eq!(
            store.put(home, &long),
            Ok(long_hash),
            "a long blob gives the hash of all its bytes on put {put} of three in a row"
        );
        assert_eq!(
            get(home, &long_hash).map(|read| (read.len(), read == long)),
            Some((long.len(), true)),
            "a long blob reads back whole after put {put} of three in a row"
        );
    }
    assert_eq!(
        store.put(home, b""),
        Ok(empty),
        "a second put of empty bytes gives their hash"
    );
    let many: Vec<Vec<u8>> = (0..96)
        .map(|number| format!("conformance blob {run:x} number {number}").into_bytes())
        .collect();
    for (number, blob) in many.iter().enumerate() {
        assert_eq!(
            store.put(home, blob),
            Ok(ContentHash::of(blob)),
            "blob number {number} of many in one compartment gives the hash of its bytes"
        );
    }
    for (number, blob) in many.into_iter().enumerate() {
        assert_eq!(
            get(home, &ContentHash::of(&blob)),
            Some(blob),
            "blob number {number} of many in one compartment reads back"
        );
    }
    for (key, blob) in [(&hash, &bytes), (&long_hash, &long)] {
        assert_eq!(
            get(home, key).map(|read| (read.len(), read == *blob)),
            Some((blob.len(), true)),
            "an earlier blob reads back whole behind the numbered blobs"
        );
    }
    assert_eq!(get(home, &empty), Some(Vec::new()), "the empty blob stays");
    let home_bits = u128::from_be_bytes(home.scope().to_bytes());
    let later = CompartmentId::of(
        ScopeId::mint(Timestamp::from_millis(1), home_bits)
            .expect("time 1 lies inside the id range"),
    );
    for key in [&hash, &empty] {
        assert_eq!(
            get(later, key),
            None,
            "a compartment that differs from another in its time bits alone holds none of its blobs"
        );
    }
    assert_eq!(
        get(later, &long_hash).map(|read| read.len()),
        None,
        "a compartment that differs from another in its time bits alone holds none of its blobs"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port_error::PortErrorKind;

    /// `Recorded` exposes the default `put_batch` call order by recording every `put`, failed attempts included.
    /// `Recorded` uses the default [`BlobStore::get_within`] implementation.
    #[derive(Default)]
    struct Recorded {
        inner: InMemoryBlobStore,
        puts: Mutex<Vec<(CompartmentId, Vec<u8>)>>,
        fails: Option<(&'static [u8], PortErrorKind)>,
    }

    const FAILED: &str = "a scripted put failure";

    impl Recorded {
        fn puts(&self) -> Vec<(CompartmentId, Vec<u8>)> {
            self.puts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
    }

    fn home() -> CompartmentId {
        CompartmentId::of(
            ScopeId::mint(Timestamp::from_millis(0), 1).expect("time 0 lies inside the id range"),
        )
    }

    impl BlobStore for Recorded {
        fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            self.puts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((compartment, bytes.to_vec()));
            match self.fails {
                Some((payload, kind)) if payload == bytes => Err(PortError::new(kind, FAILED)),
                _ => self.inner.put(compartment, bytes),
            }
        }

        fn get(
            &self,
            compartment: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, PortError> {
            self.inner.get(compartment, hash)
        }
    }

    #[test]
    fn the_default_batch_puts_each_payload_once_in_input_order() {
        let store = Recorded::default();
        let at = home();
        let batch: [&[u8]; 4] = [b"second", b"first", b"second", b""];
        assert_eq!(
            store.put_batch(at, &batch),
            Ok(batch.iter().map(|bytes| ContentHash::of(bytes)).collect()),
            "one hash a payload in input order"
        );
        let puts: Vec<(CompartmentId, Vec<u8>)> =
            batch.iter().map(|bytes| (at, bytes.to_vec())).collect();
        assert_eq!(
            store.puts(),
            puts,
            "one put a payload in input order, the equal payload's again"
        );
    }

    #[test]
    fn the_default_batch_stops_at_its_first_failed_put_and_returns_that_error() {
        let batch: [&[u8]; 4] = [b"first", b"second", b"third", b"second"];
        let kinds = [
            PortErrorKind::Unavailable,
            PortErrorKind::Refused,
            PortErrorKind::OutcomeUnknown,
        ];
        for (kind, failing) in kinds.into_iter().zip(0..) {
            let store = Recorded {
                fails: Some((batch[failing], kind)),
                ..Recorded::default()
            };
            let at = home();
            assert_eq!(
                store.put_batch(at, &batch),
                Err(PortError::new(kind, FAILED)),
                "{kind:?}: the batch returns the error of its first failed put unchanged"
            );
            let puts: Vec<(CompartmentId, Vec<u8>)> = batch[..=failing]
                .iter()
                .map(|bytes| (at, bytes.to_vec()))
                .collect();
            assert_eq!(
                store.puts(),
                puts,
                "{kind:?}: one put a payload through the failed one, and none behind it"
            );
            for bytes in batch {
                let stored = batch[..failing].contains(&bytes).then(|| bytes.to_vec());
                assert_eq!(
                    store.inner.get(at, &ContentHash::of(bytes)),
                    Ok(stored),
                    "{kind:?}: the payloads ahead of the failed put stay stored, and no other"
                );
            }
        }
    }

    #[test]
    fn the_default_bounded_read_gives_the_bytes_from_a_bound_of_their_length_on() {
        let (store, at) = (Recorded::default(), home());
        let hash = store.put(at, b"four").expect("put answers");
        let within = || BoundedBlob::Within(b"four".to_vec());
        for (bound, answer) in [(3, BoundedBlob::Longer(4)), (4, within()), (5, within())] {
            assert_eq!(
                store.get_within(at, &hash, bound),
                Ok(answer),
                "the trait's default body reads four bytes within {bound}"
            );
        }
    }
}
