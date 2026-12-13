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
//! Each `deliver` and `lookup` reads the whole file under the file's lock, and under contention it waits for that
//! lock with no bound.

#![forbid(unsafe_code)]

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::Destination;
use tod_core::records::{Operation, Receipt};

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
///
/// The contract asks this of its callers: every handle opens the same file, which stays in place, untruncated
/// and unrewritten while it serves as the store; every other writer takes the same file lock across its check and
/// its append and follows the same line and key rule; the file's maker makes the file's directory entry durable;
/// the filesystem's data sync reaches stable storage and its file lock excludes across open files; and every sync
/// of the file has succeeded, since a sync that succeeds after a failed one leaves the failed data's durability
/// unknown. The adapter detects none of these.
///
/// The contract covers an empty file and a file of complete lines of the form above whose last byte is a line
/// end; a file whose last byte is no line end is outside it, and the adapter then answers as follows and repairs
/// nothing. A key on a complete line keeps its receipt from both verbs. Every other `deliver` answers
/// `Unavailable` and leaves the file's bytes. A `lookup` of a key whose field the partial line opens with, or
/// stops inside, answers `Unavailable`, since the torn write can be that key's, and it does so on every call
/// until the file is repaired; a `lookup` of any other key answers `None`.
#[derive(Debug)]
pub struct FileDestination {
    file: Mutex<File>,
}

/// The reason `open` gives no destination.
#[derive(Debug)]
#[non_exhaustive]
pub enum OpenError {
    /// Reading the path's type or opening the file for reading and appending failed.
    Io(io::Error),
    /// The path names a directory, a device or another file that is no regular file.
    NotRegularFile,
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Io(_) => "the destination file could not be opened",
            Self::NotRegularFile => "the destination path names no regular file",
        })
    }
}

impl std::error::Error for OpenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(source) => Some(source),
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
/// returns, which covers a line whose appender stopped between its write and its sync.
fn find(mut file: &File, key: &[u8]) -> Result<Found, PortError> {
    let mut text = Vec::new();
    file.seek(SeekFrom::Start(0))
        .and_then(|_| file.read_to_end(&mut text))
        .map_err(|error| failed(PortErrorKind::Unavailable, "read", &error))?;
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
/// accepted and `OutcomeUnknown` once one is.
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
fn append_once(
    file: &File,
    operation: &Operation,
    key: &str,
    payload: &[u8],
) -> Result<Delivery, PortError> {
    let lines = match find(file, key.as_bytes())? {
        Found::Held(receipt) => return Ok(Delivery::Held(receipt)),
        Found::Absent { lines } => lines,
        Found::Torn | Found::TornUnderKey => return Err(partial_line()),
    };
    let receipt = receipt(lines + 1);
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
    append_synced(file, line.as_bytes(), |file| file.sync_data())?;
    Ok(Delivery::Appended(receipt))
}

impl Destination for FileDestination {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let key = key_prefix(operation);
        let file = self.handle();
        file.lock()
            .map_err(|error| failed(PortErrorKind::Unavailable, "lock", &error))?;
        let delivered = append_once(&file, operation, &key, payload);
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
        let key = key_prefix(operation);
        let file = self.handle();
        file.lock_shared()
            .map_err(|error| failed(PortErrorKind::Unavailable, "lock", &error))?;
        let found = find(&file, key.as_bytes());
        let released = file.unlock();
        let found = found?;
        released.map_err(|error| failed(PortErrorKind::Unavailable, "unlock", &error))?;
        match found {
            Found::Held(receipt) => Ok(Some(receipt)),
            Found::TornUnderKey => Err(partial_line()),
            Found::Absent { .. } | Found::Torn => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::io::{self, ErrorKind, Write};

    use tod_core::port_error::PortErrorKind;

    use super::{append_all, append_synced};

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
            let sync = |_: &mut &mut Scripted| answer.take().expect("one sync");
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
}
