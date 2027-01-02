use std::fmt;
use std::io::ErrorKind;

/// The class of an engine error, from the engine's primary result code.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    /// The engine reported a busy or locked store (primary codes 5 and 6).
    Busy,
    /// The engine reported a full disk or store (primary code 13), or the filesystem ran out of space.
    Full,
    /// The engine reported a disk I/O error (primary code 10), or a filesystem call failed.
    Io,
    /// The engine read the file as damaged or as no database (primary codes 11 and 26); `Damaged` carries it.
    Corrupt,
    /// Every other code, and an error the wrapper raised with no engine code.
    Other,
}

impl ErrorClass {
    /// Reads the class from the code's low byte, so an extended code takes the class of its primary code.
    #[must_use]
    pub(crate) const fn of_code(code: i32) -> Self {
        match code & 0xff {
            5 | 6 => Self::Busy,
            13 => Self::Full,
            10 => Self::Io,
            11 | 26 => Self::Corrupt,
            _ => Self::Other,
        }
    }
}

impl fmt::Display for ErrorClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Busy => "busy",
            Self::Full => "full",
            Self::Io => "I/O",
            Self::Corrupt => "corrupt",
            Self::Other => "other",
        })
    }
}

/// Why `create`, `open` or `from_connection` returned no handle.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// `create` received an existing path.
    PathExists,
    /// `open` found an absent, symbolic-link or non-directory store path, an absent or irregular `store.db`, a
    /// `store.db` with more than one hard link, or an engine file that is irregular or has more than one hard link.
    /// `from_connection` found an irregular entry or a file with more than one hard link at the connection's main
    /// file path. `gate` or `empty_log` found a `-wal` entry that `regular`
    /// refuses, or one that `shared` reports as having a second link or the device and inode of the store file or
    /// the index.
    /// `held_log` requires the opened `-wal` file to be a regular file.
    NotRegularFile,
    /// The directory, the store file or an engine file has a group or other mode bit.
    ModeBits,
    /// The engine reads the file as no database or as damaged.
    Damaged {
        /// The engine's extended result code.
        code: i32,
    },
    /// The file's application id is absent or another application's.
    ApplicationId {
        /// The application id the file holds; 0 where it holds none.
        found: i64,
    },
    /// The file's `user_version` is 0 or negative.
    NoLayout,
    /// The file's layout number is above this binary's highest.
    NewerLayout {
        /// The layout number the file holds.
        found: i64,
        /// The highest layout number this binary knows.
        known: i64,
    },
    /// The file's journal mode is other than the write-ahead log.
    JournalMode,
    /// The file's schema differs from the schema of its own layout.
    Schema,
    /// The `meta` row is missing, names another layout than `user_version`, holds a form level or a clock mark
    /// that is no integer, or holds a form level below 1 or a clock mark below 0.
    Meta,
    /// The `meta` row's form level is above the form level this binary writes.
    NewerFormLevel {
        /// The form level the `meta` row holds.
        found: i64,
        /// The form level this binary writes.
        known: i64,
    },
    /// The store stands below the least layout at which a store that holds a record opens, and holds a record.
    PopulatedOlderLayout {
        /// The layout number the file holds.
        found: i64,
        /// The least layout at which a store that holds a record opens.
        least: i64,
    },
    /// `from_connection` received a connection inside a transaction or with an active statement.
    InTransaction,
    /// A pending step's log budget exceeds the bytes the frame guard admits.
    LogBudget {
        /// `step` identifies the pending step by its budget-check label.
        step: &'static str,
        /// The step's log budget in bytes.
        budget: u64,
        /// The bytes of log the frame guard admits.
        admitted: u64,
    },
    CommitsBehindFailingFrame,
    FirstBlockNotAsWritten,
    /// Any other engine or filesystem error, at a named step.
    Failed {
        /// The name of the step that failed.
        step: &'static str,
        /// The error's class, other than `Corrupt`.
        class: ErrorClass,
        /// The engine's extended result code, the operating system's error number, or 0 where the error
        /// carries neither.
        code: i32,
    },
}

