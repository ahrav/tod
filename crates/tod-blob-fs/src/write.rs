use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{Failure, Fault, settle, write_failure};
use crate::file::sidecar;
use crate::root::sync_dir;
use crate::{FsBlobStore, State};

const PROBE: &str = "SELECT data = ?2 FROM blob WHERE hash = ?1;";
const UPSERT: &str = "INSERT INTO blob (hash, data) VALUES (?1, ?2) ON CONFLICT (hash) DO UPDATE SET data = excluded.data WHERE blob.data IS NOT excluded.data;";
const BEGIN: &str = "begin the write";
const COMMIT: &str = "commit the payload";

impl FsBlobStore {
    pub(crate) fn put_bytes(
        &self,
        compartment: CompartmentId,
        bytes: &[u8],
    ) -> Result<ContentHash, PortError> {
        let hash = ContentHash::of(bytes);
        let mut state = self.lock();
        if let Some(fault) = state.fault {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                &format!("the handle is quarantined by its first fault: {fault}"),
            ));
        }
        let written = self.write(&mut state, compartment, &hash, bytes);
        if written.is_err() {
            retire(&mut state, compartment);
        }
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
            sync_log(&self.path(compartment)).map_err(|error| {
                Fault::io("sync the compartment's log", &error)
                    .quarantine(PortErrorKind::Unavailable)
            })?;
            entry.synced = true;
        }
        let key = &hash.as_bytes()[..];
        let connection = &entry.connection;
        let repeat = connection
            .query_row(PROBE, params![key, bytes], |row| {
                row.get::<_, Option<bool>>(0)
            })
            .optional()
            .map_err(|error| write_failure("probe for the payload", &error, false))?;
        if repeat == Some(Some(true)) {
            return Ok(());
        }
        let guard = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)
            .map_err(|error| write_failure(BEGIN, &error, true))?;
        if connection.is_autocommit() {
            return Err(Fault::other(BEGIN).quarantine(PortErrorKind::Unavailable));
        }
        guard
            .execute(UPSERT, params![key, bytes])
            .map_err(|error| write_failure("write the payload", &error, false))?;
        connection.execute_batch("COMMIT").map_err(|error| {
            Fault::engine(COMMIT, &error).quarantine(PortErrorKind::OutcomeUnknown)
        })?;
        if !connection.is_autocommit() {
            return Err(Fault::other(COMMIT).quarantine(PortErrorKind::OutcomeUnknown));
        }
        drop(guard);
        Ok(())
    }
}

fn retire(state: &mut State, compartment: CompartmentId) {
    let Some(entry) = state.open.get(&compartment) else {
        return;
    };
    if !entry.connection.is_autocommit() {
        let _ = entry.connection.execute_batch("ROLLBACK");
    }
    if !entry.connection.is_autocommit() {
        state.open.remove(&compartment);
    }
}

fn sync_log(path: &Path) -> std::io::Result<()> {
    match File::open(sidecar(path, "-wal")) {
        Ok(log) => log.sync_all(),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}
