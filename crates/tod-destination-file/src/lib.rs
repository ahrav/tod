//! Tod's file destination: a file that holds one line for each operation id it accepted. The service's sink and
//! the wired tests use it.
//!
//! [`HookedDestination`] wraps the file destination for the drill `kill-after-accept`: it records each `deliver`,
//! `lookup` and append's sync, and runs the drill's closure after each newly appended line. The service's sink
//! is the plain [`FileDestination`].
//!
//! One held write is one line of ASCII with no space, followed by one line end:
//!
//! ```text
//! {"key":"<K>","destination":"<D>","payload":"<P>","payload_hash":"<H>","receipt":"line-<n>"}
//! ```
//!
//! `<K>` is the operation id and `<H>` the payload hash, each as 64 lowercase hex digits; `<D>` and `<P>` are the
//! lowercase hex of the destination text's bytes and of the payload; `<n>` is the line's ordinal from 1.
//!
//! The plain destination may scan the whole file while holding its lock. The hooked destination rejects scans
//! of files larger than [`HookedDestination::BOUND`] and appends that would exceed that bound. Both forms may
//! wait indefinitely for the lock.

#![forbid(unsafe_code)]

mod piece;

use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::Destination;
use tod_core::records::OperationId;
use tod_core::records::{Operation, Receipt};

use piece::PIECE;

/// Handles opened on the same file share one destination store, and the file holds at most one line for each
/// key.
///
/// A call takes its handle's mutex first and then the file's lock, exclusive for `deliver` and shared for
/// `lookup`. The mutex serializes the callers of one handle: a file lock belongs to the whole open file, and a
/// second lock taken through an open file that already holds one has unspecified behavior. Across separate opens
/// an exclusive lock excludes every other lock and shared locks admit each other, so the check of a key and the
/// append of its line stand under one exclusive lock across handles and processes while lookups run together. Under the lock a call reads the whole file and matches `key` among its
/// complete lines: `deliver` returns the first matching line's receipt, `line-<n>` by the line's ordinal, and
/// leaves the file as it is also where the call carries other bytes, or it appends the operation's line and syncs
/// the file's data before the receipt returns. A call that finds its key's line syncs the file's data before the
/// receipt returns, which covers a line whose appender stopped between its write and its sync.
///
/// A failure before the first byte of the line is accepted (the lock, the read, the sync of a found line, a
/// write that accepts no byte) is `Unavailable`. A failure once a byte is accepted, or of the append's sync, is
/// `OutcomeUnknown`. A failed release answers `Unavailable` after a found line, and after an appended and synced
/// line `deliver` returns the receipt whatever the release answers. A failed `lookup` is `Unavailable`; the
/// adapter answers no other kind.
/// The append counts the bytes that successful writes report. At a count of zero, `Unavailable` relies on the
/// callers' guarantee that a failed write appended zero bytes.
///
/// A failed release also drops the handle's descriptor and retires the handle: every later call on it answers
/// `Unavailable` ahead of any file access, and further access to the file takes a new handle. The drop closes
/// the descriptor, which releases the remaining lock if that descriptor is the last one for the open file
/// description. A duplicate of the descriptor, or a descriptor that a child process inherited at a fork, keeps
/// the lock until it closes too.
///
/// The contract asks this of its callers: every handle opens the same file, which stays in place, untruncated
/// and unrewritten while it serves as the store; every other writer takes the same file lock across its check and
/// its append and follows the same line and key rule; the file's maker makes the file's directory entry durable;
/// the file requires a filesystem where a failed write leaves the file's length unchanged;
/// the filesystem's data sync reaches stable storage and its file lock excludes across open files; and every sync
/// of the file has succeeded, since a sync that succeeds after a failed one leaves the failed data's durability
/// unknown. The adapter detects none of these.
///
/// The contract covers an empty file and a file of complete lines of the form above whose last byte is a line
/// end. If the file ends in a partial line, `deliver` and `lookup` answer as follows and leave the file's bytes,
/// and `repair` truncates the partial line. For a key on a complete line, `deliver` and `lookup` return its
/// receipt. Every other `deliver` answers
/// `Unavailable` and leaves the file's bytes. A `lookup` of a key whose field the partial line opens with, or
/// stops inside, answers `Unavailable`, since the torn write can be that key's, and it does so on every call
/// until the file is repaired; a `lookup` of any other key answers `None`.
#[derive(Debug)]
pub struct FileDestination {
    file: Mutex<Option<File>>,
}

/// The reason `open` gives no destination.
#[derive(Debug)]
#[non_exhaustive]
pub enum OpenError {
    /// Reading the path's type or opening the file for reading and appending failed.
    Io(io::Error),
    /// The path names a directory, a device or another file that is no regular file.
    NotRegularFile,
    /// `Unrepaired` carries an I/O error from `FileDestination::repair`.
    Unrepaired(io::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Io(_) => "the destination file could not be opened",
            Self::NotRegularFile => "the destination path names no regular file",
            Self::Unrepaired(_) => "the destination file could not be repaired",
        })
    }
}

