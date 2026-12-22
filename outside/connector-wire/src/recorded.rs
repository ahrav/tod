//! `Recorded` keeps the bytes of each blob put.

use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash};

pub struct Recorded {
    inner: Arc<dyn BlobStore>,
    puts: Mutex<Vec<Vec<u8>>>,
}

impl Recorded {
    #[must_use]
    pub fn over(inner: Arc<dyn BlobStore>) -> Self {
        Self {
            inner,
            puts: Mutex::default(),
        }
    }

    #[must_use]
    pub fn puts(&self) -> Vec<Vec<u8>> {
        let puts = self.puts.lock().unwrap_or_else(PoisonError::into_inner);
        puts.clone()
    }
}

impl BlobStore for Recorded {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let mut puts = self.puts.lock().unwrap_or_else(PoisonError::into_inner);
        puts.push(bytes.to_vec());
        drop(puts);
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.inner.get(compartment, hash)
    }
}
