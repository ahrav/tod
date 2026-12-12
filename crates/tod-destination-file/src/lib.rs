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
/// A failure before any byte is appended is `Unavailable`, and a failure of the append or of its sync is
/// `OutcomeUnknown`; the adapter never answers `Refused`. A failed `lookup` is `Unavailable`. A file whose last
/// byte is no line end, or that holds a line of another form, is outside this contract.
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

/// The receipt of the first line whose key is `operation`'s id, and the count of lines the file holds.
fn find(mut file: &File, operation: &Operation) -> Result<(Option<Receipt>, usize), PortError> {
    let mut text = Vec::new();
    file.seek(SeekFrom::Start(0))
        .and_then(|_| file.read_to_end(&mut text))
        .map_err(|error| failed(PortErrorKind::Unavailable, "read", &error))?;
    let count = text.iter().filter(|&&byte| byte == b'\n').count();
    let key = format!(r#"{{"key":"{}","#, hex(operation.id.as_bytes()));
    let mut lines = text.split(|&byte| byte == b'\n');
    let Some(line) = lines.find(|line| line.starts_with(key.as_bytes())) else {
        return Ok((None, count));
    };
    let field = br#","receipt":""#;
    let start = line
        .windows(field.len())
        .rposition(|window| window == field);
    let receipt = start
        .and_then(|start| line.get(start + field.len()..)?.strip_suffix(br#""}"#))
        .and_then(|receipt| Receipt::new(std::str::from_utf8(receipt).ok()?).ok());
    let detail = "the line held under the key carries no receipt";
    let receipt = receipt.ok_or_else(|| PortError::new(PortErrorKind::Unavailable, detail))?;
    Ok((Some(receipt), count))
}

/// Runs `call` under the file's lock, exclusive or shared, and returns its answer with the result of the
/// lock's release.
fn locked<T>(
    file: &File,
    exclusive: bool,
    call: impl FnOnce(&File) -> T,
) -> Result<(T, io::Result<()>), PortError> {
    let taken = if exclusive {
        file.lock()
    } else {
        file.lock_shared()
    };
    taken.map_err(|error| failed(PortErrorKind::Unavailable, "lock", &error))?;
    let answer = call(file);
    Ok((answer, file.unlock()))
}

/// The receipt of the write held under `operation`'s id, with `false`, or the receipt of the line this call
/// appends and syncs, with `true`.
fn append_once(
    mut file: &File,
    operation: &Operation,
    payload: &[u8],
) -> Result<(Receipt, bool), PortError> {
    let (held, count) = find(file, operation)?;
    if let Some(receipt) = held {
        return Ok((receipt, false));
    }
    let receipt = format!("line-{}", count + 1);
    let line = format!(
        r#"{{"key":"{}","destination":"{}","payload":"{}","payload_hash":"{}","receipt":"{receipt}"}}"#,
        hex(operation.id.as_bytes()),
        hex(operation.destination.as_str().as_bytes()),
        hex(payload),
        hex(operation.payload_hash.as_bytes()),
    );
    let receipt = Receipt::new(&receipt).expect("line-<n> stays within the receipt bound");
    file.write_all(format!("{line}\n").as_bytes())
        .and_then(|()| file.sync_data())
        .map_err(|error| failed(PortErrorKind::OutcomeUnknown, "append", &error))?;
    Ok((receipt, true))
}

impl Destination for FileDestination {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let file = self.handle();
        let (answer, unlocked) = locked(&file, true, |file| append_once(file, operation, payload))?;
        let (receipt, appended) = answer?;
        let kind = if appended {
            PortErrorKind::OutcomeUnknown
        } else {
            PortErrorKind::Unavailable
        };
        unlocked.map_err(|error| failed(kind, "unlock", &error))?;
        Ok(receipt)
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        let file = self.handle();
        let (answer, unlocked) = locked(&file, false, |file| find(file, operation))?;
        let (held, _) = answer?;
        unlocked.map_err(|error| failed(PortErrorKind::Unavailable, "unlock", &error))?;
        Ok(held)
    }
}
