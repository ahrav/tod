//! See `docs/decisions/677-a-long-pass-of-a-compartment-s-log-is-synced-in-slices-behin.md` and
//! `docs/decisions/682-a-stop-and-a-first-use-leave-a-compartment-s-long-log-in-pla.md`.

use std::cell::Cell;
use std::fs::File;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use rusqlite::Connection;
use tod_core::port_error::PortErrorKind::{self, OutcomeUnknown, Unavailable};

use crate::error::{Failure, Fault};
use crate::file::{Share, open_file, sidecar};
use crate::write::{COPY, FULL, NO_CHECKPOINT_ON_CLOSE, Pass, busy_class, is_long, pass};
use crate::{Compartment, Durability, FsBlobStore, ReadRange};

/// At 512 bytes per page, `LONG` pages total 2 MiB.
pub const LONG: i64 = 4_096;
/// With `Durability::Full`, `write` uses `AGAIN` as `long` when `entry.slices` is `Some` and `self.slice(entry)?` returns
/// `false`.
pub(crate) const AGAIN: i64 = 1_024;
pub const RANGE: u64 = 1 << 18;
pub(crate) const SLICE: Duration = Duration::from_millis(10);
pub(crate) const PAST: u64 = 1 << 43;

type Sync = fn(&File) -> std::io::Result<()>;

pub(crate) struct Slices {
    /// `prepared` begins a read transaction on this connection. Any connection holding a read mark above 0 blocks SQLite
    /// from restarting the log.
    _reader: Connection,
    sync: Cell<Option<Sync>>,
    at: Cell<u64>,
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

    pub(crate) fn pieces_left(&self, entry: &mut Compartment) -> bool {
        entry.named = self.read_pieces(entry);
        entry.named.is_some()
    }

    fn read_pieces(&self, entry: &mut Compartment) -> Option<Named> {
        let (mut pieces, read) = entry.named.take()?;
        entry.share.as_mut()?.main(&entry.path)?;
        let main = entry.share.as_ref()?.2.as_ref()?;
        let began = (self.clock)();
        for piece in pieces.by_ref() {
            read(main, piece.start, piece.end.saturating_sub(piece.start)).ok()?;
            if (self.clock)().saturating_duration_since(began) >= SLICE {
                break;
            }
        }
        (pieces.len() > 0).then_some((pieces, read))
    }

