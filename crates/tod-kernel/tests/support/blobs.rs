//! `BlobLog` records each `put` and `get` before forwarding the call.

use std::sync::{Arc, Mutex};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash};

use super::rig::{Rig, locked};

pub struct BlobLog {
    inner: Arc<dyn BlobStore>,
    pub gets: Mutex<Vec<(CompartmentId, ContentHash)>>,
    pub puts: Mutex<Vec<(CompartmentId, Vec<u8>)>>,
}

impl BlobLog {
    /// Each `over` call creates a separate log for the rig's shared blob store.
    pub fn over(rig: &Rig) -> Arc<Self> {
        Self::wrapping(rig.ports.ports().blob_store)
    }

    pub fn wrapping(inner: Arc<dyn BlobStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            gets: Mutex::default(),
            puts: Mutex::default(),
        })
    }

    /// `stored` returns a snapshot of `put` attempts in log insertion order, including attempts that fail.
    pub fn stored(&self) -> Vec<(CompartmentId, Vec<u8>)> {
        locked(&self.puts).clone()
    }
}

impl BlobStore for BlobLog {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        locked(&self.puts).push((compartment, bytes.to_vec()));
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        locked(&self.gets).push((compartment, *hash));
        self.inner.get(compartment, hash)
    }
}
