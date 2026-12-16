use std::fs::File;
use std::os::unix::fs::FileExt;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{Failure, Fault, extended_code, settle, write_failure};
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
                let failed = |error: std::io::Error| {
                    Fault::io("sync the compartment's log", &error)
                        .quarantine(PortErrorKind::Unavailable)
                };
                let path = sidecar(&self.path(compartment), "-wal");
                let log = File::options()
                    .read(true)
                    .write(true)
                    .open(&path)
                    .map_err(failed)?;
                // A buffered read waits for a truncation that another handle has in flight.
                if log.read_at(&mut [0], 0).map_err(failed)? > 0 {
                    const REWRITE: &str = "write the compartment's log again";
                    let written = rewrite(&entry.connection, &log).map_err(|error| {
                        let fault = Fault::engine(REWRITE, &error);
                        // A write lock that stays busy leaves the handle usable and the put unwritten.
                        if matches!(extended_code(&error) & 0xff, 5 | 6) {
                            fault.usable()
                        } else {
                            fault.quarantine(PortErrorKind::Unavailable)
                        }
                    })?;
                    written.map_err(|error| {
                        Fault::io(REWRITE, &error).quarantine(PortErrorKind::Unavailable)
                    })?;
                    empty(&mut entry.connection)?;
                }
                log.sync_all().map_err(failed)?;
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
/// and runs a FULL checkpoint through `pass`. A complete pass syncs the file behind its copy. The put's
/// answer stands whatever `copy` meets: the put's frames are synced in the log.
fn copy(connection: &mut Connection) {
    let number = |row: &rusqlite::Row<'_>, at| row.get::<_, i64>(at);
    let reading = connection.query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
        Ok((number(row, 0)?, number(row, 1)?, number(row, 2)?))
    });
    let Ok((0, log, copied)) = reading else {
        return;
    };
    if log >= COPY_FRAMES && log > copied {
        let _ = pass(connection, "PRAGMA main.wal_checkpoint(FULL)");
    }
}

/// `pass` runs one checkpoint statement under a busy handler that interrupts the connection at its first
/// call, and answers the statement's row: the busy field, the log's frame count and the copied count. The
/// engine's copy loop tests the interrupt ahead of each frame, so a checkpoint that a reader behind the
/// log's end or a writer holds back copies nothing and leaves the copied count as it stood. The timeout
/// call behind the statement puts the engine's own handler back, and the reading behind it clears a pending
/// interrupt.
fn pass(connection: &mut Connection, sql: &str) -> rusqlite::Result<(i64, i64, i64)> {
    let number = |row: &rusqlite::Row<'_>, at| row.get::<_, i64>(at);
    let wait = connection.query_row("PRAGMA busy_timeout", [], |row| number(row, 0))?;
    let interrupt = connection.get_interrupt_handle();
    let handler = move |_| {
        interrupt.interrupt();
        false
    };
    let answer = connection.busy_handler(Some(handler)).and_then(|()| {
        connection.query_row(sql, [], |row| {
            Ok((number(row, 0)?, number(row, 1)?, number(row, 2)?))
        })
    });
    let wait = std::time::Duration::from_millis(u64::try_from(wait).unwrap_or(0));
    connection.busy_timeout(wait)?;
    connection.query_row("PRAGMA busy_timeout", [], |row| number(row, 0))?;
    answer
}

/// `rewrite` writes the log's header and frames again and syncs them, under the write lock, ahead of the
/// first-use checkpoint. Behind a failed sync the kernel can hold the log's pages clean while the device
/// never received them. A write of the same bytes marks the pages dirty, so the sync behind it covers every
/// frame that the checkpoint then copies, and a power loss inside the copy leaves a log that repairs the
/// main file. The frame count is the engine's reading ahead of the lock; a frame that another handle appends
/// behind that reading is covered by that handle's own sync.
fn rewrite(connection: &Connection, log: &File) -> rusqlite::Result<std::io::Result<()>> {
    let number = |sql: &str, at: usize| connection.query_row(sql, [], |row| row.get::<_, i64>(at));
    let frames = u64::try_from(number("PRAGMA main.wal_checkpoint(NOOP)", 1)?).unwrap_or(0);
    let page = u64::try_from(number("PRAGMA main.page_size", 0)?).unwrap_or(0);
    let end = 32 + frames * (page + 24);
    connection.execute_batch("BEGIN IMMEDIATE")?;
    let write = || {
        let mut buffer = vec![0_u8; 1 << 20];
        let mut at = 0;
        while at < end {
            let want =
                usize::try_from(end - at).map_or(buffer.len(), |left| left.min(buffer.len()));
            let got = log.read_at(&mut buffer[..want], at)?;
            if got == 0 {
                break;
            }
            log.write_all_at(&buffer[..got], at)?;
            at += got as u64;
        }
        log.sync_data()
    };
    let written = write();
    connection.execute_batch("ROLLBACK")?;
    Ok(written)
}

/// `empty` is the checkpoint of a handle's first use of a compartment whose log holds bytes: a truncating
/// checkpoint through `pass`, accepted where it copied every frame and emptied the log. A held-back pass
/// copies nothing, and `empty` runs the next one a millisecond later until the connection's busy timeout
/// has passed. A checkpoint that stays held back leaves the handle usable and the put unwritten; any other
/// error quarantines the handle.
fn empty(connection: &mut Connection) -> Result<(), Failure> {
    const EMPTY: &str = "empty the compartment's log";
    let failed = |error: &rusqlite::Error| {
        Fault::engine(EMPTY, error).quarantine(PortErrorKind::Unavailable)
    };
    let wait = connection
        .query_row("PRAGMA busy_timeout", [], |row| row.get::<_, i64>(0))
        .map_err(|error| failed(&error))?;
    let wait = std::time::Duration::from_millis(u64::try_from(wait).unwrap_or(0));
    let started = std::time::Instant::now();
    loop {
        let held = match pass(connection, "PRAGMA main.wal_checkpoint(TRUNCATE)") {
            Ok((0, 0, 0)) => return Ok(()),
            Ok(_) => Fault::other(EMPTY),
            Err(error) if matches!(extended_code(&error) & 0xff, 5 | 9) => {
                Fault::engine(EMPTY, &error)
            }
            Err(error) => return Err(failed(&error)),
        };
        if started.elapsed() >= wait {
            return Err(held.usable());
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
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
