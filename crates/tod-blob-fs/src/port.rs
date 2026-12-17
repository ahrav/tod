use tod_core::port_error::PortError;
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::records::{CompartmentId, ContentHash};

use crate::FsBlobStore;

impl BlobStore for FsBlobStore {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.put_bytes(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.get_bytes(compartment, hash)
    }

    fn get_within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        self.get_within_bytes(compartment, hash, bound)
    }
}
