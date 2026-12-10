//! The kind labels, the bounded text types and the delivery id.

use std::fmt;

/// Why a text was refused as a label or a bounded text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextError {
    /// The text is empty.
    Empty,
    /// The text is longer, in bytes, than its bound: its type's `MAX_LEN`, or `PortError::MAX_DETAIL_LEN` for a
    /// stored port error's detail.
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
        #[derive(serde::Serialize, serde::Deserialize)]
        #[serde(try_from = "String")]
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

        impl TryFrom<String> for $name {
            type Error = TextError;

            fn try_from(text: String) -> Result<Self, TextError> {
                check_label(&text).map(|()| Self(text))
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
        #[derive(serde::Serialize, serde::Deserialize)]
        #[serde(try_from = "String")]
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

        impl TryFrom<String> for $name {
            type Error = TextError;

            fn try_from(text: String) -> Result<Self, TextError> {
                check_bound(&text, Self::MAX_LEN).map(|()| Self(text))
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

#[derive(serde::Serialize, serde::Deserialize)]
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
    use super::{
        Alias, CommitId, DeliveryId, DeliveryKey, DestinationId, EffectKind, EventKind,
        InstructionVersion, LinkKind, Locator, ModelVersion, Receipt, SourceId, Statement,
        SubjectKind, TextError, TraceKind,
    };

    #[test]
    fn label_refuses_empty_long_and_uppercase() {
        assert_eq!(EventKind::new(""), Err(TextError::Empty));
        assert_eq!(
            EventKind::new(&"a".repeat(EventKind::MAX_LEN + 1)),
            Err(TextError::TooLong)
        );
        for bad in [
            "Completion",
            "two words",
            "caf\u{e9}",
            "\u{430}bc",
            "a/b",
            "a:b",
            "a\tb",
            " ab",
            "ab ",
        ] {
            assert_eq!(EventKind::new(bad), Err(TextError::BadLabelByte), "{bad:?}");
        }
        assert_eq!(
            EventKind::new("ci.build_failed-2").unwrap().as_str(),
            "ci.build_failed-2"
        );
    }

    #[test]
    fn each_type_holds_its_recorded_bound() {
        // The bounds of docs/DECISIONS.md, written out here so a changed bound fails.
        macro_rules! holds {
            ($($name:ident = $max:literal),+) => {$(
                assert_eq!($name::MAX_LEN, $max);
                let longest = "x".repeat($max);
                assert_eq!($name::new(&longest).unwrap().as_str(), longest);
                assert_eq!($name::new(&"x".repeat($max + 1)), Err(TextError::TooLong));
            )+};
        }
        holds!(
            EventKind = 64,
            TraceKind = 64,
            SubjectKind = 64,
            LinkKind = 64,
            EffectKind = 64
        );
        holds!(
            SourceId = 256,
            DeliveryKey = 256,
            DestinationId = 256,
            ModelVersion = 256
        );
        holds!(
            InstructionVersion = 256,
            CommitId = 256,
            Alias = 256,
            Receipt = 1024
        );
        holds!(Locator = 2048, Statement = 4096);
    }

    #[test]
    fn text_refuses_text_over_its_bound() {
        assert_eq!(Statement::new(""), Err(TextError::Empty));
        let longest = "\u{e9}".repeat(Statement::MAX_LEN / 2);
        assert_eq!(
            Statement::new(&longest).map(|s| s.as_str().len()),
            Ok(Statement::MAX_LEN)
        );
        let over = format!("{longest}x");
        assert_eq!(over.len(), Statement::MAX_LEN + 1);
        assert_eq!(Statement::new(&over), Err(TextError::TooLong));
    }

    #[test]
    fn text_keeps_its_exact_bytes() {
        for given in [" Tracker ", "Caf\u{e9}", "Cafe\u{301}"] {
            assert_eq!(Statement::new(given).unwrap().as_str(), given);
        }
        let composed = Statement::new("Caf\u{e9}").unwrap();
        assert_ne!(composed, Statement::new("Cafe\u{301}").unwrap());
        let tracker = DestinationId::new("tracker").unwrap();
        assert_ne!(tracker, DestinationId::new("Tracker").unwrap());
    }

    #[test]
    fn text_error_names_its_refusal() {
        assert_eq!(TextError::Empty.to_string(), "the text is empty");
        assert_eq!(
            TextError::TooLong.to_string(),
            "the text is longer than its bound"
        );
        assert_eq!(
            TextError::BadLabelByte.to_string(),
            "a label holds a byte outside a-z, 0-9, '_', '-' and '.'"
        );
    }

    #[test]
    fn delivery_id_is_its_source_and_key() {
        let source = |name| SourceId::new(name).unwrap();
        let key = |name| DeliveryKey::new(name).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for (from, named, new) in [
            ("ci", "run-7", true),
            ("ci", "run-7", false),
            ("mail", "run-7", true),
            ("ci", "run-8", true),
        ] {
            let delivery = DeliveryId::new(source(from), key(named));
            assert_eq!(
                (delivery.source().as_str(), delivery.key().as_str()),
                (from, named)
            );
            assert_eq!(seen.insert(delivery), new, "{from} {named}");
        }
        assert_eq!(seen.len(), 3);
        let base = DeliveryId::new(source("ci"), key("run-7"));
        assert_eq!(base, DeliveryId::new(source("ci"), key("run-7")));
        assert_ne!(base, DeliveryId::new(source("mail"), key("run-7")));
        assert_ne!(base, DeliveryId::new(source("ci"), key("run-8")));
    }
}
