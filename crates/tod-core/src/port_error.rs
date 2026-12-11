//! The error value that every fallible port method returns, apart from the record store's commit, which
//! returns its `CommitError`.

use std::fmt;

#[derive(serde::Serialize, serde::Deserialize)]
/// The kind of a port's failure, by what the adapter knows of the call's effect.
///
/// The set is open, so the core can add a kind without breaking a match in another crate. A caller outside
/// this crate that acts on a failed call must treat a kind it does not know as `OutcomeUnknown` on a call that
/// writes, and as a failed read on a read. The stored form holds a kind as its variant's number in declaration
/// order, and a stored number past the last variant is refused at decode; `docs/DECISIONS.md` records the rule
/// under "Stored form".
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortErrorKind {
    /// The adapter knows the call took no effect: the port was not reached, or it declined the call on a
    /// condition that can pass, such as a rate limit.
    Unavailable,
    /// The adapter knows the call took no effect: the port rejected it definitively.
    Refused,
    /// The request may have left and no valid answer came back: a lost response, a dropped request, a timeout
    /// or reset after sending, or a response that fails validation. On a read it is a failed read.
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

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(try_from = "stored::PortError")]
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
    /// prefix that leaves room for the mark `\u{2026}` within the byte limit and appends the mark. A complete
    /// detail can also end with that character.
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

    /// The detail as `new` kept it, unescaped.
    #[must_use]
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

/// Why a stored `PortError` was refused: its detail is longer than `PortError::MAX_DETAIL_LEN` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetailTooLong;

impl fmt::Display for DetailTooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the detail is longer than its bound")
    }
}

impl std::error::Error for DetailTooLong {}

/// The checked conversion, the public form of the one a decode runs. It keeps a detail of up to `MAX_DETAIL_LEN`
/// bytes as it is and refuses a longer one with `DetailTooLong`, where `new` cuts it, so a stored detail is read
/// back whole or not at all.
impl TryFrom<(PortErrorKind, String)> for PortError {
    type Error = DetailTooLong;

    fn try_from((kind, detail): (PortErrorKind, String)) -> Result<Self, Self::Error> {
        if detail.len() <= Self::MAX_DETAIL_LEN {
            Ok(Self { kind, detail })
        } else {
            Err(DetailTooLong)
        }
    }
}

impl TryFrom<stored::PortError> for PortError {
    type Error = DetailTooLong;

    fn try_from(stored: stored::PortError) -> Result<Self, Self::Error> {
        Self::try_from((stored.kind, stored.detail))
    }
}

/// The input a decode reads a `PortError` from: a struct of the same name, fields and field order as the one
/// `PortError`'s `Serialize` writes, so both directions take one shape before the detail's bound is checked.
mod stored {
    #[derive(serde::Deserialize)]
    pub struct PortError {
        pub kind: super::PortErrorKind,
        pub detail: String,
    }
}

fn escaped(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\\' | '\u{2028}'
                | '\u{2029}'
                | '\u{061c}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
        )
}

/// `Display` uses `char::escape_default` for control characters, backslashes, Unicode line and paragraph
/// separators, and bidirectional formatting characters in the detail.
impl fmt::Display for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.kind)?;
        if self.detail.is_empty() {
            return Ok(());
        }
        f.write_str(": ")?;
        let mut start = 0;
        for (at, c) in self.detail.char_indices().filter(|&(_, c)| escaped(c)) {
            f.write_str(&self.detail[start..at])?;
            write!(f, "{}", c.escape_default())?;
            start = at + c.len_utf8();
        }
        f.write_str(&self.detail[start..])
    }
}

impl std::error::Error for PortError {}

#[cfg(test)]
mod tests {
    use super::{PortError, PortErrorKind};

    /// The bound recorded in docs/DECISIONS.md.
    const BOUND: usize = 1024;

    const KINDS: [(PortErrorKind, &str); 3] = [
        (PortErrorKind::Unavailable, "unavailable"),
        (PortErrorKind::Refused, "refused"),
        (PortErrorKind::OutcomeUnknown, "outcome unknown"),
    ];

    #[test]
    fn every_kind_is_kept_and_written() {
        for (kind, text) in KINDS {
            let error = PortError::new(kind, " write not permitted ");
            assert_eq!(
                (error.kind(), error.detail()),
                (kind, " write not permitted ")
            );
            assert_eq!(error.to_string(), format!("{text}:  write not permitted "));
            assert_eq!(PortError::new(kind, "").to_string(), text);
        }
    }

