//! A stored body starts with the record's `schema_version` as a varint tag, followed by the `postcard` encoding
//! of the record's struct.

use std::fmt;

use postcard::ser_flavors::Flavor;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{
    ClaimId, ConnectionId, CorrelationId, DeliveryId, EventId, Key, LinkId, NoteId, OperationId,
    SchemaVersion, ScopeId, SourceId, SubjectId, TaskId, TraceId,
};
use crate::ports::record_store::{Record, RecordKind};

/// The longest stored body, in bytes. `encode` refuses a record whose body would be longer, and `decode` refuses
/// longer bytes at every tag up to the kind's level after it reads the tag and before it reads any field, so every
/// body `encode` writes is one `decode` reads.
pub const MAX_BODY_LEN: usize = 1 << 20;

const LEVEL_2: SchemaVersion = SchemaVersion::new(2).expect("2 lies above the initial version");
const LEVEL_3: SchemaVersion = SchemaVersion::new(3).expect("3 lies above the initial version");

pub const FORM_LEVEL: SchemaVersion = {
    let mut highest = SchemaVersion::INITIAL;
    let mut at = 0;
    while at < RecordKind::ALL.len() {
        let level = RecordKind::ALL[at].level();
        if level.get() > highest.get() {
            highest = level;
        }
        at += 1;
    }
    highest
};

const _: () = {
    let mut at = 0;
    while at < RecordKind::ALL.len() {
        let kind = RecordKind::ALL[at];
        let level = match kind {
            RecordKind::Event | RecordKind::TraceEntry => 2,
            RecordKind::Spend => 3,
            _ => 1,
        };
        assert!(
            kind.level().get() == level,
            "decode reads a tag below a kind's level through the level 1 copies of Event, TraceEntry and \
             Spend alone, and a raise of any kind takes FORM_LEVEL plus one"
        );
        at += 1;
    }
};

/// The failures of `encode`, `decode` and `Key::from_bytes`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormError {
    /// `decode` reached the end of the bytes inside the tag or inside a field.
    Truncated,
    /// The body's tag is 0; levels start at 1.
    ZeroTag,
    /// The body's tag `stored` exceeds `reader`, the reader's level, for a body read as `kind`.
    NewerThanReader {
        kind: RecordKind,
        stored: u64,
        reader: u64,
    },
    /// `decode` read a whole body of `kind` whose own `schema_version`, `body`, is a valid version other than
    /// its tag, `tag`. A body version of 0 is a value `SchemaVersion` refuses and gives `InvalidValue`.
    TagMismatch {
        kind: RecordKind,
        tag: u64,
        body: u64,
    },
    /// `decode` read a whole body and bytes remain after it.
    TrailingBytes,
    /// The tag's or a field's bytes break the wire format: a varint longer than its type, an option or `bool`
    /// byte above 1, or text outside UTF-8. `decode` also gives it for a `Spend` whose tag is between 1 and
    /// `kind.level()`, in at most `MAX_BODY_LEN` bytes.
    Malformed,
    /// A field holds a value its type refuses: a variant past the enum's last, or a value the type's stored
    /// conversion refuses, such as an empty label, a counter below its initial value, or a `PortError` detail
    /// over its bound.
    InvalidValue,
    /// The body decodes to a value whose own encoding under the body's tag differs from these bytes, such as a set
    /// out of order or a varint with a needless byte, or its tag above the reader's level carries a needless byte.
    NotCanonical,
    /// `encode` refuses a record of `kind` whose `schema_version`, `version`, differs from `kind.level()`.
    NotCurrent { kind: RecordKind, version: u64 },
    /// The `RecordKind` identifies the key format `Key::from_bytes` expected.
    NotAKey(RecordKind),
    /// The body is longer than `MAX_BODY_LEN`: `encode` refuses to write it, and `decode` to read it.
    TooLarge,
}

impl fmt::Display for FormError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the bytes end inside the body"),
            Self::ZeroTag => f.write_str("the body's tag is 0"),
            Self::NewerThanReader {
                kind,
                stored,
                reader,
            } => write!(
                f,
                "the {kind:?} body is at version {stored}, above the reader's {reader}"
            ),
            Self::TagMismatch { kind, tag, body } => write!(
                f,
                "the {kind:?} body's tag {tag} differs from its schema version {body}"
            ),
            Self::TrailingBytes => f.write_str("bytes follow the body"),
            Self::Malformed => f.write_str("the bytes break the wire format"),
            Self::InvalidValue => f.write_str("a field holds a value its type refuses"),
            Self::NotCanonical => f.write_str("the body differs from the record's own body"),
            Self::NotCurrent { kind, version } => write!(
                f,
                "the {kind:?} record is at schema version {version}, off its kind's level"
            ),
            Self::NotAKey(kind) => write!(f, "the bytes are no {kind:?} key"),
            Self::TooLarge => write!(f, "the body is longer than {MAX_BODY_LEN} bytes"),
        }
    }
}

