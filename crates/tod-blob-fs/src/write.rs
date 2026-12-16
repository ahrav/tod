use std::fs::File;
use std::os::unix::fs::FileExt;
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, ffi, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{ErrorClass, Failure, Fault, settle, write_failure};
use crate::file::sidecar;
use crate::{Durability, FsBlobStore, State};

/// The probe answers only for a row whose own stored hash is the payload's. Unary `+` disqualifies
/// `+b.hash=?1` as an index lookup constraint.
const PROBE: &str =
    "SELECT b.data=?2 FROM blob a, blob b WHERE a.hash=?1 AND b.id=a.id AND +b.hash=?1;";
/// The stored-hash check protects a row of another hash that the hash index names as the conflict.
const UPSERT: &str = "INSERT INTO blob(hash,data) VALUES(?1,?2) ON CONFLICT(hash) DO UPDATE SET data=?2 WHERE hash=excluded.hash AND data IS NOT excluded.data;";
const BEGIN: &str = "begin the write";
const COMMIT: &str = "commit the payload";
const CHECK: &str = "check the written payload";
const RETIRE: &str = "close a connection left inside its transaction";
const EMPTY: &str = "empty the compartment's log";
const PAUSE: Duration = Duration::from_millis(1);
const UNCOUNTED: (i64, i64, i64) = (1, -1, -1);
const NO_CHECKPOINT_ON_CLOSE: DbConfig = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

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
                let failed = |error: std::io::Error| {
                    Fault::io("sync the compartment's log", &error)
                        .quarantine(PortErrorKind::Unavailable)
                };
                let log = File::open(sidecar(&self.path(compartment), "-wal")).map_err(failed)?;
                let held = log.read_at(&mut [0; 1], 0).map_err(failed)? > 0;
                let step = if held {
                    empty(&entry.connection)
                } else {
                    Ok(())
                };
                let step = step.and_then(|()| log.sync_all().map_err(failed));
                if held && step.as_ref().is_err_and(|failure| failure.fault.is_some()) {
                    drop(entry.connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, true));
                }
                step?;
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
        Ok(())
    }
}

/// `(0, 0, 0)` confirms that the checkpoint truncated the WAL.
fn empty(connection: &Connection) -> Result<(), Failure> {
    let busy = Fault {
        step: EMPTY,
        class: ErrorClass::Busy,
        code: ffi::SQLITE_BUSY,
    };
    let failed = |error: rusqlite::Error| {
        let fault = Fault::engine(EMPTY, &error);
        if fault.class == ErrorClass::Busy {
            fault.usable()
        } else {
            fault.quarantine(PortErrorKind::Unavailable)
        }
    };
    let began = Instant::now();
    loop {
        let answer: (i64, i64, i64) = connection
            .query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(failed)?;
        match answer {
            (0, 0, 0) => {
                return connection.release_memory().map_err(|error| {
                    Fault::engine(EMPTY, &error).quarantine(PortErrorKind::Unavailable)
                });
            }
            UNCOUNTED => {}
            (1, _, _) => return Err(busy.usable()),
            _ => return Err(Fault::other(EMPTY).quarantine(PortErrorKind::Unavailable)),
        }
        let timeout: u32 = connection
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .map_err(failed)?;
        let timeout = Duration::from_millis(timeout.into());
        thread::sleep(PAUSE.min(timeout.saturating_sub(began.elapsed())));
        if began.elapsed() >= timeout {
            return Err(busy.usable());
        }
    }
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
