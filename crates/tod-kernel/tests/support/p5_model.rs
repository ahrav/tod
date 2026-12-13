//! The model path's test support: a blob store wrapper that keeps the bytes of each put and fails one chosen
//! put or the next get, and readers of a run's stored entries.

use std::sync::{Arc, Mutex};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{InMemoryRecordStore, Record, RecordStore};
use tod_core::records::{CompartmentId, ContentHash, Key, PayloadRef, TraceEntry, TraceId};

use super::support::locked;

/// Forwards every call to `inner`. It keeps the bytes of each put in call order, refuses the first put of the
/// armed bytes, and refuses the first get after `fail_next_get`. Each refusal is counted and names its hash.
pub struct Blobs {
    inner: Arc<dyn BlobStore>,
    puts: Mutex<Vec<Vec<u8>>>,
    put_fault: Mutex<Option<(Vec<u8>, PortError)>>,
    get_fault: Mutex<Option<PortError>>,
    refused: Mutex<Vec<ContentHash>>,
}

impl Blobs {
    pub fn over(inner: Arc<dyn BlobStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            puts: Mutex::new(Vec::new()),
            put_fault: Mutex::new(None),
            get_fault: Mutex::new(None),
            refused: Mutex::new(Vec::new()),
        })
    }

    /// The bytes of every put that reached this wrapper, refused ones among them, in call order.
    pub fn puts(&self) -> Vec<Vec<u8>> {
        locked(&self.puts).clone()
    }

    pub fn fail_put_of(&self, bytes: &[u8], error: PortError) {
        *locked(&self.put_fault) = Some((bytes.to_vec(), error));
    }

    pub fn fail_next_get(&self, error: PortError) {
        *locked(&self.get_fault) = Some(error);
    }

    /// The hash of each refused put or get, in order.
    pub fn refused(&self) -> Vec<ContentHash> {
        locked(&self.refused).clone()
    }
}

impl BlobStore for Blobs {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        locked(&self.puts).push(bytes.to_vec());
        let mut armed = locked(&self.put_fault);
        if armed.as_ref().is_some_and(|(chosen, _)| chosen == bytes) {
            let (_, error) = armed.take().expect("an armed put fault");
            locked(&self.refused).push(ContentHash::of(bytes));
            return Err(error);
        }
        drop(armed);
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        if let Some(error) = locked(&self.get_fault).take() {
            locked(&self.refused).push(*hash);
            return Err(error);
        }
        self.inner.get(compartment, hash)
    }
}

/// The trace entry at `id`, read through `observer`, or `None` where it is absent.
pub fn entry_at(observer: &InMemoryRecordStore, id: TraceId) -> Option<TraceEntry> {
    let row = observer.get(&Key::TraceEntry(id)).unwrap()?;
    match row.into_record() {
        Record::TraceEntry(entry) => Some(entry),
        other => panic!("{other:?} under a trace key"),
    }
}

/// The stored payload of `entry`, read from `blobs` in the entry's compartment.
pub fn payload_of(blobs: &dyn BlobStore, entry: &TraceEntry) -> Vec<u8> {
    let PayloadRef::Stored(hash) = entry.payload_ref else {
        panic!("the entry's payload is stored: {entry:?}")
    };
    let bytes = blobs.get(entry.compartment, &hash).unwrap();
    bytes.expect("the entry's payload blob stands")
}
