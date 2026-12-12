//! Tod's file destination: a file that holds one line for each operation id it accepted.
//!
//! One held write is one line of ASCII with no space, followed by one line end:
//!
//! ```text
//! {"key":"<K>","destination":"<D>","payload":"<P>","payload_hash":"<H>","receipt":"line-<n>"}
//! ```
//!
//! `<K>` is the operation id and `<H>` the payload hash, each as 64 lowercase hex digits; `<D>` and `<P>` are the
//! lowercase hex of the destination text's bytes and of the payload; `<n>` is the line's ordinal from 1.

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
/// A handle serializes its own calls with a mutex and then takes the file's lock, exclusive for `deliver` and
/// shared for `lookup`, so the check of a key and the append of its line stand under one exclusive lock across
/// handles and processes. Under the lock a call reads the whole file and matches on `key` alone; a `deliver`
/// under a held key returns the first line's receipt and appends nothing, whatever bytes it carries. The
/// handle keeps no key of its own. A `deliver` that appends syncs the file's data before its receipt returns.
///
/// The receipt of a line is `line-<n>`, its ordinal. A call that finds its key's line syncs the file before the
/// receipt returns, so every receipt names a line on stable storage.
///
/// A failure before any byte is appended is `Unavailable`, and a failure of the append or of its sync is
/// `OutcomeUnknown`; once a line is appended and synced, its receipt returns whatever the lock's release
/// answers. The adapter never answers `Refused`. A failed `lookup` is `Unavailable`. A file whose last byte is
/// no line end, or that holds a line of another form, is outside this contract: a `deliver` that finds a
/// partial last line and no line of its key answers `Unavailable` and appends nothing.
#[derive(Debug)]
pub struct FileDestination {
    file: Mutex<File>,
}

/// The destination file could not be opened for reading and appending.
#[derive(Debug)]
#[non_exhaustive]
pub struct OpenError {
    source: io::Error,
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the destination file could not be opened: {}",
            self.source
        )
    }
}

impl std::error::Error for OpenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

impl FileDestination {
    /// Opens the existing file at `path` for reading and appending. The call creates, truncates and changes
    /// nothing: the file's mode stays as its maker set it.
    ///
    /// # Errors
    ///
    /// [`OpenError`] where the path names no file that this process can open for reading and appending.
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        let file = OpenOptions::new().read(true).append(true).open(path);
        let file = file.map_err(|source| OpenError { source })?;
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

/// What a read of the whole file found for one key.
struct Found {
    /// The receipt of the first line under the key.
    held: Option<Receipt>,
    /// The count of line ends.
    lines: usize,
    /// The file is empty or its last byte is a line end.
    whole: bool,
}

/// Reads the whole file. A line found under `operation`'s key is synced before its receipt returns, so a
/// receipt names a line on stable storage also where the call that appended it failed its own sync.
fn find(mut file: &File, operation: &Operation) -> Result<Found, PortError> {
    let mut text = Vec::new();
    file.seek(SeekFrom::Start(0))
        .and_then(|_| file.read_to_end(&mut text))
        .map_err(|error| failed(PortErrorKind::Unavailable, "read", &error))?;
    let key = key_prefix(operation);
    let mut lines = text.split(|&byte| byte == b'\n');
    let held = lines.position(|line| line.starts_with(key.as_bytes()));
    if held.is_some() {
        file.sync_data()
            .map_err(|error| failed(PortErrorKind::Unavailable, "sync", &error))?;
    }
    Ok(Found {
        held: held.map(|n| receipt(n + 1)),
        lines: text.iter().filter(|&&byte| byte == b'\n').count(),
        whole: text.last().is_none_or(|&byte| byte == b'\n'),
    })
}

/// The receipt of the write held under `operation`'s id, with `false`, or the receipt of the line this call
/// appends and syncs, with `true`. A file whose last line is partial takes no further line.
fn append_once(
    mut file: &File,
    operation: &Operation,
    payload: &[u8],
) -> Result<(Receipt, bool), PortError> {
    let found = find(file, operation)?;
    if let Some(receipt) = found.held {
        return Ok((receipt, false));
    }
    if !found.whole {
        let detail = "the destination file ends in a partial line";
        return Err(PortError::new(PortErrorKind::Unavailable, detail));
    }
    let receipt = receipt(found.lines + 1);
    let line = format!(
        r#"{}"destination":"{}","payload":"{}","payload_hash":"{}","receipt":"{}"}}"#,
        key_prefix(operation),
        hex(operation.destination.as_str().as_bytes()),
        hex(payload),
        hex(operation.payload_hash.as_bytes()),
        receipt.as_str(),
    );
    file.write_all(format!("{line}\n").as_bytes())
        .and_then(|()| file.sync_data())
        .map_err(|error| failed(PortErrorKind::OutcomeUnknown, "append", &error))?;
    Ok((receipt, true))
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
            ((receipt, true), _) | ((receipt, false), Ok(())) => Ok(receipt),
            ((_, false), Err(error)) => Err(failed(PortErrorKind::Unavailable, "unlock", &error)),
        }
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        let file = self.handle();
        file.lock_shared()
            .map_err(|error| failed(PortErrorKind::Unavailable, "lock", &error))?;
        let found = find(&file, operation);
        let released = file.unlock();
        let held = found?.held;
        released.map_err(|error| failed(PortErrorKind::Unavailable, "unlock", &error))?;
        Ok(held)
    }
}
