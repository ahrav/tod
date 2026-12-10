use std::fmt;

/// The class of an engine error, from the engine's primary result code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    /// The engine reported a busy or locked store (primary codes 5 and 6).
    Busy,
    /// The engine reported a full disk or store (primary code 13).
    Full,
    /// The engine reported a disk I/O error (primary code 10), or a filesystem call failed.
    Io,
    /// The engine read the file as damaged or as no database (primary codes 11 and 26).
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
    /// The store directory holds no regular file under the store file's name.
    NotRegularFile,
    /// The store directory or the store file has a group or other mode bit.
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
    /// `from_connection` received a connection inside a transaction.
    InTransaction,
    /// Any other engine or filesystem error, at a named step.
    Failed {
        step: &'static str,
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
            class: ErrorClass::Io,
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
            Self::NotRegularFile => f.write_str("the store directory holds no regular store file"),
            Self::ModeBits => {
                f.write_str("the store directory or file has a group or other mode bit")
            }
            Self::Damaged { code } => write!(
                f,
                "the store file is damaged or is no database (extended code {code})"
            ),
            Self::ApplicationId { found } => write!(
                f,
                "the store file's application id {found:#x} is absent or another application's"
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
            Self::InTransaction => f.write_str("the connection is inside a transaction"),
            Self::Failed { step, class, code } => {
                write!(f, "{step} failed: {class} error, code {code}")
            }
        }
    }
}

impl std::error::Error for OpenError {}

/// The engine's extended result code, or 0 for an error the wrapper raised.
pub(crate) fn extended_code(error: &rusqlite::Error) -> i32 {
    match error {
        rusqlite::Error::SqliteFailure(failure, _) => failure.extended_code,
        _ => 0,
    }
}
