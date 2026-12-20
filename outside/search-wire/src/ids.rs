use tod_core::ports::record_store::RecordKind;
use tod_core::records::{CompartmentId, Key};

#[must_use]
pub fn space(compartment: CompartmentId) -> Vec<u8> {
    compartment.scope().to_bytes().to_vec()
}

/// The kind prefix distinguishes document IDs for keys of different kinds with identical key bytes.
#[must_use]
pub fn doc(key: &Key) -> Vec<u8> {
    [&[key.kind().code()][..], &key.to_bytes()].concat()
}

#[must_use]
pub fn key(doc: &[u8]) -> Option<Key> {
    let (code, bytes) = doc.split_first()?;
    let kind = RecordKind::ALL
        .into_iter()
        .find(|kind| kind.code() == *code)?;
    Key::from_bytes(kind, bytes).ok()
}
