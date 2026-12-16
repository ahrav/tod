use std::fs::File;

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{Failure, Fault, settle, write_failure};
use crate::file::sidecar;
use crate::{Durability, FsBlobStore, State};

/// PROBE uses the indexed id to verify the candidate against the blob row's stored hash, and reads the row's data
/// only where that hash matches.
const PROBE: &str =
    "SELECT iif(hash=?1, data=?2) FROM blob WHERE id=(SELECT id FROM blob WHERE hash=?1);";
/// UPSERT's conflict update also requires the row's stored hash, since a damaged unique index can name another row.
const UPSERT: &str = "INSERT INTO blob (hash, data) VALUES (?1, ?2) ON CONFLICT (hash) DO UPDATE SET data = ?2 WHERE hash = ?1 AND data IS NOT ?2;";
const BEGIN: &str = "begin the write";
const COMMIT: &str = "commit the payload";
const CHECK: &str = "check the written payload";
const RETIRE: &str = "close a connection left inside its transaction";

impl FsBlobStore {
    pub(crate) fn put_bytes(
        &self,
        compartment: CompartmentId,
        bytes: &[u8],
    ) -> Result<ContentHash, PortError> {
        let hash = ContentHash::of(bytes);
        self.put_rows(compartment, &[(hash, bytes)]).map(|()| hash)
    }

    pub(crate) fn put_batch_bytes(
        &self,
        compartment: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        if payloads.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(fault) = self.lock().fault {
            return Err(quarantined(fault));
        }
        let rows: Vec<(ContentHash, &[u8])> = payloads
            .iter()
            .map(|bytes| (ContentHash::of(bytes), *bytes))
            .collect();
        self.put_rows(compartment, &rows)?;
        Ok(rows.into_iter().map(|(hash, _)| hash).collect())
    }

    /// The write path of `put` and of a batch: the rows that the probe finds unstored go into one transaction
    /// with one commit, and each failure takes the class, quarantine and fault of its step.
    fn put_rows(
        &self,
        compartment: CompartmentId,
        rows: &[(ContentHash, &[u8])],
    ) -> Result<(), PortError> {
        let mut state = self.lock();
        if let Some(fault) = state.fault {
            return Err(quarantined(fault));
        }
        let mut written = self.write(&mut state, compartment, rows);
        if let Err(failure) = &mut written
            && retire(&mut state, compartment)
        {
            failure.fault.get_or_insert(Fault::other(RETIRE));
        }
        settle(&mut state, written)
    }

    fn write(
        &self,
        state: &mut State,
        compartment: CompartmentId,
        rows: &[(ContentHash, &[u8])],
    ) -> Result<(), Failure> {
        if self.opened(state, compartment)?.is_none() {
            self.build(compartment)?;
        }
        let entry = self
            .opened(state, compartment)?
            .ok_or_else(|| Fault::other("find the built compartment's file").usable())?;
        if !entry.synced {
            self.sync_root()
                .map_err(|fault| fault.quarantine(PortErrorKind::Unavailable))?;
            if self.durability == Durability::Full {
                File::open(sidecar(&self.path(compartment), "-wal"))
                    .and_then(|log| log.sync_all())
                    .map_err(|error| {
                        Fault::io("sync the compartment's log", &error)
                            .quarantine(PortErrorKind::Unavailable)
                    })?;
            }
            entry.synced = true;
        }
        let connection = &entry.connection;
        let mut unstored = Vec::new();
        for row @ (hash, bytes) in rows {
            let held = holds(connection, hash, bytes)
                .map_err(|error| write_failure("probe for the payload", &error, true))?;
            if !held {
                unstored.push(row);
            }
        }
        if unstored.is_empty() {
            return Ok(());
        }
        let guard = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)
            .map_err(|error| write_failure(BEGIN, &error, true))?;
        if connection.is_autocommit() {
            return Err(Fault::other(BEGIN).quarantine(PortErrorKind::Unavailable));
        }
        for (hash, bytes) in unstored {
            guard
                .execute(UPSERT, params![&hash.as_bytes()[..], bytes])
                .map_err(|error| write_failure("write the payload", &error, false))?;
            let stored = holds(connection, hash, bytes)
                .map_err(|error| write_failure(CHECK, &error, false))?;
            if !stored {
                return Err(Fault::other(CHECK).quarantine(PortErrorKind::Unavailable));
            }
        }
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

/// Whether the file holds a row of `hash` whose bytes equal `bytes`.
fn holds(
    connection: &rusqlite::Connection,
    hash: &ContentHash,
    bytes: &[u8],
) -> rusqlite::Result<bool> {
    connection
        .query_row(PROBE, params![&hash.as_bytes()[..], bytes], |row| {
            row.get::<_, Option<bool>>(0)
        })
        .optional()
        .map(|found| found == Some(Some(true)))
}

fn quarantined(fault: Fault) -> PortError {
    PortError::new(
        PortErrorKind::Unavailable,
        &format!("the handle is quarantined by its first fault: {fault}"),
    )
}

fn retire(state: &mut State, compartment: CompartmentId) -> bool {
    let Some(entry) = state.open.get(&compartment) else {
        return false;
    };
    if !entry.connection.is_autocommit() {
        let _ = entry.connection.execute_batch("ROLLBACK");
    }
    let stuck = !entry.connection.is_autocommit();
    if stuck {
        state.open.remove(&compartment);
    }
    stuck
}