    pub(crate) fn copy_unsynced(&self, entry: &mut Compartment) -> Result<bool, Failure> {
        let Some((reader, ahead)) = entry.prepared() else {
            return Ok(false);
        };
        entry.slices = Some(Slices {
            _reader: reader,
            sync: Cell::new(Some(self.sync)),
            at: Cell::new(0),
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
        let whole = judged(copied, restored, level, || entry.mark() == Some(ahead));
        if !whole.map_err(|fault| entry.unsynced(fault, OutcomeUnknown))? {
            entry.cleared(OutcomeUnknown)?;
        }
        Ok(true)
    }

    pub(crate) fn slice(&self, entry: &mut Compartment) -> Result<bool, Failure> {
        let began = (self.clock)();
        let run = || -> std::io::Result<bool> {
            let (Some((_, main, at)), Some(range)) = (entry.round(), self.range) else {
                return Ok(false);
            };
            let length = main.metadata()?.len();
            while at.get() < length {
                range(main, at.get(), RANGE)?;
                at.set(at.get() + RANGE);
                if (self.clock)().saturating_duration_since(began) >= SLICE {
                    break;
                }
            }
            Ok(at.get() < length)
        };
        let left =
            run().map_err(|error| entry.unsynced(Fault::io(COPY, &error), OutcomeUnknown))?;
        if !left {
            entry.settled(OutcomeUnknown)?;
        }
        Ok(left)
    }

    pub(crate) fn intact(&self, entry: &Compartment) -> Result<(), Failure> {
        let told = match (entry.round(), self.range) {
            _ if entry.slices.is_none() => return Ok(()),
            (Some((_, main, _)), Some(range)) => range(main, PAST, 1),
            (Some((sync, main, _)), None) => sync(main),
            _ => Err(ErrorKind::Other.into()),
        };
        told.map_err(|error| entry.unsynced(Fault::io(COPY, &error), Unavailable))
    }
}

pub(crate) fn judged(
    copied: rusqlite::Result<Pass>,
    restored: rusqlite::Result<i64>,
    level: i64,
    unmoved: impl FnOnce() -> bool,
) -> Result<bool, Fault> {
    match (copied, restored) {
        (Err(error), _) if !busy_class(&error) => Err(Fault::engine(COPY, &error)),
        (_, Err(error)) => Err(Fault::engine(COPY, &error)),
        (Ok(Pass::Whole(..)), Ok(read)) if level == read => Ok(true),
        (_, Ok(read)) if level == read && unmoved() => Ok(false),
        _ => Err(Fault::other(COPY)),
    }
}

impl Compartment {
    fn prepared(&mut self) -> Option<(Connection, [u8; 4])> {
        self.share.as_mut()?.main(&self.path)?;
        let reader = open_file(&self.path).ok()?;
        reader.set_db_config(NO_CHECKPOINT_ON_CLOSE, true).ok()?;
        reader.execute_batch("BEGIN; SELECT id FROM meta").ok()?;
        self.share.as_mut()?.main(&self.path)?;
        let ahead = self.mark()?;
        self.set_word(1).map(|()| (reader, ahead))
    }

    fn mark(&self) -> Option<[u8; 4]> {
        self.header()?[96..100].try_into().ok()
    }

    pub(crate) fn header(&self) -> Option<[u8; 136]> {
        self.share.as_ref()?.header(&sidecar(&self.path, "-shm"))
    }

    fn set_word(&self, word: u32) -> Option<()> {
        let share = self.share.as_ref()?;
        share.set_word(&sidecar(&self.path, "-shm"), word)
    }

    fn round(&self) -> Option<(Sync, &File, &Cell<u64>)> {
        let (slices, share) = self.slices.as_ref().zip(self.share.as_ref())?;
        Some((slices.sync.get()?, share.2.as_ref()?, &slices.at))
    }

    pub(crate) fn settled(&mut self, kind: PortErrorKind) -> Result<(), Failure> {
        let Some((sync, main, _)) = self.round() else {
            return Ok(());
        };
        sync(main).map_err(|error| self.unsynced(Fault::io(COPY, &error), kind))?;
        let long = self.slices.as_ref().is_some_and(|slices| slices.long);
        self.cleared(kind)?;
        self.catching_up = self.catching_up && (long || is_long(&self.connection));
        Ok(())
    }

    fn cleared(&mut self, kind: PortErrorKind) -> Result<(), Failure> {
        if self.set_word(0).is_none() {
            return Err(self.unsynced(Fault::other(COPY), kind));
        }
        self.slices = None;
        Ok(())
    }

    fn unsynced(&self, fault: Fault, kind: PortErrorKind) -> Failure {
        if let Some(slices) = &self.slices {
            slices.sync.set(None);
        }
        drop(self.connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, true));
        fault.quarantine(kind)
    }
}

impl Drop for Compartment {
    fn drop(&mut self) {
        if self.share.as_ref().is_some_and(Share::beside_another) {
            drop(self.settled(Unavailable));
        }
        let clear = || self.header().is_some_and(|index| index[132..] == [0; 4]);
        // `is_long` starts a statement that would clear a pending interrupt before the close checkpoint reads it.
        let long = || !self.connection.is_interrupted() && is_long(&self.connection);
        let owed = || self.slices.is_some() || !clear() || long();
        if self.durability == Durability::Full && owed() {
            drop(self.connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, true));
        }
    }
}
