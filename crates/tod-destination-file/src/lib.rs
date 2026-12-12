//! Tod's file destination for tests: a file that holds one line for each operation id it accepted.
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
//! Each `deliver` and `lookup` waits for any conflicting lock before reading the whole file under its lock.

#![forbid(unsafe_code)]

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::Destination;
use tod_core::records::{Operation, Receipt};

/// Handles opened on the same file share one destination store, and the file holds at most one line for each
/// key.
///
/// A handle's mutex serializes the callers of one handle, since a file lock belongs to the whole open file.
/// Across handles and processes, `deliver` takes an exclusive file lock and `lookup` takes a shared file lock, so
/// lookups can run concurrently while each delivery runs alone. Under the exclusive lock, `deliver` reads the
/// whole file and matches `key` among its complete lines: it returns the first matching line's receipt,
/// `line-<n>` by the line's ordinal, or it appends the operation's line and syncs the file's data. A call that
/// finds its key's line syncs the file's data before the receipt returns.
///
/// A failure before the append starts is `Unavailable`, and a failure of the append or of its sync is
/// `OutcomeUnknown`. A failed `lookup` is `Unavailable`.
///
/// The contract assumes a local filesystem whose data sync reaches stable storage and whose file lock excludes
/// across open files, and a file whose syncs have all succeeded. It covers a file of complete lines of the form
/// above whose last byte is a line end. If the final line is partial, `deliver` returns the receipt from the
/// first complete line with a matching `key`, and otherwise answers `Unavailable` and leaves the file's bytes as
/// they are. `lookup` returns `Unavailable` if the partial line starts with the `key` field for the requested
/// operation id or stops inside that field, since the torn write can be the call's own.
#[derive(Debug)]
pub struct FileDestination {
    file: Mutex<File>,
}

/// `open` returns `OpenError` if opening the path for reading and appending fails or the opened file has a type
/// other than regular. [`std::error::Error::source`] gives the cause.
#[derive(Debug)]
#[non_exhaustive]
pub struct OpenError {
    source: io::Error,
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the destination file could not be opened")
    }
}

impl std::error::Error for OpenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

impl FileDestination {
    /// `open` opens an existing regular file at `path` for reading and appending, preserving its contents and
    /// mode. `open` checks the opened file's type, so it accepts a symbolic link that resolves to a regular file.
    ///
    /// # Errors
    ///
    /// `open` returns [`OpenError`] if opening the path for reading and appending fails, as it does for a
    /// directory, or the opened file has a type other than regular, as a device has. For an opened nonregular
    /// file, `OpenError` has a source of kind [`io::ErrorKind::InvalidInput`].
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        let file = OpenOptions::new().read(true).append(true).open(path);
        let file = file.map_err(|source| OpenError { source })?;
        let found = file.metadata().map_err(|source| OpenError { source })?;
        if !found.is_file() {
            let detail = "the destination path names no regular file";
            let source = io::Error::new(io::ErrorKind::InvalidInput, detail);
            return Err(OpenError { source });
        }
        Ok(Self {
            file: Mutex::new(file),
        })
    }

    fn handle(&self) -> MutexGuard<'_, File> {
        self.file.lock().unwrap_or_else(PoisonError::into_inner)
    }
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

/// The bytes after the file's last line end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tail {
    /// The file is empty or its last byte is a line end.
    Whole,
    /// A partial line that opens with another key's prefix or with other bytes.
    Partial,
    /// A partial line that opens with the call's key prefix or stops inside it.
    PartialUnderKey,
}

/// What a read of the whole file found for one key.
struct Found {
    /// The receipt of the first complete line under the key.
    held: Option<Receipt>,
    /// The count of complete lines.
    lines: usize,
    tail: Tail,
}

/// Reads the whole file and matches the key among its complete lines. A found line is synced before its receipt
/// returns, which covers a line whose appender stopped between its write and its sync.
fn find(mut file: &File, operation: &Operation) -> Result<Found, PortError> {
    let mut text = Vec::new();
    file.seek(SeekFrom::Start(0))
        .and_then(|_| file.read_to_end(&mut text))
        .map_err(|error| failed(PortErrorKind::Unavailable, "read", &error))?;
    let key = key_prefix(operation);
    let end = text
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |at| at + 1);
    let (complete, after) = text.split_at(end);
    let mut segments = complete.split(|&byte| byte == b'\n');
    let held = segments.position(|line| line.starts_with(key.as_bytes()));
    if held.is_some() {
        file.sync_data()
            .map_err(|error| failed(PortErrorKind::Unavailable, "sync", &error))?;
    }
    let tail = match after {
        [] => Tail::Whole,
        partial if partial.starts_with(key.as_bytes()) || key.as_bytes().starts_with(partial) => {
            Tail::PartialUnderKey
        }
        _ => Tail::Partial,
    };
    Ok(Found {
        held: held.map(|n| receipt(n + 1)),
        lines: complete.iter().filter(|&&byte| byte == b'\n').count(),
        tail,
    })
}

fn partial_line() -> PortError {
    let detail = "the destination file ends in a partial line";
    PortError::new(PortErrorKind::Unavailable, detail)
}

/// The answer of one `deliver` under the lock.
enum Delivery {
    /// The receipt of the first complete line under the key, which the call found.
    Held(Receipt),
    /// The receipt of the line this call appended and synced.
    Appended(Receipt),
}

/// The receipt of the write held under `operation`'s id, or of the line this call appends and syncs. A file whose
/// last line is partial takes no further line.
fn append_once(
    mut file: &File,
    operation: &Operation,
    payload: &[u8],
) -> Result<Delivery, PortError> {
    let found = find(file, operation)?;
    if let Some(receipt) = found.held {
        return Ok(Delivery::Held(receipt));
    }
    if found.tail != Tail::Whole {
        return Err(partial_line());
    }
    let receipt = receipt(found.lines + 1);
    let line = format!(
        "{}\"destination\":\"{}\",\"payload\":\"{}\",\"payload_hash\":\"{}\",\"receipt\":\"{}\"}}\n",
        key_prefix(operation),
        hex(operation.destination.as_str().as_bytes()),
        hex(payload),
        hex(operation.payload_hash.as_bytes()),
        receipt.as_str(),
    );
    file.write_all(line.as_bytes())
        .and_then(|()| file.sync_data())
        .map_err(|error| failed(PortErrorKind::OutcomeUnknown, "append", &error))?;
    Ok(Delivery::Appended(receipt))
}

impl Destination for FileDestination {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let file = self.handle();
        file.lock()
            .map_err(|error| failed(PortErrorKind::Unavailable, "lock", &error))?;
        let delivered = append_once(&file, operation, payload);
        let released = file.unlock();
        // A line this call appended and synced stands whatever the release answers.
        match (delivered?, released) {
            (Delivery::Appended(receipt), _) | (Delivery::Held(receipt), Ok(())) => Ok(receipt),
            (Delivery::Held(_), Err(error)) => {
                Err(failed(PortErrorKind::Unavailable, "unlock", &error))
            }
        }
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        let file = self.handle();
        file.lock_shared()
            .map_err(|error| failed(PortErrorKind::Unavailable, "lock", &error))?;
        let found = find(&file, operation);
        let released = file.unlock();
        let found = found?;
        released.map_err(|error| failed(PortErrorKind::Unavailable, "unlock", &error))?;
        match found {
            Found {
                held: Some(receipt),
                ..
            } => Ok(Some(receipt)),
            Found {
                tail: Tail::PartialUnderKey,
                ..
            } => Err(partial_line()),
            Found { .. } => Ok(None),
        }
    }
}
