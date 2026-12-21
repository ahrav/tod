use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash};

/// `Kept` records the bytes of each `put` before it forwards the call to `inner`.
pub struct Kept {
    inner: Arc<dyn BlobStore>,
    puts: Mutex<Vec<Vec<u8>>>,
}

impl Kept {
    pub fn over(inner: Arc<dyn BlobStore>) -> Self {
        Self {
            inner,
            puts: Mutex::default(),
        }
    }

    /// `taken` drains the recorded puts and returns one string per put. It decodes each as lossy UTF-8, trims
    /// trailing whitespace, and replaces each remaining `\n` with ` | `.
    pub fn taken(&self) -> Vec<String> {
        let mut puts = self.puts.lock().unwrap_or_else(PoisonError::into_inner);
        let text = |bytes: Vec<u8>| {
            String::from_utf8_lossy(&bytes)
                .trim_end()
                .replace('\n', " | ")
        };
        std::mem::take(&mut *puts).into_iter().map(text).collect()
    }
}

impl BlobStore for Kept {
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