impl std::error::Error for OpenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(source) | Self::Unrepaired(source) => Some(source),
            Self::NotRegularFile => None,
        }
    }
}

impl FileDestination {
    /// `open` reads the type of the file at `path`, following links, and opens a regular file for reading and
    /// appending, preserving its contents and mode. It reads the type again from the opened file, so a path
    /// replaced by another type between the two steps is refused once opened.
    ///
    /// # Errors
    ///
    /// [`OpenError::Io`] where reading the path's type or opening the file fails, as for an absent path, and
    /// [`OpenError::NotRegularFile`] where the path or the opened file is of another type than regular.
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        Self::opened(path).map(|file| Self {
            file: Mutex::new(Some(file)),
        })
    }

    fn opened(path: &Path) -> Result<File, OpenError> {
        let regular = |found: fs::Metadata| {
            if found.is_file() {
                Ok(())
            } else {
                Err(OpenError::NotRegularFile)
            }
        };
        regular(fs::metadata(path).map_err(OpenError::Io)?)?;
        let file = OpenOptions::new().read(true).append(true).open(path);
        let file = file.map_err(OpenError::Io)?;
        regular(file.metadata().map_err(OpenError::Io)?)?;
        Ok(file)
    }

    pub fn repair(path: &Path) -> Result<(), OpenError> {
        Self::repair_synced(path, File::try_lock, File::sync_data)
    }

    fn repair_synced(
        path: &Path,
        lock: impl FnOnce(&File) -> Result<(), TryLockError>,
        sync: impl FnOnce(&File) -> io::Result<()>,
    ) -> Result<(), OpenError> {
        let file = Self::opened(path)?;
        let locked = lock(&file).map_err(|error| match error {
            TryLockError::Error(error) => named("the lock call failed")(error),
            TryLockError::WouldBlock => {
                let held = "another open of the file holds its lock";
                io::Error::new(io::ErrorKind::WouldBlock, held)
            }
        });
        locked.map_err(OpenError::Unrepaired)?;
        let cut = cut_partial_line(&file, sync);
        let released = file.unlock();
        let released = released.map_err(named("the release of the lock failed"));
        cut.and(released).map_err(OpenError::Unrepaired)
    }

    /// The handle's descriptor under its mutex, or `None` once a failed release retired the handle.
    fn handle(&self) -> MutexGuard<'_, Option<File>> {
        self.file.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug)]
struct Step {
    failed: &'static str,
    source: io::Error,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.failed)
    }
}

