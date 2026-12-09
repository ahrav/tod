//! The error value that every port method returns, apart from the record store's commit.

use std::fmt;

/// The kind of a port's failure.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortErrorKind {
    /// The port could not be reached; the call changed nothing.
    Unavailable,
    /// The port refused the call definitely.
    Refused,
    /// The call may or may not have taken effect.
    OutcomeUnknown,
}

/// A port's failure: its kind and a detail for a person to read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PortError {
    kind: PortErrorKind,
    detail: String,
}

impl PortError {
    /// The longest detail kept, in bytes.
    pub const MAX_DETAIL_LEN: usize = 1024;

    /// A failure of kind `kind`. A detail longer than `MAX_DETAIL_LEN` bytes is cut at the last character
    /// boundary within the bound, so every stored detail is bounded.
    #[must_use]
    pub fn new(kind: PortErrorKind, detail: &str) -> Self {
        let end = detail.floor_char_boundary(Self::MAX_DETAIL_LEN);
        Self {
            kind,
            detail: detail[..end].to_owned(),
        }
    }

    /// The kind of the failure.
    #[must_use]
    pub const fn kind(&self) -> PortErrorKind {
        self.kind
    }

    /// The detail.
    #[must_use]
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl fmt::Display for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.detail)
    }
}

impl std::error::Error for PortError {}

#[cfg(test)]
mod tests {
    use super::{PortError, PortErrorKind};

    #[test]
    fn detail_is_kept_within_its_bound() {
        let error = PortError::new(PortErrorKind::Refused, "no such item");
        assert_eq!(
            (error.kind(), error.detail()),
            (PortErrorKind::Refused, "no such item")
        );
        assert_eq!(error.to_string(), "Refused: no such item");
        let long = format!("a{}", "\u{e9}".repeat(PortError::MAX_DETAIL_LEN));
        let cut = PortError::new(PortErrorKind::Unavailable, &long);
        assert_eq!(cut.detail().len(), PortError::MAX_DETAIL_LEN - 1);
        assert!(long.starts_with(cut.detail()));
        let whole = "a".repeat(PortError::MAX_DETAIL_LEN);
        assert_eq!(
            PortError::new(PortErrorKind::Refused, &whole).detail(),
            whole
        );
    }
}
