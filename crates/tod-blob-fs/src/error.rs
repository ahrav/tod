use std::fmt;
use std::io::ErrorKind;

use tod_core::port_error::{PortError, PortErrorKind};

use crate::State;

/// The class of an engine or filesystem error. An engine error takes the class of its primary result code,
/// the low eight bits of its extended code.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    /// Primary codes 5 and 6: the file is busy or locked.
    Busy,
    /// Primary code 13, or a filesystem call that found no space or quota.
    Full,
    /// Primary code 10 maps to `Io`. `Io` is the default class for filesystem errors.
    Io,
    /// Primary codes 11 and 26: the engine reads the file as damaged or as no database.
    Corrupt,
    /// `Other` covers the remaining primary codes.
    Other,
}

impl ErrorClass {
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

/// `OpenError` reports failures from `create`, `open`, and `adopt`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// If the path exists, `create` requires an empty directory there.
    PathExists,
    /// `open` requires a directory at the root path.
    NotDirectory,
    /// The root, the marker or a compartment's file has a group or other mode bit.
    ModeBits,
    /// `open` requires the marker `LAYOUT` in the root.
    NoMarker,
    /// `open` requires the marker to be a regular file whose bytes parse as a marker.
    Marker,
    /// The marker must name layout 1.
    MarkerLayout { found: u64 },
    /// The marker must name the hash `blake3`.
    HashName,
    /// A compartment's file must be a regular file.
    NotRegularFile,
    /// The engine reads the file as damaged or as no database; `code` is the engine's extended result code.
    Damaged { code: i32 },
    /// The file's application id must be the blob store's `0x546F6442`; `found` is 0 for a file that holds
    /// none.
    ApplicationId { found: i64 },
    /// The file's `user_version` is 0 or negative.
    NoLayout,
    /// The file's `user_version` is above 1, the newest layout this crate reads.
    NewerLayout { found: i64 },
    /// The file's journal mode must be the write-ahead log.
    JournalMode,
    /// The file's schema must equal the layout's.
    Schema,
    /// The `meta` row must name this compartment.
    Meta,
    /// `adopt` received a connection inside a transaction or with an active statement.
    InTransaction,
    /// `adopt` named a compartment whose file the handle holds open.
    AlreadyOpen,
    /// An engine or filesystem error at a named step; `code` is the engine's extended result code, the
    /// operating system's error number, or 0.
    Failed {
        step: &'static str,
        class: ErrorClass,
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

    pub(crate) const fn setting(step: &'static str) -> Self {
        Self::Failed {
            step,
            class: ErrorClass::Other,
            code: 0,
        }
    }

    pub(crate) fn port(&self) -> PortError {
        let kind = match self {
            Self::Failed { .. } => PortErrorKind::Unavailable,
            _ => PortErrorKind::Refused,
        };
        PortError::new(kind, &format!("the compartment's file: {self}"))
    }
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Failed { step, class, code } => f.write_str(&failed(step, *class, *code)),
            reason => write!(f, "{reason:?}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// `Fault` records the first error that quarantined the handle. `code` is the engine's extended result
/// code, the operating system's error number, or 0.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    pub step: &'static str,
    pub class: ErrorClass,
    pub code: i32,
}

impl Fault {
    pub(crate) fn engine(step: &'static str, error: &rusqlite::Error) -> Self {
        let code = extended_code(error);
        Self {
            step,
            class: ErrorClass::of_code(code),
            code,
        }
    }

    pub(crate) fn io(step: &'static str, error: &std::io::Error) -> Self {
        let (class, code) = io_class(error);
        Self { step, class, code }
    }

    pub(crate) const fn other(step: &'static str) -> Self {
        Self {
            step,
            class: ErrorClass::Other,
            code: 0,
        }
    }

    pub(crate) fn port(self, kind: PortErrorKind) -> PortError {
        PortError::new(kind, &self.to_string())
    }

    pub(crate) fn usable(self) -> Failure {
        Failure {
            error: self.port(PortErrorKind::Unavailable),
            fault: None,
        }
    }

    pub(crate) fn refused(self) -> Failure {
        Failure {
            error: self.port(PortErrorKind::Refused),
            fault: None,
        }
    }

    pub(crate) fn quarantine(self, kind: PortErrorKind) -> Failure {
        Failure {
            error: self.port(kind),
            fault: Some(self),
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&failed(self.step, self.class, self.code))
    }
}

pub(crate) fn extended_code(error: &rusqlite::Error) -> i32 {
    match error {
        rusqlite::Error::SqliteFailure(failure, _)
        | rusqlite::Error::SqlInputError { error: failure, .. } => failure.extended_code,
        _ => 0,
    }
}

fn io_class(error: &std::io::Error) -> (ErrorClass, i32) {
    let class = match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => ErrorClass::Full,
        _ => ErrorClass::Io,
    };
    (class, error.raw_os_error().unwrap_or(0))
}

fn failed(step: &str, class: ErrorClass, code: i32) -> String {
    format!("{step} failed: {class:?} error, code {code}")
}

/// `Failure` carries the call's port error. When the error quarantines the handle, `Failure` also carries
/// the fault.
pub(crate) struct Failure {
    pub(crate) error: PortError,
    pub(crate) fault: Option<Fault>,
}

const TOO_BIG: i32 = 18;

/// A busy `BEGIN` leaves the handle usable, and an oversized payload is `Refused`; every other write error
/// quarantines the handle.
pub(crate) fn write_failure(step: &'static str, error: &rusqlite::Error) -> Failure {
    let fault = Fault::engine(step, error);
    match (fault.class, fault.code & 0xff) {
        (ErrorClass::Busy, _) => fault.usable(),
        (_, TOO_BIG) => fault.refused(),
        _ => fault.quarantine(PortErrorKind::Unavailable),
    }
}

/// The engine's corruption error quarantines the handle; the probe's oversized payload is `Refused`.
pub(crate) fn read_failure(step: &'static str, error: &rusqlite::Error) -> Failure {
    let fault = Fault::engine(step, error);
    match (fault.class, fault.code & 0xff) {
        (ErrorClass::Corrupt, _) => fault.quarantine(PortErrorKind::Unavailable),
        (_, TOO_BIG) => fault.refused(),
        _ => fault.usable(),
    }
}

/// `settle` keeps the first fault that quarantines the handle.
pub(crate) fn settle<T>(state: &mut State, result: Result<T, Failure>) -> Result<T, PortError> {
    result.map_err(|failure| {
        if let Some(fault) = failure.fault {
            state.fault.get_or_insert(fault);
        }
        failure.error
    })
}

impl From<OpenError> for Failure {
    fn from(error: OpenError) -> Self {
        Self {
            error: error.port(),
            fault: None,
        }
    }
}