impl std::error::Error for Step {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

fn named(failed: &'static str) -> impl FnOnce(io::Error) -> io::Error {
    move |source| io::Error::new(source.kind(), Step { failed, source })
}

fn cut_partial_line(file: &File, sync: impl FnOnce(&File) -> io::Result<()>) -> io::Result<()> {
    let found = file.metadata().map_err(named("the length read failed"))?;
    let length = found.len();
    let mut chunk = [0; PIECE];
    let mut end = length;
    while end > 0 {
        let start = end.saturating_sub(PIECE as u64);
        let piece = &mut chunk[..(end - start) as usize];
        let read = file.read_exact_at(piece, start);
        read.map_err(named("the read of the last line failed"))?;
        if let Some(at) = piece.iter().rposition(|&byte| byte == b'\n') {
            end = start + at as u64 + 1;
            break;
        }
        end = start;
    }
    if end < length {
        file.set_len(end).map_err(named("the cut failed"))?;
        sync(file).map_err(named("the sync behind the cut failed"))?;
    }
    Ok(())
}

fn retired() -> PortError {
    let detail = "the destination file's handle is retired after a failed unlock";
    PortError::new(PortErrorKind::Unavailable, detail)
}

/// `settle` drops the descriptor in `handle` when `released` is `Err`, and the handle stays retired. The drop
/// closes the descriptor. Closing the last descriptor for an open file description releases its lock; a
/// duplicate or an inherited descriptor keeps the lock until it closes too. `settle` returns the call's own
/// error first, then an answer satisfying `stands` regardless of `released`, then `Unavailable` for a failed
/// release.
fn settle<T>(
    handle: &mut Option<File>,
    released: io::Result<()>,
    answer: Result<T, PortError>,
    stands: impl FnOnce(&T) -> bool,
) -> Result<T, PortError> {
    let released = released.map_err(|error| {
        *handle = None;
        failed(PortErrorKind::Unavailable, "unlock", &error)
    });
    let answer = answer?;
    if stands(&answer) {
        return Ok(answer);
    }
    released.map(|()| answer)
}

fn failed(kind: PortErrorKind, step: &str, error: &io::Error) -> PortError {
    PortError::new(
        kind,
        &format!("the destination file's {step} failed: {error}"),
    )
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let digit = |nibble: u8| char::from(DIGITS[usize::from(nibble)]);
    bytes
        .iter()
        .flat_map(|&byte| [digit(byte >> 4), digit(byte & 0xf)])
        .collect()
}

/// The text every line of `operation`'s key opens with.
fn key_prefix(operation: &Operation) -> String {
    format!(r#"{{"key":"{}","#, hex(operation.id.as_bytes()))
}

/// The receipt of the line with ordinal `n`, counted from 1.
fn receipt(n: usize) -> Receipt {
    Receipt::new(&format!("line-{n}")).expect("line-<n> stays within the receipt bound")
}

/// What a read of the whole file found for one key prefix.
enum Found {
    /// The receipt of the first complete line under the key, synced.
    Held(Receipt),
    /// No complete line holds the key and the file's last byte is a line end; `lines` counts its lines.
    Absent { lines: usize },
    /// No complete line holds the key, and a partial last line follows that cannot be the key's.
    Torn,
    /// No complete line holds the key, and a partial last line follows that opens with the key's prefix or
    /// stops inside it.
    TornUnderKey,
}

/// Reads the whole file and matches `key` among its complete lines. A found line is synced before its receipt
/// returns, which covers a line whose appender stopped between its write and its sync. When `HOOKED` is true,
/// `find` reads at most `HookedDestination::BOUND + 1` bytes and returns `Unavailable` if it reaches that limit.
fn find<const HOOKED: bool>(mut file: &File, key: &[u8]) -> Result<Found, PortError> {
    let mut text = Vec::new();
    let limit = HookedDestination::BOUND + 1;
    file.seek(SeekFrom::Start(0))
        .and_then(|_| match HOOKED {
            true => file.take(limit).read_to_end(&mut text),
            false => file.read_to_end(&mut text),
        })
        .map_err(|error| failed(PortErrorKind::Unavailable, "read", &error))?;
    if HOOKED {
        within(text.len() as u64)?;
    }
    let end = text
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |at| at + 1);
    let (complete, after) = text.split_at(end);
    let mut segments = complete.split(|&byte| byte == b'\n');
    if let Some(n) = segments.position(|line| line.starts_with(key)) {
        file.sync_data()
            .map_err(|error| failed(PortErrorKind::Unavailable, "sync", &error))?;
        return Ok(Found::Held(receipt(n + 1)));
    }
    Ok(match after {
        [] => Found::Absent {
            lines: complete.iter().filter(|&&byte| byte == b'\n').count(),
        },
        partial if partial.starts_with(key) || key.starts_with(partial) => Found::TornUnderKey,
        _ => Found::Torn,
    })
}

fn partial_line() -> PortError {
    let detail = "the destination file ends in a partial line";
    PortError::new(PortErrorKind::Unavailable, detail)
}

/// Writes all of `bytes`, writing again after an interrupted write. A failure is `Unavailable` while no byte is
/// accepted and `OutcomeUnknown` once one is. Accepted bytes are the bytes that successful writes report.
/// `FileDestination` requires callers to ensure that a failed write appends zero bytes.
fn append_all(mut writer: impl Write, bytes: &[u8]) -> Result<(), PortError> {
    let mut accepted = 0;
    while accepted < bytes.len() {
        let kind = if accepted == 0 {
            PortErrorKind::Unavailable
        } else {
            PortErrorKind::OutcomeUnknown
        };
        match writer.write(&bytes[accepted..]) {
            Ok(0) => {
                let error = io::Error::from(io::ErrorKind::WriteZero);
                return Err(failed(kind, "append", &error));
            }
            Ok(n) => accepted += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(failed(kind, "append", &error)),
        }
    }
    Ok(())
}

/// Writes all of `bytes` by `append_all` and then calls `sync`, whose failure is `OutcomeUnknown`.
fn append_synced<W: Write>(
    mut writer: W,
    bytes: &[u8],
    sync: impl FnOnce(&mut W) -> io::Result<()>,
) -> Result<(), PortError> {
    append_all(&mut writer, bytes)?;
    sync(&mut writer).map_err(|error| failed(PortErrorKind::OutcomeUnknown, "sync", &error))
}

/// The answer of one `deliver` under the lock.
enum Delivery {
    /// The receipt of the first complete line under the key, which the call found.
    Held(Receipt),
    /// The receipt of the line this call appended and synced.
    Appended(Receipt),
}

/// The receipt of the write held under `key`, or of the line this call appends and syncs. A file whose last line
/// is partial takes no further line.
fn append_once<const HOOKED: bool>(
    file: &File,
    operation: &Operation,
    key: &str,
    payload: &[u8],
) -> Result<Delivery, PortError> {
    let length = if HOOKED { bounded(file)? } else { 0 };
    let lines = match find::<HOOKED>(file, key.as_bytes())? {
        Found::Held(receipt) => return Ok(Delivery::Held(receipt)),
        Found::Absent { lines } => lines,
        Found::Torn | Found::TornUnderKey => return Err(partial_line()),
    };
    let receipt = receipt(lines + 1);
    if HOOKED {
        within(length.saturating_add((payload.len() as u64).saturating_mul(2)))?;
    }
    let line = format!(
        concat!(
            "{}",
            r#""destination":"{}","payload":"{}","#,
            r#""payload_hash":"{}","receipt":"{}"}}"#,
            "\n",
        ),
        key,
        hex(operation.destination.as_str().as_bytes()),
        hex(payload),
        hex(operation.payload_hash.as_bytes()),
        receipt.as_str(),
    );
    if HOOKED {
        within(length.saturating_add(line.len() as u64))?;
    }
    append_synced(file, line.as_bytes(), |file| file.sync_data())?;
    Ok(Delivery::Appended(receipt))
}

impl Destination for FileDestination {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let key = key_prefix(operation);
        let mut handle = self.handle();
        let file = handle.as_ref().ok_or_else(retired)?;
        file.lock()
            .map_err(|error| failed(PortErrorKind::Unavailable, "lock", &error))?;
        let delivered = append_once::<false>(file, operation, &key, payload);
        let released = file.unlock();
        // A line this call appended and synced stands whatever the release answers.
        let appended = |delivery: &Delivery| matches!(delivery, Delivery::Appended(_));
        match settle(&mut handle, released, delivered, appended)? {
            Delivery::Held(receipt) | Delivery::Appended(receipt) => Ok(receipt),
        }
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.lookup_locked::<false>(operation, |_| Ok(()))
    }
}

