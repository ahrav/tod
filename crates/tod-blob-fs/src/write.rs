use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{Failure, Fault, read_failure, settle, write_failure};
use crate::root::sync_dir;
use crate::{FsBlobStore, State};

const PROBE: &str = "SELECT data = ?2 FROM blob WHERE hash = ?1;";
const UPSERT: &str = "INSERT INTO blob (hash, data) VALUES (?1, ?2) ON CONFLICT (hash) DO UPDATE SET data = excluded.data WHERE blob.data IS NOT excluded.data;";

impl FsBlobStore {
    pub(crate) fn put_bytes(
        &self,
        compartment: CompartmentId,
        bytes: &[u8],
    ) -> Result<ContentHash, PortError> {
        let hash = ContentHash::of(bytes);
        let mut state = self.lock();
        if let Some(fault) = state.fault {
            return Err(fault.port(PortErrorKind::Unavailable));
        }
        let written = self.write(&mut state, compartment, &hash, bytes);
        settle(&mut state, written).map(|()| hash)
    }

    fn write(
        &self,
        state: &mut State,
        compartment: CompartmentId,
        hash: &ContentHash,
        bytes: &[u8],
    ) -> Result<(), Failure> {
        if self.opened(state, compartment)?.is_none() {
            self.build(compartment)?;
        }
        let entry = self
            .opened(state, compartment)?
            .ok_or_else(|| Fault::other("find the built compartment's file").usable())?;
        if !entry.synced {
            sync_dir(&self.root).map_err(|error| {
                Fault::io("sync the root", &error).quarantine(PortErrorKind::Unavailable)
            })?;
            entry.synced = true;
        }
        let key = &hash.as_bytes()[..];
        let repeat = entry
            .connection
            .query_row(PROBE, params![key, bytes], |row| row.get::<_, bool>(0))
            .optional()
            .map_err(|error| read_failure("probe for the payload", &error))?;
        if repeat == Some(true) {
            return Ok(());
        }
        let guard = Transaction::new_unchecked(&entry.connection, TransactionBehavior::Immediate)
            .map_err(|error| write_failure("begin the write", &error))?;
        guard
            .execute(UPSERT, params![key, bytes])
            .map_err(|error| write_failure("write the payload", &error))?;
        guard.commit().map_err(|error| {
            Fault::engine("commit the payload", &error).quarantine(PortErrorKind::OutcomeUnknown)
        })
    }
}
