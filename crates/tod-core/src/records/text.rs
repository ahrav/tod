//! The kind labels, the bounded text types and the delivery id.

use std::fmt;

/// Why a text was refused as a label or a bounded text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextError {
    /// The text is empty.
    Empty,
    /// The text is longer, in bytes, than its type's `MAX_LEN`.
    TooLong,
    /// A label holds a byte other than a lowercase ASCII letter, a digit, `_`, `-` or `.`.
    BadLabelByte,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "the text is empty",
            Self::TooLong => "the text is longer than its bound",
            Self::BadLabelByte => "a label holds a byte outside a-z, 0-9, '_', '-' and '.'",
        })
    }
}

impl std::error::Error for TextError {}

/// The longest kind label, in bytes.
const LABEL_MAX_LEN: usize = 64;

fn check_bound(text: &str, max: usize) -> Result<(), TextError> {
    if text.is_empty() {
        Err(TextError::Empty)
    } else if text.len() > max {
        Err(TextError::TooLong)
    } else {
        Ok(())
    }
}

fn check_label(text: &str) -> Result<(), TextError> {
    check_bound(text, LABEL_MAX_LEN)?;
    let allowed =
        |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.');
    if text.bytes().all(allowed) {
        Ok(())
    } else {
        Err(TextError::BadLabelByte)
    }
}

/// Defines the kind labels: open sets of values, each a short lowercase name.
macro_rules! kind_label {
    ($($(#[$doc:meta])* $name:ident;)+) => {$(
        $(#[$doc])*
        ///
        /// An open label: 1 to `MAX_LEN` bytes, each a lowercase ASCII letter, a digit, `_`, `-` or `.`.
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// The longest label, in bytes.
            pub const MAX_LEN: usize = LABEL_MAX_LEN;

            /// The label `text`, or the reason it is refused.
            pub fn new(text: &str) -> Result<Self, TextError> {
                check_label(text).map(|()| Self(text.to_owned()))
            }

            /// The label's text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    )+};
}

kind_label! {
    /// The kind of an inbox event.
    EventKind;
    /// The kind of a trace entry.
    TraceKind;
    /// The kind of a subject, such as `finding`.
    SubjectKind;
    /// The kind of a link between two subjects.
    LinkKind;
    /// The kind of an effect on a destination.
    EffectKind;
}

/// Defines the bounded text types: opaque text of 1 to `MAX_LEN` bytes, compared byte for byte.
macro_rules! bounded_text {
    ($($(#[$doc:meta])* $name:ident, at most $max:literal bytes;)+) => {$(
        $(#[$doc])*
        ///
        #[doc = concat!("Opaque text of 1 to ", stringify!($max), " bytes, compared byte for byte.")]
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// The longest text, in bytes.
            pub const MAX_LEN: usize = $max;

            /// The text `text`, or the reason it is refused.
            pub fn new(text: &str) -> Result<Self, TextError> {
                check_bound(text, Self::MAX_LEN).map(|()| Self(text.to_owned()))
            }

            /// The text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    )+};
}

bounded_text! {
    /// The name of an intake source.
    SourceId, at most 256 bytes;
    /// A source's own key for one delivery.
    DeliveryKey, at most 256 bytes;
    /// The name of a destination that effects are published to.
    DestinationId, at most 256 bytes;
    /// The version of the model a run used.
    ModelVersion, at most 256 bytes;
    /// The version of the instructions a run followed.
    InstructionVersion, at most 256 bytes;
    /// The id of a commit that a link was checked against.
    CommitId, at most 256 bytes;
    /// Another name of a subject.
    Alias, at most 256 bytes;
    /// The destination's own reference for a write it accepted.
    Receipt, at most 1024 bytes;
    /// Where bytes held outside the blob store can be fetched again.
    Locator, at most 2048 bytes;
    /// What a claim states.
    Statement, at most 4096 bytes;
}

/// One delivery of a source: the source and the source's own key for the delivery.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeliveryId {
    source: SourceId,
    key: DeliveryKey,
}

impl DeliveryId {
    /// The delivery `key` of the source `source`.
    #[must_use]
    pub const fn new(source: SourceId, key: DeliveryKey) -> Self {
        Self { source, key }
    }

    /// The source.
    #[must_use]
    pub const fn source(&self) -> &SourceId {
        &self.source
    }

    /// The source's key for the delivery.
    #[must_use]
    pub const fn key(&self) -> &DeliveryKey {
        &self.key
    }
}

#[cfg(test)]
mod tests {
    use super::{EventKind, Statement, TextError};

    #[test]
    fn label_refuses_empty_long_and_uppercase() {
        assert_eq!(EventKind::new(""), Err(TextError::Empty));
        assert_eq!(
            EventKind::new(&"a".repeat(EventKind::MAX_LEN + 1)),
            Err(TextError::TooLong)
        );
        assert_eq!(EventKind::new("Completion"), Err(TextError::BadLabelByte));
        assert_eq!(EventKind::new("two words"), Err(TextError::BadLabelByte));
        let longest = "a".repeat(EventKind::MAX_LEN);
        assert_eq!(
            EventKind::new(&longest).map(|k| k.as_str().len()),
            Ok(EventKind::MAX_LEN)
        );
        assert!(EventKind::new("ci.build_failed-2").is_ok());
    }

    #[test]
    fn text_refuses_text_over_its_bound() {
        assert_eq!(
            Statement::new(&"x".repeat(Statement::MAX_LEN + 1)),
            Err(TextError::TooLong)
        );
        assert_eq!(Statement::new(""), Err(TextError::Empty));
        let longest = "\u{e9}".repeat(Statement::MAX_LEN / 2);
        assert_eq!(
            Statement::new(&longest).map(|s| s.as_str().len()),
            Ok(Statement::MAX_LEN)
        );
        let over = "\u{e9}".repeat(Statement::MAX_LEN / 2 + 1);
        assert_eq!(Statement::new(&over), Err(TextError::TooLong));
        assert_ne!(Statement::new("Caf\u{e9}"), Statement::new("Cafe\u{301}"));
    }
}