impl FileDestination {
    fn lookup_locked<const HOOKED: bool>(
        &self,
        operation: &Operation,
        check: impl FnOnce(&File) -> Result<(), PortError>,
    ) -> Result<Option<Receipt>, PortError> {
        let key = key_prefix(operation);
        let mut handle = self.handle();
        let file = handle.as_ref().ok_or_else(retired)?;
        file.lock_shared()
            .map_err(|error| failed(PortErrorKind::Unavailable, "lock", &error))?;
        let found = check(file).and_then(|()| find::<HOOKED>(file, key.as_bytes()));
        let released = file.unlock();
        match settle(&mut handle, released, found, |_| false)? {
            Found::Held(receipt) => Ok(Some(receipt)),
            Found::TornUnderKey => Err(partial_line()),
            Found::Absent { .. } | Found::Torn => Ok(None),
        }
    }
}

/// [`HookedDestination`] records these events in the order they occur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    /// `deliver` records the operation id on entry.
    Deliver(OperationId),
    /// `lookup` records the operation id on entry.
    Lookup(OperationId),
    /// `deliver` records the operation id once its line's append and data sync return success, under the file's
    /// exclusive lock.
    Synced(OperationId),
}

/// After each accepted write, [`HookedDestination`] passes this closure the operation, the receipt and a snapshot
/// of its record.
pub type Accepted = Box<dyn Fn(&Operation, &Receipt, &[Call]) + Send + Sync>;

/// [`HookedDestination`] records the `deliver` and `lookup` calls on a [`FileDestination`] and runs `accepted`
/// after each accepted write.
///
/// `deliver` runs `accepted` only when it appends its key's line: it records `Synced` after the line's sync
/// returns, releases the file's exclusive lock and the handle's mutex, and then runs `accepted` once with the
/// record through that `Synced`. After [`HookedDestination::arm`], the next `deliver` that appends answers
/// `OutcomeUnknown` once `accepted` returns, and its synced line stays in the file. The append holds the
/// record's lock from recording `Synced` through taking the armed answer.
pub struct HookedDestination {
    plain: Arc<FileDestination>,
    calls: Mutex<Vec<Call>>,
    armed: AtomicBool,
    accepted: Accepted,
}

impl fmt::Debug for HookedDestination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HookedDestination")
            .field("plain", &self.plain)
            .field("calls", &self.calls)
            .field("armed", &self.armed)
            .finish_non_exhaustive()
    }
}

impl HookedDestination {
    /// `read`, `deliver` and `lookup` accept files up to this length in bytes.
    pub const BOUND: u64 = 1 << 20;

    /// The record starts empty whatever lines the file already holds, and `accepted` runs after each accepted
    /// write.
    ///
    /// # Errors
    ///
    /// The errors of [`FileDestination::open`].
    pub fn open(path: &Path, accepted: Accepted) -> Result<Self, OpenError> {
        FileDestination::open(path).map(|plain| Self::over(Arc::new(plain), accepted))
    }

