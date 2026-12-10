use std::fmt;
use std::io::ErrorKind;

use tod_core::port_error::{PortError, PortErrorKind};

#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    Busy,
    Full,
    Io,
    Corrupt,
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

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    PathExists,
    NotDirectory,
    ModeBits,
    NoMarker,
    Marker,
    MarkerLayout {
        found: u64,
    },
    HashName,
    NotRegularFile,
    Damaged {
        code: i32,
    },
    ApplicationId {
        found: i64,
    },
    NoLayout,
    NewerLayout {
        found: i64,
    },
    JournalMode,
    Schema,
    Meta,
    InTransaction,
    AlreadyOpen,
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

pub(crate) struct Failure {
    pub(crate) error: PortError,
    pub(crate) fault: Option<Fault>,
}

impl From<OpenError> for Failure {
    fn from(error: OpenError) -> Self {
        Self {
            error: error.port(),
            fault: None,
        }
    }
}