    #[test]
    fn display_escapes_control_and_layout_characters() {
        let raw =
            "it's \"no\"\r\n\u{1b}[2J\t\u{7f}\u{85}\u{9b} \\n \u{2028}\u{202e} caf\u{e9}\u{2026}";
        let error = PortError::new(PortErrorKind::Refused, raw);
        assert_eq!(error.detail(), raw);
        assert_eq!(
            error.to_string(),
            "refused: it's \"no\"\\r\\n\\u{1b}[2J\\t\\u{7f}\\u{85}\\u{9b} \\\\n \\u{2028}\\u{202e} caf\u{e9}\u{2026}"
        );
        let layout = [
            ('\u{2028}', '\u{2028}'),
            ('\u{2029}', '\u{2029}'),
            ('\u{061c}', '\u{061c}'),
            ('\u{200e}', '\u{200e}'),
            ('\u{200f}', '\u{200f}'),
            ('\u{202a}', '\u{202e}'),
            ('\u{2066}', '\u{2069}'),
        ];
        for (first, last) in layout {
            for c in first..=last {
                assert_eq!(
                    PortError::new(PortErrorKind::Refused, &format!("a{c}b")).to_string(),
                    format!("refused: a{}b", c.escape_default()),
                    "{c:?} of the range {first:?} to {last:?} is escaped"
                );
            }
        }
        for kept in [
            '\u{2027}', '\u{202f}', '\u{2065}', '\u{206a}', '\u{061b}', '\u{061d}', '\u{200d}',
            '\u{2010}',
        ] {
            assert_eq!(
                PortError::new(PortErrorKind::Refused, &format!("a{kept}b")).to_string(),
                format!("refused: a{kept}b"),
                "{kept:?} beside an escaped character or range is written as it is"
            );
        }
        let line_feed = PortError::new(PortErrorKind::Refused, "a\nb").to_string();
        assert_ne!(
            line_feed,
            PortError::new(PortErrorKind::Refused, "a\\nb").to_string()
        );
    }

    #[test]
    fn detail_is_kept_within_its_bound() {
        assert_eq!(PortError::MAX_DETAIL_LEN, BOUND);
        for whole in [
            "a".repeat(BOUND),
            "\u{e9}".repeat(BOUND / 2),
            format!("{}\u{2026}", "a".repeat(BOUND - 3)),
        ] {
            assert_eq!(
                PortError::new(PortErrorKind::Refused, &whole).detail(),
                whole
            );
        }
        for (kind, _) in KINDS {
            let cut = PortError::new(kind, &format!("{}b", "a".repeat(BOUND)));
            assert_eq!(cut.kind(), kind);
            assert_eq!(cut.detail(), format!("{}\u{2026}", "a".repeat(BOUND - 3)));
        }
        // 1,025 bytes in 1,022 characters; the kept prefix stops before the four-byte character.
        let multibyte = format!("{}\u{1f600}yyy", "x".repeat(BOUND - 6));
        assert_eq!(
            (multibyte.len(), multibyte.chars().count()),
            (BOUND + 1, BOUND - 2)
        );
        let cut = PortError::new(PortErrorKind::Unavailable, &multibyte);
        assert_eq!(cut.detail(), format!("{}\u{2026}", "x".repeat(BOUND - 6)));
        // The 1,021-byte budget ends one byte into `\u{e9}`, two bytes into `\u{20ac}`, or right after `\u{e9}`.
        for (head, c, tail, kept) in [
            (BOUND - 4, "\u{e9}", "yyy", "x".repeat(BOUND - 4)),
            (BOUND - 5, "\u{20ac}", "yyy", "x".repeat(BOUND - 5)),
            (
                BOUND - 5,
                "\u{e9}",
                "yyyy",
                format!("{}\u{e9}", "x".repeat(BOUND - 5)),
            ),
        ] {
            let input = format!("{}{c}{tail}", "x".repeat(head));
            assert_eq!(input.len(), BOUND + 1);
            let cut = PortError::new(PortErrorKind::Refused, &input);
            assert_eq!(cut.detail(), format!("{kept}\u{2026}"));
        }
        // After the two-byte `ab` prefix, the 1,021-byte budget ends one byte into the 510th `\u{e9}`.
        let long = format!("ab{}", "\u{e9}".repeat(BOUND));
        assert_eq!(long.len(), 2 * BOUND + 2);
        let cut = PortError::new(PortErrorKind::OutcomeUnknown, &long);
        assert_eq!(
            cut.detail(),
            format!("ab{}\u{2026}", "\u{e9}".repeat((BOUND - 6) / 2))
        );
    }
}
