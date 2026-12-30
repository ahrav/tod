//! See `docs/decisions/677-a-long-pass-of-a-compartment-s-log-is-synced-in-slices-behin.md` and
//! `docs/decisions/682-a-stop-and-a-first-use-leave-a-compartment-s-long-log-in-pla.md`.

use std::fs::File;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rusqlite::Connection;
use tod_core::port_error::PortErrorKind;

use crate::error::{Failure, Fault};
use crate::file::{Share, open_file, sidecar};
use crate::write::{COPY, FULL, NO_CHECKPOINT_ON_CLOSE, Pass, busy_class, is_long, pass};
use crate::{Compartment, Durability, FsBlobStore, ReadRange, SyncRange};

/// At 512 bytes per page, `LONG` pages total 2 MiB.
/// `is_long` returns `true` when `answer(connection, NOOP)` returns `Ok((0, frames, mark))` with `frames - mark >= LONG`.
pub const LONG: i64 = 4_096;
/// With `Durability::Full`, `write` uses `AGAIN` as `long` when `entry.slices` is `Some` and `self.slice(entry)?` returns
/// `false`.
pub(crate) const AGAIN: i64 = 1_024;
pub const RANGE: u64 = 1 << 18;
pub(crate) const SLICE: Duration = Duration::from_millis(10);

pub(crate) struct Slices {
    /// `prepared` begins a read transaction on this connection. Any connection holding a read mark above 0 blocks SQLite
    /// from restarting the log.
    _reader: Connection,
    main: Arc<File>,
    sync: fn(&File) -> std::io::Result<()>,
    at: u64,
    failed: bool,
    long: bool,
}

pub(crate) type Named = (std::vec::IntoIter<Range<u64>>, ReadRange);

impl FsBlobStore {
    /// `main` is the path of a compartment's file, as this store names it. While `pieces` remain, each `put` or `put_batch`
    /// that commits into that compartment defers log copying and passes pieces to `read` in order, stopping after the first
    /// piece that brings elapsed time to at least 10 ms. An error from `read` discards the remaining pieces.
    pub fn read_behind_puts(&self, main: PathBuf, pieces: Vec<Range<u64>>, read: ReadRange) {
        self.lock().named.insert(main, (pieces.into_iter(), read));
    }

    pub(crate) fn read_pieces(&self, entry: &mut Compartment) -> Option<()> {
        let (mut pieces, read) = entry.named.take()?;
        let main = entry.share.as_mut()?.main(&entry.path)?;
        let began = (self.clock)();
        for piece in pieces.by_ref() {
            read(&main, piece.start, piece.end.saturating_sub(piece.start)).ok()?;
            if (self.clock)().saturating_duration_since(began) >= SLICE {
                break;
            }
        }
        entry.named = (pieces.len() > 0).then_some((pieces, read));
        entry.named.as_ref().map(drop)
    }

    pub(crate) fn copy_unsynced(&self, entry: &mut Compartment) -> Result<bool, Failure> {
        let Some((main, reader)) = entry.prepared() else {
            return Ok(false);
        };
        entry.slices = Some(Slices {
            _reader: reader,
            main,
            sync: self.sync,
            at: 0,
            failed: false,
            long: is_long(&entry.connection),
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
            _ => return entry.cleared(PortErrorKind::OutcomeUnknown).map(|()| true),
        };
        Err(entry.unsynced(fault, PortErrorKind::OutcomeUnknown))
    }

    pub(crate) fn slice(&self, entry: &mut Compartment) -> Result<bool, Failure> {
        let began = (self.clock)();
        let spent = || (self.clock)().saturating_duration_since(began) >= SLICE;
        let ranged = match (&mut entry.slices, self.range) {
            (Some(slices), Some(range)) => slices.ranged(range, spent),
            _ => Ok(false),
        };
        let left = ranged.map_err(|error| {
            entry.unsynced(Fault::io(COPY, &error), PortErrorKind::OutcomeUnknown)
        })?;
        if !left {
            let long = entry.slices.as_ref().is_some_and(|slices| slices.long);
            entry.settled(PortErrorKind::OutcomeUnknown)?;
            entry.catching_up &= long;
        }
        Ok(left)
    }
}

impl Slices {
    fn ranged(&mut self, range: SyncRange, spent: impl Fn() -> bool) -> std::io::Result<bool> {
        let length = self.main.metadata()?.len();
        while self.at < length {
            range(&self.main, self.at, RANGE)?;
            self.at += RANGE;
            if spent() {
                break;
            }
        }
        Ok(self.at < length)
    }
}

impl Compartment {
    fn prepared(&mut self) -> Option<(Arc<File>, Connection)> {
        let share = self.share.as_mut()?;
        let main = share.main(&self.path)?;
        let reader = open_file(&self.path).ok()?;
        reader
            .set_db_config(NO_CHECKPOINT_ON_CLOSE, true)
            .and_then(|_| reader.execute_batch("BEGIN; SELECT id FROM meta"))
            .ok()?;
        let word = share.word(&sidecar(&self.path, "-shm"), Some(1));
        (word == Some(1)).then_some((main, reader))
    }

    pub(crate) fn settled(&mut self, kind: PortErrorKind) -> Result<(), Failure> {
        let Some(slices) = self.slices.as_ref().filter(|slices| !slices.failed) else {
            return Ok(());
        };
        if let Err(error) = (slices.sync)(&slices.main) {
            return Err(self.unsynced(Fault::io(COPY, &error), kind));
        }
        self.cleared(kind)
    }

    fn cleared(&mut self, kind: PortErrorKind) -> Result<(), Failure> {
        let index = sidecar(&self.path, "-shm");
        let share = self.share.as_ref();
        if share.and_then(|share| share.word(&index, Some(0))) != Some(0) {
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
        if self.share.as_ref().is_some_and(Share::beside_another) {
            drop(self.settled(PortErrorKind::Unavailable));
        }
        let index = sidecar(&self.path, "-shm");
        let word = || self.share.as_ref()?.word(&index, None);
        let owed = || self.slices.is_some() || word() != Some(0) || is_long(&self.connection);
        if self.durability == Durability::Full && owed() {
            drop(self.connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, true));
        }
    }
}
