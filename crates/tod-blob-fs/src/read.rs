use rusqlite::OptionalExtension;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::Failure;
use crate::write::{read_failure, settle};
use crate::{FsBlobStore, State};

const READ: &str = "SELECT data FROM blob WHERE hash = ?1;";

impl FsBlobStore {
    pub(crate) fn get_bytes(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        let data = {
            let mut state = self.lock();
            let read = self.read(&mut state, compartment, hash);
            settle(&mut state, read)?
        };
        match data {
            Some(bytes) if ContentHash::of(&bytes) != *hash => Err(PortError::new(
                PortErrorKind::Refused,
                "the stored bytes do not match their hash",
            )),
            data => Ok(data),
        }
    }

    fn read(
        &self,
        state: &mut State,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, Failure> {
        let Some(entry) = self.opened(state, compartment)? else {
            return Ok(None);
        };
        entry
            .connection
            .query_row(READ, [&hash.as_bytes()[..]], |row| row.get(0))
            .optional()
            .map_err(|error| read_failure("read the payload", &error))
    }
}