    /// The hook shares the open `FileDestination` with other holders of `plain`.
    #[must_use]
    pub fn over(plain: Arc<FileDestination>, accepted: Accepted) -> Self {
        Self {
            plain,
            calls: Mutex::new(Vec::new()),
            armed: AtomicBool::new(false),
            accepted,
        }
    }

    /// `calls` returns a snapshot of the record in recording order.
    #[must_use]
    pub fn calls(&self) -> Vec<Call> {
        self.record().clone()
    }

    /// The next `deliver` that appends its line answers `OutcomeUnknown` once its closure returns.
    pub fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }

    fn record(&self) -> MutexGuard<'_, Vec<Call>> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `read` returns the metadata of the handle's descriptor and the file's bytes from its start, read through
    /// that descriptor under the file's shared lock. The shared lock excludes an append through another handle
    /// for the length of the read. The read is positional, so the descriptor's offset stays where the call
    /// found it.
    ///
    /// # Errors
    ///
    /// `Unavailable` for a retired handle, for a failed lock, read or release, and for a file longer than
    /// [`Self::BOUND`].
    pub fn read(&self) -> Result<(fs::Metadata, Vec<u8>), PortError> {
        let mut handle = self.plain.handle();
        let file = handle.as_ref().ok_or_else(retired)?;
        file.lock_shared()
            .map_err(|error| failed(PortErrorKind::Unavailable, "lock", &error))?;
        let mut bytes = Vec::new();
        let read = file.metadata().and_then(|found| {
            bytes.resize(found.len().min(Self::BOUND + 1) as usize, 0);
            file.read_exact_at(&mut bytes, 0)?;
            Ok(found)
        });
        let read = read.map_err(|error| failed(PortErrorKind::Unavailable, "read", &error));
        let read = read.and_then(|found| within(bytes.len() as u64).map(|()| found));
        let released = file.unlock();
        settle(&mut handle, released, read, |_| false).map(|found| (found, bytes))
    }

    /// `delivered` records `Synced` after the data sync succeeds and before it releases the file's lock. For an
    /// appended line it also returns the record through that `Synced` and whether the write took the armed
    /// answer, both read under the record's lock.
    fn delivered(
        &self,
        operation: &Operation,
        payload: &[u8],
    ) -> Result<(Delivery, Option<Taken>), PortError> {
        let key = key_prefix(operation);
        let mut handle = self.plain.handle();
        let file = handle.as_ref().ok_or_else(retired)?;
        file.lock()
            .map_err(|error| failed(PortErrorKind::Unavailable, "lock", &error))?;
        let delivered = append_once::<true>(file, operation, &key, payload);
        let mut taken = None;
        if let Ok(Delivery::Appended(_)) = delivered {
            let mut record = self.record();
            record.push(Call::Synced(operation.id));
            let lost = self.armed.swap(false, Ordering::SeqCst);
            taken = Some(Taken {
                calls: record.clone(),
                lost,
            });
        }
        let released = file.unlock();
        let appended = |delivery: &Delivery| matches!(delivery, Delivery::Appended(_));
        let delivery = settle(&mut handle, released, delivered, appended)?;
        Ok((delivery, taken))
    }
}

fn within(length: u64) -> Result<(), PortError> {
    if length > HookedDestination::BOUND {
        let detail = "the requested length exceeds the hooked destination's bound";
        return Err(PortError::new(PortErrorKind::Unavailable, detail));
    }
    Ok(())
}

fn bounded(file: &File) -> Result<u64, PortError> {
    let found = file.metadata();
    let found = found.map_err(|error| failed(PortErrorKind::Unavailable, "length read", &error))?;
    within(found.len()).map(|()| found.len())
}

/// What an appending `deliver` read under the record's lock: the record through its `Synced`, and whether it took
/// the armed answer.
struct Taken {
    calls: Vec<Call>,
    lost: bool,
}

