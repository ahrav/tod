//! The stored form of a record: a body for each of the eleven kinds, the kind codes, the key bytes and the
//! delivery bytes. `docs/DECISIONS.md` records the rules under "Stored form".
//!
//! A stored body starts with the record's `schema_version` as a varint tag, followed by the `postcard` encoding
//! of the record's struct. The form level is `SchemaVersion::INITIAL`, the version every record constructor
//! stamps. `encode` writes `SchemaVersion::INITIAL` as the tag, and `decode` requires that tag.

use std::fmt;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{
    ClaimId, CorrelationId, DeliveryId, EventId, Key, LinkId, NoteId, OperationId, SchemaVersion,
    ScopeId, SourceId, SubjectId, TaskId, TraceId,
};
use crate::ports::record_store::{Record, RecordKind};

/// The failures of `encode`, `decode` and `Key::from_bytes`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormError {
    Truncated,
    /// The body's tag is 0; levels start at 1.
    ZeroTag,
    /// The body's tag exceeds the reader's level.
    NewerThanReader {
        kind: RecordKind,
        stored: u64,
        reader: u64,
    },
    TagMismatch {
        kind: RecordKind,
        tag: u64,
        body: u64,
    },
    TrailingBytes,
    /// A field's bytes break the wire format: a varint longer than its type, an option or `bool` byte above 1,
    /// or text outside UTF-8.
    Malformed,
    /// A field holds a value its type refuses: a variant past the enum's last, or a value the type's
    /// constructor refuses, such as an empty label or a `PortError` detail over its bound.
    InvalidValue,
    /// The body decodes to a record whose own body differs from these bytes, such as a set out of order or a
    /// varint with a needless byte.
    NotCanonical,
    /// `encode` refuses a record whose `schema_version` differs from `SchemaVersion::INITIAL`.
    NotCurrent {
        kind: RecordKind,
        version: u64,
    },
    NotAKey(RecordKind),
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
            Self::Malformed => f.write_str("a field holds bytes that encode no value"),
            Self::InvalidValue => f.write_str("a field holds a value its type refuses"),
            Self::NotCanonical => f.write_str("the body differs from the record's own body"),
            Self::NotCurrent { kind, version } => write!(
                f,
                "the {kind:?} record is at schema version {version}, off the form level"
            ),
            Self::NotAKey(kind) => write!(f, "the bytes are no {kind:?} key"),
        }
    }
}

impl std::error::Error for FormError {}

fn from_postcard(error: postcard::Error) -> FormError {
    match error {
        postcard::Error::DeserializeUnexpectedEnd => FormError::Truncated,
        // `serde` reports a refused constructor and an unknown variant through its custom error.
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

fn body<T: Serialize>(
    kind: RecordKind,
    version: SchemaVersion,
    record: &T,
) -> Result<Vec<u8>, FormError> {
    if version != SchemaVersion::INITIAL {
        return Err(FormError::NotCurrent {
            kind,
            version: version.get(),
        });
    }
    postcard::to_allocvec(&(version.get(), record)).map_err(from_postcard)
}

/// The stored body of `record`: its tag, then its struct. Equal records give equal bytes. A record whose
/// `schema_version` is not `SchemaVersion::INITIAL` has no body and gives `NotCurrent`.
pub fn encode(record: &Record) -> Result<Vec<u8>, FormError> {
    let kind = record.kind();
    match record {
        Record::Scope(scope) => body(kind, scope.schema_version, scope),
        Record::Event(event) => body(kind, event.schema_version, event),
        Record::Task(task) => body(kind, task.schema_version, task),
        Record::Wait(wait) => body(kind, wait.schema_version, wait),
        Record::Operation(operation) => body(kind, operation.schema_version, operation),
        Record::TraceEntry(entry) => body(kind, entry.schema_version, entry),
        Record::Subject(subject) => body(kind, subject.schema_version, subject),
        Record::Link(link) => body(kind, link.schema_version, link),
        Record::Claim(claim) => body(kind, claim.schema_version, claim),
        Record::SourceCursor(cursor) => body(kind, cursor.schema_version, cursor),
        Record::Note(note) => body(kind, note.schema_version, note),
    }
}

/// `decode` accepts a body only where `encode` of the decoded record gives the same bytes.
pub fn decode(kind: RecordKind, bytes: &[u8]) -> Result<Record, FormError> {
    let (tag, rest) = postcard::take_from_bytes::<u64>(bytes).map_err(from_postcard)?;
    let reader = SchemaVersion::INITIAL.get();
    if tag == 0 {
        return Err(FormError::ZeroTag);
    }
    if tag > reader {
        return Err(FormError::NewerThanReader {
            kind,
            stored: tag,
            reader,
        });
    }
    let record = match kind {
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
    };
    match encode(&record) {
        Ok(again) if again == bytes => Ok(record),
        Ok(_) => Err(FormError::NotCanonical),
        // At level 1 the tag equals `SchemaVersion::INITIAL`, so `NotCurrent` means the body's own
        // `schema_version` differs from the tag.
        Err(FormError::NotCurrent { version, .. }) => Err(FormError::TagMismatch {
            kind,
            tag,
            body: version,
        }),
        Err(other) => Err(other),
    }
}

impl RecordKind {
    /// Stores persist this code in the kind column.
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
        }
    }
}

impl Key {
    /// The bytes both stores order a kind's keys by: a minted id's 16 bytes, most significant first, an
    /// operation id's 32 bytes, or a source's text. Within one kind, bytewise order equals the order of `Key`.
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
        }
    }

    /// `from_bytes` returns `NotAKey` for a minted id of a length other than 16 bytes, an operation id of a
    /// length other than 32 bytes, or source bytes that fail UTF-8 decoding or `SourceId::new`.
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

#[cfg(test)]
mod tests;