impl OpenError {
    pub(crate) fn engine(step: &'static str) -> impl Fn(rusqlite::Error) -> Self {
        move |error| {
            let code = extended_code(&error);
            match ErrorClass::of_code(code) {
                ErrorClass::Corrupt => Self::Damaged { code },
                class => Self::Failed { step, class, code },
            }
        }
    }

    pub(crate) fn io(step: &'static str) -> impl Fn(std::io::Error) -> Self {
        move |error| {
            let (class, code) = io_class(&error);
            Self::Failed { step, class, code }
        }
    }

    /// An engine setting at `step` that read back other than as set.
    pub(crate) const fn setting(step: &'static str) -> Self {
        Self::Failed {
            step,
            class: ErrorClass::Other,
            code: 0,
        }
    }
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PathExists => f.write_str("the store path already exists"),
            Self::NotRegularFile => f.write_str(
                "no regular store, or the store file or an engine file is irregular or hard-linked",
            ),
            Self::ModeBits => f.write_str(
                "the store directory, the store file or an engine file has a group or other mode bit",
            ),
            Self::Damaged { code } => write!(
                f,
                "the store file is damaged or is no database (extended code {code})"
            ),
            Self::ApplicationId { found } => write!(
                f,
                "the store file's application id {:#x} is absent or another application's",
                found & 0xffff_ffff
            ),
            Self::NoLayout => f.write_str("the store file names no layout"),
            Self::NewerLayout { found, known } => write!(
                f,
                "the store file's layout {found} is newer than this binary's layout {known}"
            ),
            Self::JournalMode => f.write_str("the store file is not in write-ahead log mode"),
            Self::Schema => f.write_str("the store file's schema differs from its layout's"),
            Self::Meta => f.write_str(
                "the store file's meta row is missing, names another layout or holds a cell out of range",
            ),
            Self::NewerFormLevel { found, known } => write!(
                f,
                "the store file's form level {found} is newer than this binary's form level {known}"
            ),
            Self::PopulatedOlderLayout { found, least } => write!(
                f,
                "the store file's layout {found} is below layout {least} and the store holds records"
            ),
            Self::InTransaction => f.write_str("the connection has a transaction or an active statement"),
            Self::LogBudget { step, budget, admitted } => write!(
                f,
                "{step}: the step's log could reach {budget} bytes, above the {admitted} bytes the frame guard admits"
            ),
            Self::CommitsBehindFailingFrame => f.write_str(
                "whole commits stand in the store's log behind a frame that fails; copy the data directory aside with the service stopped and run no word on this root",
            ),
            Self::FirstBlockNotAsWritten => f.write_str(
                "the first block of the store's log does not stand as it was written; copy the data directory aside with the service stopped and run no word on this root",
            ),
            Self::Failed { step, class, code } => f.write_str(&failed(step, *class, *code)),
        }
    }
}

impl std::error::Error for OpenError {}

/// The engine's extended result code, or 0 for an error the wrapper raised.
pub(crate) fn extended_code(error: &rusqlite::Error) -> i32 {
    match error {
        rusqlite::Error::SqliteFailure(failure, _)
        | rusqlite::Error::SqlInputError { error: failure, .. } => failure.extended_code,
        _ => 0,
    }
}

/// A system error's class, `Full` where the system reports no space or an exceeded quota and `Io` otherwise, and
/// its error number, 0 where it carries none.
fn io_class(error: &std::io::Error) -> (ErrorClass, i32) {
    let class = match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => ErrorClass::Full,
        _ => ErrorClass::Io,
    };
    (class, error.raw_os_error().unwrap_or(0))
}

fn failed(step: impl fmt::Display, class: ErrorClass, code: i32) -> String {
    format!("{step} failed: {class} error, code {code}")
}

