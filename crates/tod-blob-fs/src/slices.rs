//! See `docs/decisions/677-a-long-pass-of-a-compartment-s-log-is-synced-in-slices-behin.md`.

use std::fs::File;
use std::io::ErrorKind;
use std::time::Duration;

use rusqlite::Connection;
use tod_core::port_error::PortErrorKind;

use crate::error::{Failure, Fault};
use crate::file::{open_file, sidecar};
use crate::write::{COPY, FULL, NO_CHECKPOINT_ON_CLOSE, Pass, busy_class, pass};
use crate::{Compartment, FsBlobStore};

/// At 512 bytes per page, `LONG` pages total 2 MiB.
pub(crate) const LONG: i64 = 4_096;
/// With `Durability::Full`, `write` uses `AGAIN` as `long` when `entry.slices` is `Some` and `self.slice(entry)?` returns
/// `false`.
pub(crate) const AGAIN: i64 = 1_024;
pub(crate) const RANGE: u64 = 1 << 18;
pub(crate) const SLICE: Duration = Duration::from_millis(10);

pub(crate) struct Slices {
    /// `prepared` begins a read transaction on this connection. Any connection holding a read mark above 0 blocks SQLite
    /// from restarting the log.
    _reader: Connection,
    sync: fn(&File) -> std::io::Result<()>,
    at: u64,
    failed: bool,
}

impl FsBlobStore {
    pub(crate) fn copy_unsynced(&self, entry: &mut Compartment) -> Result<bool, Failure> {
        let Some((reader, ahead)) = entry.prepared() else {
            return Ok(false);
        };
        entry.slices = Some(Slices {
            _reader: reader,
            sync: self.sync,
            at: 0,
            failed: false,
        });
        let (level, wait) = (self.durability.synchronous(), entry.wait);
        let connection = &mut entry.connection;
        let copied = connection
            .execute_batch("PRAGMA synchronous = OFF")
            .and_then(|()| pass(connection, FULL, false, wait));
        let restored = connection
            .execute_batch(&format!("PRAGMA synchronous = {level}"))
            .and_then(|()| connection.query_one("PRAGMA synchronous", [], |row| row.get(0)));
        let fault = match (copied, restored) {
            (Err(error), _) if !busy_class(&error) => Fault::engine(COPY, &error),
            (_, Err(error)) => Fault::engine(COPY, &error),
            (_, Ok(read)) if level != read => Fault::other(COPY),
            (Ok(Pass::Whole(..)), _) => return Ok(true),
            _ if entry.mark() != Some(ahead) => Fault::other(COPY),
            _ => return entry.cleared(PortErrorKind::OutcomeUnknown).map(|()| true),
        };
        Err(entry.unsynced(fault, PortErrorKind::OutcomeUnknown))
    }

    pub(crate) fn slice(&self, entry: &mut Compartment) -> Result<bool, Failure> {
        let began = (self.clock)();
        let main = entry.share.as_ref().and_then(|share| share.2.as_ref());
        let mut ranged = || -> std::io::Result<bool> {
            let (Some(slices), Some(main), Some(range)) = (&mut entry.slices, main, self.range)
            else {
                return Ok(false);
            };
            let length = main.metadata()?.len();
            while slices.at < length {
                range(main, slices.at, RANGE)?;
                slices.at += RANGE;
                if (self.clock)().saturating_duration_since(began) >= SLICE {
                    break;
                }
            }
            Ok(slices.at < length)
        };
        let left = ranged().map_err(|error| {
            entry.unsynced(Fault::io(COPY, &error), PortErrorKind::OutcomeUnknown)
        })?;
        if !left {
            entry.settled(PortErrorKind::OutcomeUnknown)?;
        }
        Ok(left)
    }
}

impl Compartment {
    fn prepared(&mut self) -> Option<(Connection, [u8; 4])> {
        self.share.as_mut()?.main(&self.path)?;
        let reader = open_file(&self.path).ok()?;
        reader
            .set_db_config(NO_CHECKPOINT_ON_CLOSE, true)
            .and_then(|_| reader.execute_batch("BEGIN; SELECT id FROM meta"))
            .ok()?;
        self.share.as_mut()?.main(&self.path)?;
        let ahead = self.mark()?;
        (self.word(Some(1)) == Some(1)).then_some((reader, ahead))
    }

    fn mark(&self) -> Option<[u8; 4]> {
        self.header()?[96..].try_into().ok()
    }

    pub(crate) fn header(&self) -> Option<[u8; 100]> {
        self.share.as_ref()?.header(&sidecar(&self.path, "-shm"))
    }

    pub(crate) fn word(&self, write: Option<u32>) -> Option<u32> {
        let share = self.share.as_ref()?;
        share.word(&sidecar(&self.path, "-shm"), write)
    }

    pub(crate) fn settled(&mut self, kind: PortErrorKind) -> Result<(), Failure> {
        let Some(slices) = self.slices.as_ref().filter(|slices| !slices.failed) else {
            return Ok(());
        };
        let main = self.share.as_ref().and_then(|share| share.2.as_ref());
        let main = main.ok_or_else(|| ErrorKind::NotFound.into());
        if let Err(error) = main.and_then(slices.sync) {
            return Err(self.unsynced(Fault::io(COPY, &error), kind));
        }
        self.cleared(kind)
    }

    fn cleared(&mut self, kind: PortErrorKind) -> Result<(), Failure> {
        if self.word(Some(0)) != Some(0) {
            return Err(self.unsynced(Fault::other(COPY), kind));
        }
        self.slices = None;
        Ok(())
    }

    fn unsynced(&mut self, fault: Fault, kind: PortErrorKind) -> Failure {
        if let Some(slices) = &mut self.slices {
            slices.failed = true;
        }
        drop(self.connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, true));
        fault.quarantine(kind)
    }
}

impl Drop for Compartment {
    fn drop(&mut self) {
        drop(self.settled(PortErrorKind::Unavailable));
    }
}
