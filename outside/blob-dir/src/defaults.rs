//! `DefaultBodies` forwards `put` and `get` to a store and keeps the trait's default `put_batch` and
//! `get_within`.

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash};

#[derive(Debug)]
pub struct DefaultBodies<S>(pub S);

impl<S: BlobStore> BlobStore for DefaultBodies<S> {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.0.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.0.get(compartment, hash)
    }
}