impl std::error::Error for FormError {}

fn from_postcard(error: postcard::Error) -> FormError {
    match error {
        postcard::Error::DeserializeUnexpectedEnd => FormError::Truncated,
        // `serde` reports a refused conversion and an unknown variant through its custom error.
        postcard::Error::SerdeDeCustom => FormError::InvalidValue,
        _ => FormError::Malformed,
    }
}

/// The value of type `T` that `bytes` hold whole.
fn whole<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, FormError> {
    match postcard::take_from_bytes(bytes).map_err(from_postcard)? {
        (value, []) => Ok(value),
        _ => Err(FormError::TrailingBytes),
    }
}

/// A `postcard` output that holds at most `limit` bytes and fails at the first byte past the bound: a record body
/// is bounded by `MAX_BODY_LEN` and a trace manifest by its own bound.
pub(crate) struct Bounded {
    bytes: Vec<u8>,
    limit: usize,
}

impl Bounded {
    pub(crate) const fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
        }
    }
}

fn extended_len(len: usize, additional: usize) -> postcard::Result<usize> {
    if additional > MAX_BODY_LEN - len {
        Err(postcard::Error::SerializeBufferFull)
    } else {
        Ok(len + additional)
    }
}

impl Flavor for Bounded {
    type Output = Vec<u8>;

    fn try_push(&mut self, byte: u8) -> postcard::Result<()> {
        self.try_extend(&[byte])
    }

    /// The output grows by doubling, as a `Vec` does, with each request capped at `limit`, so the buffer it asks
    /// for never passes the bound.
    fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
        let len = self.bytes.len();
        if bytes.len() > self.limit - len {
            return Err(postcard::Error::SerializeBufferFull);
        }
        if bytes.len() > self.bytes.capacity() - len {
            let wanted = (len + bytes.len()).max(2 * self.bytes.capacity()).max(64);
            self.bytes.reserve_exact(wanted.min(self.limit) - len);
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn finalize(self) -> postcard::Result<Vec<u8>> {
        Ok(self.bytes)
    }
}

#[derive(Default)]
struct BoundedSize(usize);

impl Flavor for BoundedSize {
    type Output = Self;

    fn try_push(&mut self, _: u8) -> postcard::Result<()> {
        self.0 = extended_len(self.0, 1)?;
        Ok(())
    }

    fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
        self.0 = extended_len(self.0, bytes.len())?;
        Ok(())
    }

    fn finalize(self) -> postcard::Result<Self> {
        Ok(self)
    }
}

/// `Unmatched` holds the remaining bytes of a stored body. `try_extend` consumes `bytes` when the remaining body
/// starts with `bytes`; otherwise it returns `SerializeBufferFull`. `finalize` succeeds only when the remaining
/// body is empty.
///
/// A prefix mismatch leaves the remaining body unchanged, so the encoder must propagate `SerializeBufferFull` from
/// `try_extend`.
struct Unmatched<'a>(&'a [u8]);

impl Flavor for Unmatched<'_> {
    type Output = ();

    fn try_push(&mut self, byte: u8) -> postcard::Result<()> {
        self.try_extend(&[byte])
    }

    fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
        let rest = self.0.strip_prefix(bytes);
        self.0 = rest.ok_or(postcard::Error::SerializeBufferFull)?;
        Ok(())
    }

    fn finalize(self) -> postcard::Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(postcard::Error::SerializeBufferFull)
        }
    }
}

fn body<T: Serialize, F: Flavor>(
    kind: RecordKind,
    version: SchemaVersion,
    record: &T,
    output: F,
) -> Result<F::Output, FormError> {
    if version != kind.level() {
        return Err(FormError::NotCurrent {
            kind,
            version: version.get(),
        });
    }
    postcard::serialize_with_flavor(&(version.get(), record), output).map_err(|error| match error {
        // A mismatch in `Unmatched` arrives here as `SerializeBufferFull`. The last arm of `decode` returns
        // `NotCanonical` for this `TooLarge`.
        postcard::Error::SerializeBufferFull => FormError::TooLarge,
        other => from_postcard(other),
    })
}

/// `encode` serializes `record.schema_version.get()` followed by the record struct. Equal records produce equal
/// bytes. `encode` returns `NotCurrent` when `record.schema_version` differs from the record kind's level and
/// `TooLarge` when the encoded body would exceed `MAX_BODY_LEN`.
pub fn encode(record: &Record) -> Result<Vec<u8>, FormError> {
    serialize_body(record, Bounded::new(MAX_BODY_LEN))
}

impl Record {
    pub(crate) fn validate_body(&self) -> Result<(), FormError> {
        serialize_body(self, BoundedSize::default()).map(|_| ())
    }
}