/// The step of a commit, a read, a directory sync or a checkpoint at which a handle met the fault that quarantined
/// it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// `BEGIN IMMEDIATE` returned a non-busy error or left the connection in autocommit.
    Begin,
    /// Reading the `meta` row failed; the row is missing or holds another layout or form level; its clock mark
    /// has a non-integer storage class or a negative value; or the store's schema changed since the handle's
    /// checks.
    Meta,
    /// A check or a fence failed in the engine, a check read a version below 1, or a fence read a task body that
    /// does not decode.
    Guard,
    /// An insert or an update of a put failed in the engine.
    Put,
    /// Raising the clock mark failed in the engine.
    ClockMark,
    /// `COMMIT` failed, and whether the transaction applied is unknown to the handle; or `COMMIT` left the
    /// transaction open, and the handle rolled it back.
    Commit,
    /// `ROLLBACK` failed or left the transaction open, or a transaction stood open at the handle's next call.
    Rollback,
    /// A read met the engine's corruption error, a missing required row, a cell of another storage class, a body
    /// that does not decode, a row whose key or version is invalid, or a record that lacks the entry its
    /// indexed read selected it by, a summary whose count and time disagree, or a clock mark that is missing,
    /// negative or of another storage class.
    Read,
    /// `open` or `from_connection` could not open the store directory's handle, or its sync failed.
    DirectorySync,
    /// `checkpoint` returned an error in `room`, before the commit's write, or in `copy`, after the commit applied; or the `NOOP` read in `copy` returned an error whose primary code differs from `SQLITE_BUSY`.
    Checkpoint,
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Begin => "begin",
            Self::Meta => "meta row",
            Self::Guard => "guard",
            Self::Put => "put",
            Self::ClockMark => "clock mark",
            Self::Commit => "commit",
            Self::Rollback => "rollback",
            Self::Read => "read",
            Self::DirectorySync => "directory sync",
            Self::Checkpoint => "checkpoint",
        })
    }
}

/// The fault that quarantined a handle: the phase, the error's class and the engine's extended code; a fault
/// of `Phase::DirectorySync` holds the class and the error number of the system's error instead. A fault
/// that carries no code holds 0: class `Corrupt` for damaged stored bytes, class `Other` for a moved
/// `meta` row, a transaction-control statement that left the transaction state unchanged, a transaction left
/// open, or an error the wrapper raised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    phase: Phase,
    class: ErrorClass,
    code: i32,
}

impl Fault {
    pub(crate) fn engine(phase: Phase, error: &rusqlite::Error) -> Self {
        let code = extended_code(error);
        Self {
            phase,
            class: ErrorClass::of_code(code),
            code,
        }
    }

    /// A stored value that fails the adapter's checks: a body that does not decode, a key, version, entry or
    /// mark that is invalid, a missing required row, or a summary that disagrees with itself.
    pub(crate) const fn damage(phase: Phase) -> Self {
        Self {
            phase,
            class: ErrorClass::Corrupt,
            code: 0,
        }
    }

    /// A failed open or sync of the store directory's handle, with the class and the error number that
    /// `create` reports for the same error.
    pub(crate) fn directory_sync(error: &std::io::Error) -> Self {
        let (class, code) = io_class(error);
        Self {
            phase: Phase::DirectorySync,
            class,
            code,
        }
    }

    /// A fault with no engine error at `phase`: a transaction left open, a moved `meta` row or schema, or a
    /// `BEGIN`, `COMMIT` or `ROLLBACK` that reported success and left the autocommit state unchanged.
    pub(crate) const fn other(phase: Phase) -> Self {
        Self {
            phase,
            class: ErrorClass::Other,
            code: 0,
        }
    }

    /// The phase identifies the commit, read, directory sync, or checkpoint step at which the handle encountered
    /// the fault that quarantined it.
    #[must_use]
    pub const fn phase(&self) -> Phase {
        self.phase
    }

    /// The class of the engine's error, or of the system's error for `Phase::DirectorySync`; `Corrupt` for
    /// damaged stored bytes and `Other` for a fault with no error.
    #[must_use]
    pub const fn class(&self) -> ErrorClass {
        self.class
    }

    /// The engine's extended result code, the system's error number for `Phase::DirectorySync`, or 0 for a
    /// fault that carries neither.
    #[must_use]
    pub const fn code(&self) -> i32 {
        self.code
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&failed(self.phase, self.class, self.code))
    }
}
