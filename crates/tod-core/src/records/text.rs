//! The labels, the bounded text types, a scope's aliases and purpose, the text of an id and the delivery id.

use std::collections::BTreeSet;
use std::fmt;

use super::ScopeId;

/// Why label, bounded-text or purpose validation failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextError {
    /// The text is empty.
    Empty,
    /// The text is longer, in bytes, than its type's `MAX_LEN`.
    TooLong,
    /// A label holds a byte other than a lowercase ASCII letter, a digit, `_`, `-` or `.`.
    BadLabelByte,
    /// A purpose holds a character of the hidden set that [`Purpose`] refuses.
    HiddenPurposeChar,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "the text is empty",
            Self::TooLong => "the text is longer than its bound",
            Self::BadLabelByte => "a label holds a byte outside a-z, 0-9, '_', '-' and '.'",
            Self::HiddenPurposeChar => "a purpose holds a hidden character",
        })
    }
}

impl std::error::Error for TextError {}

/// The longest label, in bytes.
const LABEL_MAX_LEN: usize = 64;

pub(crate) fn check_bound(text: &str, max: usize) -> Result<(), TextError> {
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

/// Defines the labels: open sets of values, each a short lowercase name.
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
    /// The name of a scope. [`Scope::new`](super::Scope::new) gives a scope the default name [`ScopeName::of`]
    /// its id.
    ScopeName;
    ComponentName;
    ComponentVersion;
    FaultCode;
    ConnectionId;
    ConnectorName;
    ConnectorVersion;
    CredentialRef;
}

/// A minted id encodes the 16 bytes from [`ScopeId::to_bytes`] as 32 lowercase hexadecimal digits, most
/// significant first, retaining leading zeros.
///
/// ```
/// use tod_core::records::id_text;
///
/// let mut bytes = [0; 16];
/// bytes[15] = 0x1f;
/// assert_eq!(id_text(bytes), "0000000000000000000000000000001f");
/// ```
#[must_use]
pub fn id_text(bytes: [u8; 16]) -> String {
    format!("{:032x}", u128::from_be_bytes(bytes))
}

impl ScopeName {
    /// The default name of the scope `id`: the [`id_text`] of its bytes. Its 32 digits of `0` to `9` and `a` to
    /// `f` are always a valid label.
    #[must_use]
    pub fn of(id: ScopeId) -> Self {
        Self(id_text(id.to_bytes()))
    }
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

pub(crate) use bounded_text;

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
    /// Another name of a subject or of a scope.
    Alias, at most 256 bytes;
    /// The destination's own reference for a write it accepted.
    Receipt, at most 1024 bytes;
    /// Where bytes held outside the blob store can be fetched again.
    Locator, at most 2048 bytes;
    /// What a claim states.
    Statement, at most 4096 bytes;
}

/// Why an [`AliasSet`] was refused: more than [`AliasSet::MAX_MEMBERS`] distinct aliases remain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AliasSetError;

impl fmt::Display for AliasSetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the set holds more distinct aliases than its bound")
    }
}

impl std::error::Error for AliasSetError {}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(try_from = "Vec<Alias>")]
/// The other names of a scope: at most [`AliasSet::MAX_MEMBERS`] distinct aliases, each held once.
///
/// Its members stand in ascending byte order of their texts, and its stored form is a count and each alias as a
/// text in that order. A decode refuses a stored list of more distinct members than the bound, and the stored
/// form refuses a list out of order or with a repeat as not canonical, as it refuses an [`Authority`]'s sets.
///
/// [`Authority`]: super::Authority
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AliasSet(BTreeSet<Alias>);

impl AliasSet {
    /// The most distinct aliases a set holds.
    pub const MAX_MEMBERS: usize = 16;

    /// The set that holds no alias.
    #[must_use]
    pub const fn empty() -> Self {
        Self(BTreeSet::new())
    }

    /// The set of `aliases`, taken in any order, with one of equal aliases kept, or `AliasSetError` where more
    /// than `MAX_MEMBERS` distinct aliases remain. It stops reading `aliases` at the first alias past the bound.
    ///
    /// ```
    /// use tod_core::records::{Alias, AliasSet, AliasSetError};
    ///
    /// let alias = |i: usize| Alias::new(&format!("alias {i:02}")).unwrap();
    /// assert!(AliasSet::new((0..16).map(alias)).is_ok());
    /// assert_eq!(AliasSet::new((0..17).map(alias)), Err(AliasSetError));
    /// ```
    pub fn new(aliases: impl IntoIterator<Item = Alias>) -> Result<Self, AliasSetError> {
        let mut set = BTreeSet::new();
        for alias in aliases {
            set.insert(alias);
            if set.len() > Self::MAX_MEMBERS {
                return Err(AliasSetError);
            }
        }
        Ok(Self(set))
    }

