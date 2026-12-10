use rusqlite::{Connection, OptionalExtension, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{ErrorClass, Failure, Fault};
use crate::root::sync_dir;
use crate::{FsBlobStore, State};

const PROBE: &str = "SELECT data = ?2 FROM blob WHERE hash = ?1;";
const UPSERT: &str = "INSERT INTO blob (hash, data) VALUES (?1, ?2) ON CONFLICT (hash) DO UPDATE SET data = excluded.data WHERE blob.data IS NOT excluded.data;";
const TOO_BIG: i32 = 18;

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
        let Some(entry) = self.opened(state, compartment)? else {
            return Err(Fault::other("find the built compartment's file").usable());
        };
        if !entry.synced {
            sync_dir(&self.root).map_err(|error| {
                Fault::io("sync the root", &error).quarantine(PortErrorKind::Unavailable)
            })?;
            entry.synced = true;
        }
        let connection = &entry.connection;
        let key = &hash.as_bytes()[..];
        match connection
            .query_row(PROBE, params![key, bytes], |row| row.get::<_, bool>(0))
            .optional()
        {
            Ok(Some(true)) => return Ok(()),
            Ok(_) => {}
            Err(error) => return Err(read_failure("probe for the payload", &error)),
        }
        connection
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|error| write_failure("begin the write", &error))?;
        if let Err(error) = connection.execute(UPSERT, params![key, bytes]) {
            rollback(connection);
            return Err(write_failure("write the payload", &error));
        }
        connection.execute_batch("COMMIT").map_err(|error| {
            rollback(connection);
            Fault::engine("commit the payload", &error).quarantine(PortErrorKind::OutcomeUnknown)
        })
    }
}

fn rollback(connection: &Connection) {
    if !connection.is_autocommit() {
        let _ = connection.execute_batch("ROLLBACK");
    }
}

fn write_failure(step: &'static str, error: &rusqlite::Error) -> Failure {
    let fault = Fault::engine(step, error);
    match (fault.class, fault.code & 0xff) {
        (ErrorClass::Busy, _) => fault.usable(),
        (_, TOO_BIG) => fault.refused(),
        _ => fault.quarantine(PortErrorKind::Unavailable),
    }
}

pub(crate) fn read_failure(step: &'static str, error: &rusqlite::Error) -> Failure {
    let fault = Fault::engine(step, error);
    match (fault.class, fault.code & 0xff) {
        (ErrorClass::Corrupt, _) => fault.quarantine(PortErrorKind::Unavailable),
        (_, TOO_BIG) => fault.refused(),
        _ => fault.usable(),
    }
}

pub(crate) fn settle<T>(state: &mut State, result: Result<T, Failure>) -> Result<T, PortError> {
    result.map_err(|failure| {
        if let Some(fault) = failure.fault {
            state.fault.get_or_insert(fault);
        }
        failure.error
    })
}
