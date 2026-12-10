use std::fmt;
use std::io::ErrorKind;

use tod_core::port_error::{PortError, PortErrorKind};

/// The class of an engine error, from the engine's primary result code.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    /// The engine reported a busy or locked store (primary codes 5 and 6).
    Busy,
    /// The engine reported a full disk or store (primary code 13), or the filesystem ran out of space. commentlint: allow(JUDGE)
    Full,
    /// The engine reported a disk I/O error (primary code 10), or a filesystem call failed.
    Io,
    /// The engine read the file as damaged or as no database (primary codes 11 and 26); `Damaged` carries it. commentlint: allow(JUDGE)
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
    /// `store.db` is absent or irregular, or an engine file beside it is irregular. commentlint: allow(JUDGE)
    NotRegularFile,
    /// The directory, the store file or an engine file has a group or other mode bit. commentlint: allow(JUDGE)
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
    /// The file's `user_version` is 0 or negative. commentlint: allow(JUDGE)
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
    /// The `meta` row is missing or names a layout other than the file's `user_version`.
    Meta,
    /// The `meta` row's form level is above the level of the records this binary reads.
    NewerFormLevel {
        /// The form level the `meta` row holds.
        found: i64,
        /// The form level this binary reads and writes, `SchemaVersion::INITIAL`.
        known: i64,
    },
    /// `from_connection` received a connection inside a transaction or with an active statement. commentlint: allow(JUDGE)
    InTransaction,
    /// Any other engine or filesystem error, at a named step.
    Failed {
        /// The name of the step that failed. commentlint: allow(JUDGE)
        step: &'static str,
        /// The error's class, other than `Corrupt`. commentlint: allow(JUDGE)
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
        move |error| Self::Failed {
            step,
            class: match error.kind() {
                ErrorKind::StorageFull | ErrorKind::QuotaExceeded => ErrorClass::Full,
                _ => ErrorClass::Io,
            },
            code: error.raw_os_error().unwrap_or(0),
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
            Self::NotRegularFile => {
                f.write_str("the store file or an engine file beside it is absent or irregular")
            }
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
            Self::Meta => {
                f.write_str("the store file's meta row is missing or names another layout")
            }
            Self::NewerFormLevel { found, known } => write!(
                f,
                "the store file's form level {found} is newer than this binary's form level {known}"
            ),
            Self::InTransaction => f.write_str("the connection is inside a transaction"),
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

fn failed(step: &str, class: ErrorClass, code: i32) -> String {
    format!("{step} failed: {class} error, code {code}")
}

pub(crate) fn unavailable(step: &'static str) -> impl Fn(rusqlite::Error) -> PortError {
    move |error| {
        let code = extended_code(&error);
        PortError::new(
            PortErrorKind::Unavailable,
            &failed(step, ErrorClass::of_code(code), code),
        )
    }
}

/// The step of a commit or a read at which a handle met the fault that quarantined it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// `BEGIN IMMEDIATE` failed with an error of a class other than busy.
    Begin,
    /// Reading the `meta` row failed, or the row is missing or holds another layout or form level.
    Meta,
    /// A check or a fence failed in the engine, or a fence read a task body that does not decode.
    Guard,
    /// An insert or an update of a put failed in the engine.
    Put,
    /// Raising the clock mark failed in the engine.
    ClockMark,
    /// `COMMIT` failed; whether the transaction applied is unknown to the handle.
    Commit,
    /// `ROLLBACK` after a refused guard or put failed, or a transaction stood open at the handle's next call.
    Rollback,
    /// A read met the engine's corruption error, a body that does not decode or a row whose key differs.
    Read,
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
        })
    }
}

/// The fault that quarantined a handle: the phase, the error's class and the engine's extended code, or 0
/// where the fault came from the stored bytes and carries no engine code.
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

    /// Stored bytes that do not decode as their row's record.
    pub(crate) const fn damage(phase: Phase) -> Self {
        Self {
            phase,
            class: ErrorClass::Corrupt,
            code: 0,
        }
    }

    /// A transaction that a panic or a failed `ROLLBACK` left open, found and rolled back at the handle's next
    /// call.
    pub(crate) const fn left_open() -> Self {
        Self {
            phase: Phase::Rollback,
            class: ErrorClass::Other,
            code: 0,
        }
    }

    /// A `meta` row that another process moved to another layout or form level, or removed.
    pub(crate) const fn moved() -> Self {
        Self {
            phase: Phase::Meta,
            class: ErrorClass::Other,
            code: 0,
        }
    }

    /// The step of the commit or the read that met the fault.
    #[must_use]
    pub const fn phase(&self) -> Phase {
        self.phase
    }

    /// The class of the engine's error, or `Corrupt` for stored bytes that do not decode.
    #[must_use]
    pub const fn class(&self) -> ErrorClass {
        self.class
    }

    /// The engine's extended result code, or 0 for a fault found in the stored bytes.
    #[must_use]
    pub const fn code(&self) -> i32 {
        self.code
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} failed: {} error, code {}",
            self.phase, self.class, self.code
        )
    }
}