    /// The members, in ascending byte order of their texts.
    pub fn iter(&self) -> impl Iterator<Item = &Alias> {
        self.0.iter()
    }
}

impl TryFrom<Vec<Alias>> for AliasSet {
    type Error = AliasSetError;

    fn try_from(aliases: Vec<Alias>) -> Result<Self, AliasSetError> {
        Self::new(aliases)
    }
}

/// `true` exactly for a character of the hidden set: every control character (U+0000 to U+001F and U+007F to
/// U+009F); U+2028 and U+2029; every code point of the Default_Ignorable_Code_Point property of Unicode 18.0.0;
/// and U+FFF9 to U+FFFB. Line feed and tab are in the set. Adjacent ranges stand as one: U+2028 to U+202E holds
/// the two separators and the bidirectional controls U+202A to U+202E, and U+FFF0 to U+FFFB holds U+FFF0 to
/// U+FFF8 and the interlinear annotation characters U+FFF9 to U+FFFB.
///
/// Level 1 `Scope` decoding uses this set to validate each stored [`Purpose`]. Adding a character to the set
/// causes level 1 decoding to return `InvalidValue` for any stored purpose containing that character.
pub(crate) const fn is_hidden(c: char) -> bool {
    matches!(
        c,
        '\u{0}'..='\u{1f}'
            | '\u{7f}'..='\u{9f}'
            | '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff0}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}'
    )
}

