use std::sync::Mutex;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::entropy::Entropy;
use tod_core::records::{CompartmentId, ContentHash};

pub(super) struct Draws(pub(super) Mutex<Vec<u128>>);
impl Entropy for Draws {
    fn next_u128(&self) -> u128 {
        self.0.lock().expect("the draws").pop().expect("a draw")
    }
}

pub(super) struct Full;
impl BlobStore for Full {
    fn put(&self, _: CompartmentId, _: &[u8]) -> Result<ContentHash, PortError> {
        Err(PortError::new(PortErrorKind::Unavailable, "a full disk"))
    }
    fn get(&self, _: CompartmentId, _: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
        panic!("the word reads no blob")
    }
}
