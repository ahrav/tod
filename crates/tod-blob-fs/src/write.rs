use std::fs::File;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{Failure, Fault, settle, write_failure};
use crate::file::sidecar;
use crate::{Durability, FsBlobStore, State};

const PROBE: &str = "SELECT data = ?2 FROM blob WHERE hash = ?1;";
const UPSERT: &str = "INSERT INTO blob (hash, data) VALUES (?1, ?2) ON CONFLICT (hash) DO UPDATE SET data = excluded.data WHERE blob.data IS NOT excluded.data;";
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
        let mut state = self.lock();
        if let Some(fault) = state.fault {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                &format!("the handle is quarantined by its first fault: {fault}"),
            ));
        }
        let mut written = self.write(&mut state, compartment, &hash, bytes);
        if let Err(failure) = &mut written
            && retire(&mut state, compartment)
        {
            failure.fault.get_or_insert(Fault::other(RETIRE));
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
            self.sync_root()
                .map_err(|fault| fault.quarantine(PortErrorKind::Unavailable))?;
            if self.durability == Durability::Full {
                let log = sidecar(&self.path(compartment), "-wal");
                if std::fs::symlink_metadata(&log).is_ok_and(|found| found.len() > 0) {
                    entry
                        .connection
                        .query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |row| {
                            row.get::<_, i64>(0)
                        })
                        .map_err(|error| {
                            Fault::engine("fold the compartment's log", &error)
                                .quarantine(PortErrorKind::Unavailable)
                        })?;
                }
                File::open(sidecar(&self.path(compartment), "-wal"))
                    .and_then(|log| log.sync_all())
                    .map_err(|error| {
                        Fault::io("sync the compartment's log", &error)
                            .quarantine(PortErrorKind::Unavailable)
                    })?;
            }
            entry.synced = true;
        }
        let key = &hash.as_bytes()[..];
        let connection = &entry.connection;
        let repeat = connection
            .query_row(PROBE, params![key, bytes], |row| {
                row.get::<_, Option<bool>>(0)
            })
            .optional()
            .map_err(|error| write_failure("probe for the payload", &error, true))?;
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
        let stored = connection
            .query_row(PROBE, params![key, bytes], |row| {
                row.get::<_, Option<bool>>(0)
            })
            .optional()
            .map_err(|error| write_failure(CHECK, &error, false))?;
        if stored != Some(Some(true)) {
            return Err(Fault::other(CHECK).quarantine(PortErrorKind::Unavailable));
        }
        connection.execute_batch("COMMIT").map_err(|error| {
            Fault::engine(COMMIT, &error).quarantine(PortErrorKind::OutcomeUnknown)
        })?;
        if !connection.is_autocommit() {
            return Err(Fault::other(COMMIT).quarantine(PortErrorKind::OutcomeUnknown));
        }
        drop(guard);
        let log = sidecar(&self.path(compartment), "-wal");
        if std::fs::symlink_metadata(log).is_ok_and(|found| found.len() >= COPY_BYTES) {
            copy(&mut entry.connection);
        }
        Ok(())
    }
}

/// The count of log frames at which a put copies the log into the compartment's file behind its commit.
const COPY_FRAMES: i64 = 1_000;
/// The length of a log of `COPY_FRAMES` of the engine's smallest frames.
const COPY_BYTES: u64 = COPY_FRAMES.unsigned_abs() * 536;

/// `copy` copies the log into the compartment's file where the log holds `COPY_FRAMES` frames or more, every
/// frame or none. It reads the log's frame count and copied count with the NOOP mode, which copies nothing,
/// and runs a FULL checkpoint under a busy handler that interrupts the connection at its first call. The
/// engine's copy loop tests the interrupt ahead of each frame, so a checkpoint that a reader behind the
/// log's end or a writer holds back copies nothing and leaves the copied count as it stood. A complete pass
/// syncs the file behind its copy. The put's answer stands whatever `copy` meets: the put's frames are
/// synced in the log.
fn copy(connection: &mut Connection) {
    let number = |row: &rusqlite::Row<'_>, at| row.get::<_, i64>(at);
    let reading = connection.query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
        Ok((number(row, 0)?, number(row, 1)?, number(row, 2)?))
    });
    let Ok((0, log, copied)) = reading else {
        return;
    };
    if log < COPY_FRAMES || log <= copied {
        return;
    }
    let Ok(wait) = connection.query_row("PRAGMA busy_timeout", [], |row| number(row, 0)) else {
        return;
    };
    let interrupt = connection.get_interrupt_handle();
    let handler = move |_| {
        interrupt.interrupt();
        false
    };
    if connection.busy_handler(Some(handler)).is_ok() {
        let _ = connection.query_row("PRAGMA main.wal_checkpoint(FULL)", [], |row| number(row, 0));
    }
    // The timeout call puts the engine's own handler back, and the statement behind it clears a pending
    // interrupt.
    let wait = std::time::Duration::from_millis(u64::try_from(wait).unwrap_or(0));
    let _ = connection.busy_timeout(wait);
    let _ = connection.query_row("PRAGMA busy_timeout", [], |row| number(row, 0));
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