impl Destination for HookedDestination {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.record().push(Call::Deliver(operation.id));
        let (receipt, taken) = match self.delivered(operation, payload)? {
            (Delivery::Appended(receipt), Some(taken)) => (receipt, taken),
            (Delivery::Held(receipt) | Delivery::Appended(receipt), _) => return Ok(receipt),
        };
        (self.accepted)(operation, &receipt, &taken.calls);
        if taken.lost {
            let detail = "the hooked destination lost the answer of an accepted write";
            return Err(PortError::new(PortErrorKind::OutcomeUnknown, detail));
        }
        Ok(receipt)
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.record().push(Call::Lookup(operation.id));
        self.plain
            .lookup_locked::<true>(operation, |file| bounded(file).map(|_| ()))
    }
}

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(test)]
#[path = "../tests/common/fixture.rs"]
mod fixture;

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::error::Error;
    use std::fs::{self, File, TryLockError};
    use std::io::{self, ErrorKind, Seek, SeekFrom, Write};
    use std::path::Path;
    use std::sync::Arc;

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::destination::Destination;
    use tod_core::records::{Operation, Receipt};

    use super::fixture::{Scratch, operation};
    use super::{
        Delivery, FileDestination, Found, OpenError, append_all, append_once, append_synced, find,
        key_prefix, receipt, settle,
    };

    /// A writer that answers each call with the next scripted answer: a count of accepted bytes or an error.
    struct Scripted {
        answers: VecDeque<Result<usize, ErrorKind>>,
        accepted: Vec<u8>,
    }

    impl Write for Scripted {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            match self.answers.pop_front().expect("a scripted answer") {
                Ok(n) => {
                    let n = n.min(bytes.len());
                    self.accepted.extend_from_slice(&bytes[..n]);
                    Ok(n)
                }
                Err(kind) => Err(io::Error::from(kind)),
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn append(answers: &[Result<usize, ErrorKind>]) -> (Result<(), PortErrorKind>, Vec<u8>) {
        let mut writer = Scripted {
            answers: answers.iter().copied().collect(),
            accepted: Vec::new(),
        };
        let answer = append_all(&mut writer, b"line\n").map_err(|error| error.kind());
        (answer, writer.accepted)
    }

    #[test]
    fn an_append_is_unavailable_until_a_byte_is_accepted() {
        use ErrorKind::{Interrupted, Other};
        use PortErrorKind::{OutcomeUnknown, Unavailable};
        let none: Vec<u8> = Vec::new();
        assert_eq!(append(&[Err(Other)]), (Err(Unavailable), none.clone()));
        assert_eq!(append(&[Ok(0)]), (Err(Unavailable), none.clone()));
        assert_eq!(
            append(&[Err(Interrupted), Err(Other)]),
            (Err(Unavailable), none)
        );
        assert_eq!(
            append(&[Ok(2), Err(Other)]),
            (Err(OutcomeUnknown), b"li".to_vec())
        );
        assert_eq!(
            append(&[Ok(2), Ok(0)]),
            (Err(OutcomeUnknown), b"li".to_vec())
        );
        let whole = [Err(Interrupted), Ok(2), Err(Interrupted), Ok(3)];
        assert_eq!(append(&whole), (Ok(()), b"line\n".to_vec()));
    }

    #[test]
    fn a_failed_sync_after_the_whole_line_is_an_unknown_outcome() {
        let synced = |answer: io::Result<()>| {
            let mut writer = Scripted {
                answers: [Ok(5)].into_iter().collect(),
                accepted: Vec::new(),
            };
            let mut answer = Some(answer);
            let sync = |writer: &mut &mut Scripted| {
                assert_eq!(
                    writer.accepted, b"line\n",
                    "the sync runs once the writer holds the whole line"
                );
                answer.take().expect("one sync")
            };
            let result = append_synced(&mut writer, b"line\n", sync);
            (result.map_err(|error| error.kind()), writer.accepted)
        };
        let failed = Err(io::Error::from(ErrorKind::Other));
        let line = b"line\n".to_vec();
        assert_eq!(
            synced(failed),
            (Err(PortErrorKind::OutcomeUnknown), line.clone())
        );
        assert_eq!(synced(Ok(())), (Ok(()), line));
    }

    impl Scratch {
        fn new(case: &str) -> Self {
            Self::under(&std::env::temp_dir(), &format!("unit-{case}"))
        }

        fn open(&self) -> FileDestination {
            FileDestination::open(&self.file).expect("open the destination file")
        }
    }

    #[test]
    fn a_cut_is_synced_once_at_its_length_under_the_lock_and_a_failed_sync_is_the_answer() {
        let scratch = Scratch::new("cut-sync");
        fs::write(&scratch.file, "{}\n{").expect("write a torn file");
        let failed = [
            "the sync behind the cut failed".to_owned(),
            "the planted sync".to_owned(),
        ];
        for (row, synced, refused) in [
            ("the cut", Some((3, false)), Some(failed)),
            ("the next repair of the same file", None, None),
        ] {
            let mut found = None;
            let repaired = FileDestination::repair_synced(&scratch.file, File::try_lock, |file| {
                found = Some((file.metadata()?.len(), lock_is_free(&scratch.file)));
                Err(io::Error::other("the planted sync"))
            });
            let repaired = repaired.err().map(|error| match error {
                OpenError::Unrepaired(step) => {
                    let cause = step.source().expect("the step's cause").to_string();
                    [step.to_string(), cause]
                }
                other => panic!("{row}: {other:?}"),
            });
            assert_eq!(found, synced, "{row}");
            assert_eq!(repaired, refused, "{row}");
            let bytes = fs::read(&scratch.file).expect("read the file");
            assert_eq!(bytes, b"{}\n", "{row}");
        }
        scratch.finish();
    }

    #[test]
    fn a_line_finished_right_ahead_of_the_lock_keeps_its_bytes_and_is_not_synced() {
        let scratch = Scratch::new("cut-late-line");
        fs::write(&scratch.file, "{}\n{}").expect("write a torn file");
        let writer = File::options().append(true).open(&scratch.file);
        let mut writer = writer.expect("the writer's open");
        writer.try_lock().expect("the writer's lock");
        let finished = |file: &File| {
            writer.write_all(b"\n").expect("the writer's line end");
            writer.sync_data().expect("the writer's sync");
            writer.unlock().expect("the writer's release");
            file.try_lock()
        };
        let unsynced = |_: &File| panic!("a sync with no cut");
        FileDestination::repair_synced(&scratch.file, finished, unsynced).expect("a repair");
        let bytes = fs::read(&scratch.file).expect("read the file");
        assert_eq!(bytes, b"{}\n{}\n");
        scratch.finish();
    }

    fn failed_release() -> io::Result<()> {
        Err(io::Error::other("the release failed"))
    }

    /// The probe uses an open of its own, so a lock that a destination's descriptor holds refuses the probe.
    fn lock_is_free(path: &Path) -> bool {
        let probe = File::open(path).expect("open the file for the probe");
        match probe.try_lock() {
            Ok(()) => probe.unlock().is_ok(),
            Err(TryLockError::WouldBlock) => false,
            Err(TryLockError::Error(error)) => panic!("the probe's lock failed: {error}"),
        }
    }

    #[derive(Clone, Copy)]
    enum Verb {
        Deliver,
        Lookup,
    }

    #[test]
    fn lookup_checks_length_while_holding_the_shared_lock() {
        let scratch = Scratch::new("lookup-length");
        let destination = scratch.open();
        let probe = File::options()
            .read(true)
            .write(true)
            .open(&scratch.file)
            .unwrap();
        probe.set_len(super::HookedDestination::BOUND + 1).unwrap();
        let checked = destination.lookup_locked::<true>(&operation("fresh", b""), |file| {
            assert!(matches!(probe.try_lock(), Err(TryLockError::WouldBlock)));
            probe.try_lock_shared().expect("lookups may share the lock");
            probe.unlock().unwrap();
            super::bounded(file).map(|_| ())
        });
        assert_eq!(
            checked.map_err(|error| error.kind()),
            Err(PortErrorKind::Unavailable)
        );
        assert!(lock_is_free(&scratch.file));
        scratch.finish();
    }

    #[test]
    fn a_hooked_lookup_refuses_a_sink_that_grew_one_byte_past_the_bound_behind_its_length_check() {
        let scratch = Scratch::new("lookup-scan");
        let plain = Arc::new(scratch.open());
        let hooked = super::HookedDestination::over(plain.clone(), Box::new(|_, _, _| {}));
        let held = operation("post", b"one");
        let line_1 = hooked.deliver(&held, b"one").expect("a write");
        let grown = File::options().write(true).open(&scratch.file).unwrap();
        let shared = plain.handle().as_ref().map(File::try_clone);
        let mut shared = shared.expect("a live handle").expect("a clone");
        let bound = super::HookedDestination::BOUND;
        let refused = PortErrorKind::Unavailable;
        for (past, answer) in [(0, Ok(Some(line_1))), (1, Err(refused)), (2, Err(refused))] {
            grown.set_len(bound - 1).unwrap();
            let scanned = plain.lookup_locked::<true>(&held, |file| {
                let checked = super::bounded(file).map(|_| ());
                grown.set_len(bound + past).unwrap();
                checked
            });
            let scanned = scanned.map_err(|error| error.kind());
            assert_eq!(scanned, answer, "{past} past the bound behind the check");
            let read = shared.stream_position().unwrap();
            assert_eq!(read, bound + past.min(1), "{past} past: the scan's bytes");
        }
        scratch.finish();
    }

    #[test]
    fn a_hooked_read_leaves_the_shared_offset_of_its_descriptor_at_7() {
        let scratch = Scratch::new("read-offset");
        let plain = Arc::new(scratch.open());
        let hooked = super::HookedDestination::over(plain.clone(), Box::new(|_, _, _| {}));
        hooked
            .deliver(&operation("post", b"one"), b"one")
            .expect("a write");
        let held = plain.handle().as_ref().map(File::try_clone);
        let mut shared = held.expect("a live handle").expect("a clone");
        shared.seek(SeekFrom::Start(7)).unwrap();
        let (_, bytes) = hooked.read().expect("a read");
        assert_eq!(shared.stream_position().unwrap(), 7, "shared sink offset");
        assert_eq!(bytes, fs::read(&scratch.file).unwrap(), "from the start");
        scratch.finish();
    }

    /// `settle` receives the simulated release error while the descriptor still holds the file lock.
    fn settle_a_failed_release(
        destination: &FileDestination,
        verb: Verb,
        operation: &Operation,
        payload: &[u8],
    ) -> Result<Option<Receipt>, PortErrorKind> {
        let key = key_prefix(operation);
        let mut handle = destination.handle();
        let file = handle.as_ref().expect("a handle in service");
        let answer = match verb {
            Verb::Deliver => {
                file.lock().expect("take the exclusive lock");
                let delivered = append_once::<false>(file, operation, &key, payload);
                let appended = |delivery: &Delivery| matches!(delivery, Delivery::Appended(_));
                settle(&mut handle, failed_release(), delivered, appended).map(|delivery| {
                    match delivery {
                        Delivery::Held(receipt) | Delivery::Appended(receipt) => Some(receipt),
                    }
                })
            }
            Verb::Lookup => {
                file.lock_shared().expect("take the shared lock");
                let found = find::<false>(file, key.as_bytes());
                settle(&mut handle, failed_release(), found, |_| false).map(|found| match found {
                    Found::Held(receipt) => Some(receipt),
                    Found::Absent { .. } | Found::Torn | Found::TornUnderKey => None,
                })
            }
        };
        assert!(handle.is_none(), "a failed release retires the handle");
        answer.map_err(|error| error.kind())
    }

    fn assert_retired(answer: Result<Option<Receipt>, PortError>) {
        let error = answer.expect_err("a retired handle answers an error");
        assert_eq!(error.kind(), PortErrorKind::Unavailable);
        assert!(error.detail().contains("handle is retired"), "{error:?}");
    }

    #[test]
    fn a_failed_release_retires_the_handle_and_keeps_a_synced_receipt() {
        let scratch = Scratch::new("retire");
        let (first, second) = (operation("first", b"one"), operation("second", b"two"));

        let retired = scratch.open();
        let kept = settle_a_failed_release(&retired, Verb::Deliver, &first, b"one");
        assert_eq!(kept, Ok(Some(receipt(1))));
        assert!(
            lock_is_free(&scratch.file),
            "the lock is free while the retired handle lives"
        );
        let held = fs::read(&scratch.file).expect("read the file");

        let holder = File::open(&scratch.file).expect("open the file for the holder");
        holder.try_lock().expect("take the file's exclusive lock");
        assert_retired(retired.deliver(&second, b"two").map(Some));
        assert_retired(retired.lookup(&first));
        holder.unlock().expect("release the holder's lock");
        assert_eq!(fs::read(&scratch.file).expect("read the file"), held);

        let fresh = scratch.open();
        assert_eq!(fresh.lookup(&first), Ok(Some(receipt(1))));
        assert_eq!(fresh.deliver(&second, b"two"), Ok(receipt(2)));
        assert_eq!(fresh.lookup(&second), Ok(Some(receipt(2))));
        assert_retired(retired.lookup(&second));
        scratch.finish();
    }

    #[test]
    fn a_failed_release_retires_the_handle_under_each_lock_and_answer() {
        use PortErrorKind::{OutcomeUnknown, Unavailable};
        let scratch = Scratch::new("answers");
        let first = operation("first", b"one");
        assert_eq!(scratch.open().deliver(&first, b"one"), Ok(receipt(1)));

        for verb in [Verb::Deliver, Verb::Lookup] {
            let retired = scratch.open();
            let answer = settle_a_failed_release(&retired, verb, &first, b"one");
            assert_eq!(answer, Err(Unavailable));
            assert!(lock_is_free(&scratch.file));
            assert_retired(retired.lookup(&first));
        }

        let retired = scratch.open();
        let mut handle = retired.handle();
        let file = handle.as_ref().expect("a handle in service");
        file.lock().expect("take the exclusive lock");
        let own = Err::<(), _>(PortError::new(OutcomeUnknown, "the call's own error"));
        let answer = settle(&mut handle, failed_release(), own.clone(), |()| true);
        assert_eq!(answer, own);
        assert!(handle.is_none(), "a failed release retires the handle");
        drop(handle);
        assert!(lock_is_free(&scratch.file));

        let served = scratch.open();
        let mut handle = served.handle();
        assert_eq!(settle(&mut handle, Ok(()), Ok(7), |_| false), Ok(7));
        assert!(handle.is_some(), "a release that succeeds keeps the handle");
        drop(handle);
        assert_eq!(served.lookup(&first), Ok(Some(receipt(1))));
        let text = fs::read_to_string(&scratch.file).expect("read the file");
        assert_eq!(text.lines().count(), 1, "the held key takes one line");
        scratch.finish();
    }
}