fn serialize_body<F: Flavor>(record: &Record, output: F) -> Result<F::Output, FormError> {
    match record {
        Record::Scope(r) => body(RecordKind::Scope, r.schema_version, r, output),
        Record::Event(r) => body(RecordKind::Event, r.schema_version, r, output),
        Record::Task(r) => body(RecordKind::Task, r.schema_version, r, output),
        Record::Wait(r) => body(RecordKind::Wait, r.schema_version, r, output),
        Record::Operation(r) => body(RecordKind::Operation, r.schema_version, r, output),
        Record::TraceEntry(r) => body(RecordKind::TraceEntry, r.schema_version, r, output),
        Record::Subject(r) => body(RecordKind::Subject, r.schema_version, r, output),
        Record::Link(r) => body(RecordKind::Link, r.schema_version, r, output),
        Record::Claim(r) => body(RecordKind::Claim, r.schema_version, r, output),
        Record::SourceCursor(r) => body(RecordKind::SourceCursor, r.schema_version, r, output),
        Record::Note(r) => body(RecordKind::Note, r.schema_version, r, output),
        Record::Spend(r) => body(RecordKind::Spend, r.schema_version, r, output),
        Record::Connection(r) => body(RecordKind::Connection, r.schema_version, r, output),
    }
}

/// The record of `kind` that `bytes` hold, read as the shape of `kind`.
///
/// For a
/// body at the kind's level, the record is the one value whose `encode` gives `bytes`. On a successful read of an
/// `Event`, `TraceEntry` or `Spend` with the tag 1, `decode` sets `schema_version` to `kind.level()`. A `Spend`
/// with a tag between 1 and `kind.level()` and at most `MAX_BODY_LEN` bytes is `Malformed`. The refusals, in the
/// order `decode` makes
/// them: `Truncated` for bytes that end inside the tag, and `Malformed` for a tag varint longer than a `u64`;
/// `ZeroTag` for a tag of 0; for a tag above `kind.level()`, `NotCanonical` where the tag carries a
/// needless byte and `NewerThanReader` otherwise; `TooLarge` for more than `MAX_BODY_LEN` bytes; `Truncated` for
/// bytes that end inside a field, `Malformed` for a field whose bytes break the wire format and `InvalidValue`
/// for a field value its type refuses; `TrailingBytes` for bytes after the body; `TagMismatch` for a whole body
/// whose own valid `schema_version` differs from its tag; and `NotCanonical` for a body that differs from the
/// encoding, under the body's own tag, of the value it reads.
pub fn decode(kind: RecordKind, bytes: &[u8]) -> Result<Record, FormError> {
    let (tag, rest) = postcard::take_from_bytes::<u64>(bytes).map_err(from_postcard)?;
    let reader = kind.level().get();
    if tag == 0 {
        return Err(FormError::ZeroTag);
    }
    if tag > reader {
        // The shortest varint of `tag`: one byte for each 7 bits of its value.
        let width = (u64::BITS - tag.leading_zeros()).div_ceil(7) as usize;
        if bytes.len() - rest.len() != width {
            return Err(FormError::NotCanonical);
        }
        return Err(FormError::NewerThanReader {
            kind,
            stored: tag,
            reader,
        });
    }
    if bytes.len() > MAX_BODY_LEN {
        return Err(FormError::TooLarge);
    }
    let record = match kind {
        RecordKind::Event if tag < reader => {
            return level_1::event(tag, rest, bytes).map(Record::Event);
        }
        RecordKind::TraceEntry if tag < reader => {
            return level_1::trace_entry(tag, rest, bytes).map(Record::TraceEntry);
        }
        RecordKind::Spend if tag == 1 => {
            return level_1::spend(tag, rest, bytes).map(Record::Spend);
        }
        RecordKind::Spend if tag < reader => return Err(FormError::Malformed),
        RecordKind::Scope => Record::Scope(whole(rest)?),
        RecordKind::Event => Record::Event(whole(rest)?),
        RecordKind::Task => Record::Task(whole(rest)?),
        RecordKind::Wait => Record::Wait(whole(rest)?),
        RecordKind::Operation => Record::Operation(whole(rest)?),
        RecordKind::TraceEntry => Record::TraceEntry(whole(rest)?),
        RecordKind::Subject => Record::Subject(whole(rest)?),
        RecordKind::Link => Record::Link(whole(rest)?),
        RecordKind::Claim => Record::Claim(whole(rest)?),
        RecordKind::SourceCursor => Record::SourceCursor(whole(rest)?),
        RecordKind::Note => Record::Note(whole(rest)?),
        RecordKind::Spend => Record::Spend(whole(rest)?),
        RecordKind::Connection => Record::Connection(whole(rest)?),
    };
    match serialize_body(&record, Unmatched(bytes)) {
        Ok(()) => Ok(record),
        // On this path the tag equals `kind.level()`, so `NotCurrent` means the body's own
        // `schema_version` differs from the tag.
        Err(FormError::NotCurrent { version, .. }) => Err(FormError::TagMismatch {
            kind,
            tag,
            body: version,
        }),
        // A comparison failure from `Unmatched` means the stored body differs from its encoding.
        Err(_) => Err(FormError::NotCanonical),
    }
}

