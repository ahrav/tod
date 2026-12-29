use std::fmt;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::Timestamp;

/// `create` and `open` report spool errors through `OpenError`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// `create` or `replacement` received a `now` of 0, or of 2^43 milliseconds or more.
    NowOutOfRange,
    /// `create` or `replacement` received a path that exists.
    PathExists,
    /// `open` found no directory at the path, or no regular file `spool.db` inside it.
    NoSpoolFile,
    /// The spool's directory or `spool.db` has a group or other mode bit.
    ModeBits,
    /// The file's application id differs from the spool's; `found` is 0 where the file holds none.
    ApplicationId {
        found: i64,
    },
    /// The file's layout number `found` differs from this binary's layout number `known`.
    Layout {
        found: i64,
        known: i64,
    },
    /// `Failed` identifies the step for other engine and filesystem errors, including the engine's "not a
    /// database" error. `code` is the engine's extended result code, the operating system's error number, or 0
    /// where the failure carries neither.
    Failed {
        step: &'static str,
        code: i32,
    },
    /// `replacement` received a `now` less than 2 milliseconds after `earlier`, the creation time of the spool
    /// whose handle made the call.
    NowNotLater {
        earlier: Timestamp,
    },
    /// The file's `sqlite_schema` rows differ from those that `layout::STEP_1` makes in an in-memory database: a
    /// table, an index, a trigger or a view is missing, changed or added.
    Schema,
    /// Beyond the log's admitted frames, a failing frame precedes the end of a later commit.
    CommitsBehindFailingFrame,
    FirstBlockNotAsWritten,
}

impl OpenError {
    pub(crate) fn engine(step: &'static str) -> impl Fn(rusqlite::Error) -> Self {
        move |error| Self::Failed {
            step,
            code: code(&error),
        }
    }

    pub(crate) fn io(step: &'static str) -> impl Fn(std::io::Error) -> Self {
        move |error| Self::Failed {
            step,
            code: error.raw_os_error().unwrap_or(0),
        }
    }
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NowOutOfRange => {
                f.write_str("the creation time is 0 or at least 2^43 milliseconds")
            }
            Self::PathExists => f.write_str("the spool path already exists"),
            Self::NoSpoolFile => f.write_str("the path holds no spool file"),
            Self::ModeBits => {
                f.write_str("the spool directory or the spool file has a group or other mode bit")
            }
            Self::ApplicationId { found } => write!(
                f,
                "the spool file's application id {:#x} differs from the spool's",
                found & 0xffff_ffff
            ),
            Self::Layout { found, known } => write!(
                f,
                "the spool file's layout {found} differs from this binary's layout {known}"
            ),
            Self::Failed { step, code } => write!(f, "{step} failed with code {code}"),
            Self::NowNotLater { earlier } => write!(
                f,
                "the creation time is less than 2 milliseconds after the earlier spool's creation time of {} milliseconds",
                earlier.as_millis()
            ),
            Self::Schema => f.write_str("the spool file's schema differs from the layout's"),
            Self::CommitsBehindFailingFrame => f.write_str(
                "whole commits stand in the spool's log behind a frame that fails; copy the data directory aside with the service stopped and run no word on this root",
            ),
            Self::FirstBlockNotAsWritten => f.write_str(
                "the first block of the spool's log does not stand as it was written; copy the data directory aside with the service stopped and run no word on this root",
            ),
        }
    }
}

impl std::error::Error for OpenError {}

/// The engine's extended result code, or 0 for an error the wrapper raised.
pub(crate) fn code(error: &rusqlite::Error) -> i32 {
    match error {
        rusqlite::Error::SqliteFailure(failure, _)
        | rusqlite::Error::SqlInputError { error: failure, .. } => failure.extended_code,
        _ => 0,
    }
}

/// A lock that another connection holds past the busy timeout: the engine's primary code 5.
pub(crate) fn busy(error: &rusqlite::Error) -> bool {
    code(error) & 0xff == 5
}

pub(crate) fn port(kind: PortErrorKind, step: &str, code: i32) -> PortError {
    PortError::new(kind, &format!("{step} failed with code {code}"))
}
