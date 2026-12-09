//! The error value that every fallible port method returns, apart from the record store's commit, which
//! returns its `CommitError`.

use std::fmt::{self, Write};

/// The kind of a port's failure.
///
/// The set is open, so the core can add a kind without breaking a match in another crate. A caller outside
/// this crate must treat a kind it does not know as `OutcomeUnknown` on a call that writes, and as a failed
/// read on a read.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortErrorKind {
    /// The call took no effect: the port was not reached, or it declined the call on a condition that can
    /// pass, such as a rate limit.
    Unavailable,
    /// The port rejected the call definitively, and the call took no effect.
    Refused,
    /// The call may or may not have taken effect: its response was lost, its request was dropped, or its
    /// response failed validation.
    OutcomeUnknown,
}

impl fmt::Display for PortErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "unavailable",
            Self::Refused => "refused",
            Self::OutcomeUnknown => "outcome unknown",
        })
    }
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
    const CUT_MARK: &str = "\u{2026}";

    /// `new` preserves details up to `MAX_DETAIL_LEN` bytes. For a longer detail it keeps the longest UTF-8
    /// prefix that leaves room for the mark `\u{2026}` within the byte limit and appends the mark.
    #[must_use]
    pub fn new(kind: PortErrorKind, detail: &str) -> Self {
        let detail = if detail.len() <= Self::MAX_DETAIL_LEN {
            detail.to_owned()
        } else {
            let end = detail.floor_char_boundary(Self::MAX_DETAIL_LEN - Self::CUT_MARK.len());
            [&detail[..end], Self::CUT_MARK].concat()
        };
        Self { kind, detail }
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

/// `Display` writes the kind. For a nonempty detail, it appends `": "` followed by the detail, with the
/// detail's control characters escaped, carriage returns and line feeds among them.
impl fmt::Display for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.kind)?;
        if !self.detail.is_empty() {
            f.write_str(": ")?;
            for c in self.detail.chars() {
                if c.is_control() {
                    write!(f, "{}", c.escape_default())?;
                } else {
                    f.write_char(c)?;
                }
            }
        }
        Ok(())
    }
}

impl std::error::Error for PortError {}

#[cfg(test)]
mod tests {
    use super::{PortError, PortErrorKind};

    const KINDS: [(PortErrorKind, &str); 3] = [
        (PortErrorKind::Unavailable, "unavailable"),
        (PortErrorKind::Refused, "refused"),
        (PortErrorKind::OutcomeUnknown, "outcome unknown"),
    ];

    #[test]
    fn every_kind_is_kept_and_written() {
        for (kind, text) in KINDS {
            let error = PortError::new(kind, "write not permitted");
            assert_eq!(
                (error.kind(), error.detail()),
                (kind, "write not permitted")
            );
            assert_eq!(error.to_string(), format!("{text}: write not permitted"));
            assert_eq!(PortError::new(kind, "").to_string(), text);
        }
    }

    #[test]
    fn display_escapes_control_characters() {
        let error = PortError::new(PortErrorKind::Refused, "it's \"no\"\r\n\u{1b}[2J");
        assert_eq!(error.detail(), "it's \"no\"\r\n\u{1b}[2J");
        assert_eq!(error.to_string(), "refused: it's \"no\"\\r\\n\\u{1b}[2J");
    }

    #[test]
    fn detail_is_kept_within_its_bound() {
        let max = PortError::MAX_DETAIL_LEN;
        let whole = "a".repeat(max);
        assert_eq!(
            PortError::new(PortErrorKind::Refused, &whole).detail(),
            whole
        );
        for (kind, _) in KINDS {
            let cut = PortError::new(kind, &format!("{whole}b"));
            assert_eq!(cut.kind(), kind);
            assert_eq!(cut.detail(), format!("{}\u{2026}", "a".repeat(max - 3)));
        }
        // After `ab`, each UTF-8 character starts at an even byte offset.
        let long = format!("ab{}", "\u{e9}".repeat(max));
        let cut = PortError::new(PortErrorKind::Unavailable, &long);
        assert_eq!(cut.detail().len(), max - 1);
        assert!(cut.detail().ends_with('\u{2026}'));
        assert!(long.starts_with(cut.detail().trim_end_matches('\u{2026}')));
    }
}