fn check_purpose(text: &str) -> Result<(), TextError> {
    check_bound(text, Purpose::MAX_LEN)?;
    if text.chars().any(is_hidden) {
        Err(TextError::HiddenPurposeChar)
    } else {
        Ok(())
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String")]
/// A scope's purpose in one line of 1 to 256 bytes, compared byte for byte. Validation rejects each character of
/// the hidden set: a control character (U+0000 to U+001F and U+007F to U+009F, line feed and tab among them),
/// U+2028, U+2029, a code point with the Unicode `Default_Ignorable_Code_Point` property (joiners, variation
/// selectors, bidirectional controls and tag characters among them), and U+FFF9 to U+FFFB. A scope with no
/// purpose holds `None`.
///
/// `new` and the decode's conversion judge the text empty first, then its length in bytes against `MAX_LEN`,
/// then each character, and keep every other character as given: letters of every script, combining marks and
/// a space at either end.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Purpose(String);

impl Purpose {
    /// The longest purpose, in bytes.
    pub const MAX_LEN: usize = 256;

    /// The purpose `text`, or the reason it is refused.
    pub fn new(text: &str) -> Result<Self, TextError> {
        check_purpose(text).map(|()| Self(text.to_owned()))
    }

    /// The purpose's text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Purpose {
    type Error = TextError;

    fn try_from(text: String) -> Result<Self, TextError> {
        check_purpose(&text).map(|()| Self(text))
    }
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
pub(super) mod tests {
    use super::ScopeId;
    use super::{
        Alias, AliasSet, AliasSetError, CommitId, ComponentName, ComponentVersion, ConnectionId,
        ConnectorName, ConnectorVersion, CredentialRef, DeliveryId, DeliveryKey, DestinationId,
        EffectKind, EventKind, FaultCode, InstructionVersion, LinkKind, Locator, ModelVersion,
        Purpose, Receipt, ScopeName, SourceId, Statement, SubjectKind, TextError, TraceKind,
        id_text, is_hidden,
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
        // The bounds of docs/decisions/, written out here so a changed bound fails.
        macro_rules! holds {
            ($($name:ident = $max:literal),+) => {$(
                let row = stringify!($name);
                assert_eq!($name::MAX_LEN, $max, "{row}");
                let longest = "x".repeat($max);
                let kept = $name::new(&longest).map(|t| t.as_str().to_owned());
                assert_eq!(kept, Ok(longest), "{row}");
                assert_eq!($name::new(&"x".repeat($max + 1)), Err(TextError::TooLong), "{row}");
            )+};
        }
        holds!(
            EventKind = 64,
            TraceKind = 64,
            SubjectKind = 64,
            LinkKind = 64,
            EffectKind = 64,
            ScopeName = 64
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
        holds!(Locator = 2048, Statement = 4096, Purpose = 256);
        holds!(
            ComponentName = 64,
            ComponentVersion = 64,
            FaultCode = 64,
            ConnectionId = 64
        );
        holds!(
            ConnectorName = 64,
            ConnectorVersion = 64,
            CredentialRef = 64
        );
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
        assert_eq!(
            TextError::HiddenPurposeChar.to_string(),
            "a purpose holds a hidden character"
        );
    }

    #[test]
    fn a_scope_s_default_name_is_the_text_of_its_id() {
        let counting: [u8; 16] = core::array::from_fn(|i| i as u8 + 1);
        let mut last = [0; 16];
        last[15] = 1;
        for (bytes, expected) in [
            (counting, "0102030405060708090a0b0c0d0e0f10"),
            ([0; 16], "00000000000000000000000000000000"),
            (last, "00000000000000000000000000000001"),
            ([0xff; 16], "ffffffffffffffffffffffffffffffff"),
        ] {
            assert_eq!(id_text(bytes), expected);
            let name = ScopeName::of(ScopeId::from_bytes(bytes));
            assert_eq!(name.as_str(), expected);
            assert_eq!(ScopeName::new(expected), Ok(name), "{expected}");
        }
    }

    #[test]
    fn a_scope_name_refuses_what_a_label_refuses() {
        for (refused, reason) in [
            ("", TextError::Empty),
            ("Tod", TextError::BadLabelByte),
            ("two words", TextError::BadLabelByte),
            ("caf\u{e9}", TextError::BadLabelByte),
        ] {
            for (conversion, read) in [
                ("new", ScopeName::new(refused)),
                ("try_from", ScopeName::try_from(refused.to_owned())),
            ] {
                assert_eq!(read, Err(reason), "{conversion} {refused:?}");
            }
        }
    }

    #[test]
    fn an_alias_set_keeps_each_alias_once_in_byte_order_up_to_its_bound() {
        let alias = |text: &str| Alias::new(text).unwrap();
        let shuffled = AliasSet::new(["nightly", "CI", "build", "CI"].map(alias)).unwrap();
        let sorted = AliasSet::new(["CI", "build", "nightly"].map(alias)).unwrap();
        assert_eq!(shuffled, sorted);
        let members: Vec<&str> = shuffled.iter().map(Alias::as_str).collect();
        assert_eq!(members, ["CI", "build", "nightly"]);
        // `aa` and `b` distinguish text order from length order.
        let by_text = AliasSet::new(["b", "aa"].map(alias)).unwrap();
        let members: Vec<&str> = by_text.iter().map(Alias::as_str).collect();
        assert_eq!(members, ["aa", "b"]);
        // `AliasSet` distinguishes aliases by ASCII case and by leading or trailing spaces.
        let near = AliasSet::new(["ci", "CI ", " CI", "CI"].map(alias)).unwrap();
        let members: Vec<&str> = near.iter().map(Alias::as_str).collect();
        assert_eq!(members, [" CI", "CI", "CI ", "ci"]);
        // The `NONE` initializer makes this test fail to compile if `AliasSet::empty()` loses const-callability.
        const NONE: AliasSet = AliasSet::empty();
        assert_eq!(AliasSet::new([]), Ok(NONE));
        assert_eq!(AliasSet::MAX_MEMBERS, 16);
        let names: Vec<Alias> = (0..17).map(|i| alias(&format!("alias {i:02}"))).collect();
        let sixteen_and_a_repeat = [&names[..16], &names[5..6]].concat();
        assert_eq!(sixteen_and_a_repeat.len(), 17);
        for (conversion, kept) in [
            ("new", AliasSet::new(sixteen_and_a_repeat.clone())),
            ("try_from", AliasSet::try_from(sixteen_and_a_repeat)),
        ] {
            let kept = kept.map(|set| set.iter().cloned().collect::<Vec<Alias>>());
            assert_eq!(kept, Ok(names[..16].to_vec()), "{conversion}");
        }
        assert_eq!(AliasSet::new(names.clone()), Err(AliasSetError));
        assert_eq!(AliasSet::try_from(names.clone()), Err(AliasSetError));
        // `new` counts distinct aliases toward `MAX_MEMBERS` and stops reading at the seventeenth distinct alias.
        let mut read = 0;
        let counted = [&names[..3], &names[2..3], &names[3..], &names[..1]]
            .concat()
            .into_iter()
            .inspect(|_| read += 1);
        assert_eq!(AliasSet::new(counted), Err(AliasSetError));
        assert_eq!(read, AliasSet::MAX_MEMBERS + 2);
        assert_eq!(
            AliasSetError.to_string(),
            "the set holds more distinct aliases than its bound"
        );
    }

    /// The hidden set as decision 4 of the specification lists it, range by range.
    pub(in crate::records) const HIDDEN: [(u32, u32); 21] = [
        (0x0000, 0x001f),
        (0x007f, 0x009f),
        (0x2028, 0x2029),
        (0x00ad, 0x00ad),
        (0x034f, 0x034f),
        (0x061c, 0x061c),
        (0x115f, 0x1160),
        (0x17b4, 0x17b5),
        (0x180b, 0x180f),
        (0x200b, 0x200f),
        (0x202a, 0x202e),
        (0x2060, 0x206f),
        (0x3164, 0x3164),
        (0xfe00, 0xfe0f),
        (0xfeff, 0xfeff),
        (0xffa0, 0xffa0),
        (0xfff0, 0xfff8),
        (0x1bca0, 0x1bca3),
        (0x1d173, 0x1d17a),
        (0xe0000, 0xe0fff),
        (0xfff9, 0xfffb),
    ];

    /// The walk over every `char` holds both ends of each range and the characters just outside them.
    #[test]
    fn the_hidden_set_is_exactly_its_listed_ranges() {
        let mut hidden = 0;
        for c in '\0'..=char::MAX {
            let code = u32::from(c);
            let listed = HIDDEN
                .iter()
                .any(|&(low, high)| (low..=high).contains(&code));
            assert_eq!(is_hidden(c), listed, "U+{code:04X}");
            hidden += usize::from(listed);
        }
        assert_eq!(hidden, 4244);
    }

    #[test]
    fn a_purpose_refuses_a_hidden_character_and_keeps_every_other() {
        let purpose = |text: &str| {
            [
                ("new", Purpose::new(text)),
                ("try_from", Purpose::try_from(text.to_owned())),
            ]
        };
        for refused in [
            "two\nlines",
            "a\tb",
            "csi\u{9b}",
            "joined\u{200d}",
            "selected\u{fe0f}",
            "\u{202e}",
            "isolated\u{2066}",
            "tagged\u{e0001}",
        ] {
            for (conversion, read) in purpose(refused) {
                let refusal = Err(TextError::HiddenPurposeChar);
                assert_eq!(read, refusal, "{conversion} {refused:?}");
            }
        }
        let listed = |code: u32| {
            HIDDEN
                .iter()
                .any(|&(low, high)| (low..=high).contains(&code))
        };
        for &(low, high) in &HIDDEN {
            for (code, hidden) in [
                (low, true),
                (high, true),
                (low.wrapping_sub(1), false),
                (high + 1, false),
            ] {
                let Some(c) = char::from_u32(code) else {
                    continue;
                };
                if !hidden && listed(code) {
                    continue;
                }
                let text = format!("a{c}b");
                for (conversion, read) in purpose(&text) {
                    let expected = if hidden {
                        Err(TextError::HiddenPurposeChar)
                    } else {
                        Ok(text.clone())
                    };
                    let read = read.map(|p| p.as_str().to_owned());
                    assert_eq!(read, expected, "{conversion} U+{code:04X}");
                }
            }
        }
        for kept in [
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd}",
            "e\u{301}",
            " Keep the build green. ",
            "   ",
        ] {
            for (conversion, read) in purpose(kept) {
                let text = read.map(|p| p.as_str().to_owned());
                assert_eq!(text, Ok(kept.to_owned()), "{conversion} {kept:?}");
            }
        }
        for (conversion, read) in purpose("") {
            assert_eq!(read, Err(TextError::Empty), "{conversion}");
        }
        let long_with_a_line_feed = format!("{}\n", "x".repeat(Purpose::MAX_LEN));
        assert_eq!(long_with_a_line_feed.len(), 257);
        for (conversion, read) in purpose(&long_with_a_line_feed) {
            assert_eq!(read, Err(TextError::TooLong), "{conversion}");
        }
        let at_bound = "\u{e9}".repeat(Purpose::MAX_LEN / 2);
        for (conversion, read) in purpose(&at_bound) {
            let len = read.map(|p| p.as_str().len());
            assert_eq!(len, Ok(Purpose::MAX_LEN), "{conversion}");
        }
        for (conversion, read) in purpose(&format!("{at_bound}x")) {
            assert_eq!(read, Err(TextError::TooLong), "{conversion}");
        }
    }

    #[test]
    fn a_purpose_refuses_each_bound_of_the_hidden_ranges() {
        let listed = |code: u32| {
            HIDDEN
                .iter()
                .any(|&(low, high)| (low..=high).contains(&code))
        };
        let mut judged = 0;
        for &(low, high) in &HIDDEN {
            let sides = [
                low.checked_sub(1),
                Some(low),
                Some(high),
                high.checked_add(1),
            ];
            for code in sides.into_iter().flatten() {
                let c = char::from_u32(code).expect("each bound and neighbour is a scalar value");
                let text = format!("a{c}b");
                let want = if listed(code) {
                    Err(TextError::HiddenPurposeChar)
                } else {
                    Ok(text.clone())
                };
                for (conversion, read) in [
                    ("new", Purpose::new(&text)),
                    ("try_from", Purpose::try_from(text.clone())),
                ] {
                    let read = read.map(|p| p.as_str().to_owned());
                    assert_eq!(read, want, "{conversion} U+{code:04X}");
                }
                judged += 1;
            }
        }
        assert_eq!(
            judged,
            HIDDEN.len() * 4 - 1,
            "U+0000 alone has no scalar below it"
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