impl RecordKind {
    #[must_use]
    pub const fn level(self) -> SchemaVersion {
        match self {
            Self::Event | Self::TraceEntry => LEVEL_2,
            Self::Spend => LEVEL_3,
            Self::Scope
            | Self::Task
            | Self::Wait
            | Self::Operation
            | Self::Subject
            | Self::Link
            | Self::Claim
            | Self::SourceCursor
            | Self::Note
            | Self::Connection => SchemaVersion::INITIAL,
        }
    }

    /// Stores persist this code in the kind column. A code is stored data: it never changes and is never reused,
    /// and a new kind takes the next unused code.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Scope => 1,
            Self::Event => 2,
            Self::Task => 3,
            Self::Wait => 4,
            Self::Operation => 5,
            Self::TraceEntry => 6,
            Self::Subject => 7,
            Self::Link => 8,
            Self::Claim => 9,
            Self::SourceCursor => 10,
            Self::Note => 11,
            Self::Spend => 12,
            Self::Connection => 13,
        }
    }
}

impl Key {
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::Scope(id) => id.to_bytes().to_vec(),
            Self::Event(id) => id.to_bytes().to_vec(),
            Self::Task(id) => id.to_bytes().to_vec(),
            Self::Wait(id) => id.to_bytes().to_vec(),
            Self::Operation(id) => id.as_bytes().to_vec(),
            Self::TraceEntry(id) => id.to_bytes().to_vec(),
            Self::Subject(id) => id.to_bytes().to_vec(),
            Self::Link(id) => id.to_bytes().to_vec(),
            Self::Claim(id) => id.to_bytes().to_vec(),
            Self::SourceCursor(source) => source.as_str().as_bytes().to_vec(),
            Self::Note(id) => id.to_bytes().to_vec(),
            Self::Spend(id) => id.to_bytes().to_vec(),
            Self::Connection(id) => id.as_str().as_bytes().to_vec(),
        }
    }

    pub fn from_bytes(kind: RecordKind, bytes: &[u8]) -> Result<Self, FormError> {
        let refused = FormError::NotAKey(kind);
        let id = || <[u8; 16]>::try_from(bytes).map_err(|_| refused);
        Ok(match kind {
            RecordKind::Scope => Self::Scope(ScopeId::from_bytes(id()?)),
            RecordKind::Event => Self::Event(EventId::from_bytes(id()?)),
            RecordKind::Task => Self::Task(TaskId::from_bytes(id()?)),
            RecordKind::Wait => Self::Wait(CorrelationId::from_bytes(id()?)),
            RecordKind::Operation => Self::Operation(OperationId::from_bytes(
                bytes.try_into().map_err(|_| refused)?,
            )),
            RecordKind::TraceEntry => Self::TraceEntry(TraceId::from_bytes(id()?)),
            RecordKind::Subject => Self::Subject(SubjectId::from_bytes(id()?)),
            RecordKind::Link => Self::Link(LinkId::from_bytes(id()?)),
            RecordKind::Claim => Self::Claim(ClaimId::from_bytes(id()?)),
            RecordKind::SourceCursor => {
                let text = std::str::from_utf8(bytes).map_err(|_| refused)?;
                Self::SourceCursor(SourceId::new(text).map_err(|_| refused)?)
            }
            RecordKind::Note => Self::Note(NoteId::from_bytes(id()?)),
            RecordKind::Spend => Self::Spend(ScopeId::from_bytes(id()?)),
            RecordKind::Connection => {
                let text = std::str::from_utf8(bytes).map_err(|_| refused)?;
                Self::Connection(ConnectionId::new(text).map_err(|_| refused)?)
            }
        })
    }
}

impl DeliveryId {
    /// Every level uses the level 1 `DeliveryId` `postcard` encoding: the source's text followed by the key's
    /// text, each prefixed by its varint length.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let (source, key) = (self.source().as_str(), self.key().as_str());
        let mut bytes = Vec::with_capacity(source.len() + key.len() + 4);
        for text in [source, key] {
            let mut len = text.len();
            while len >= 0x80 {
                bytes.push((len & 0x7f) as u8 | 0x80);
                len >>= 7;
            }
            bytes.push(len as u8);
            bytes.extend_from_slice(text.as_bytes());
        }
        bytes
    }
}

mod level_1;
#[cfg(test)]
pub(super) mod tests;
