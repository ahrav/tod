//! The log starts with `MAGIC` and the base as eight little-endian bytes, followed by one frame per push and
//! per advancing acknowledgement.
//!
//! A frame is the payload's length as four little-endian bytes, the payload, and the 32 bytes of the payload's
//! content hash. A payload opens with one tag byte and the source's name behind a two-byte length. A push
//! follows with the key behind a two-byte length, the kind behind a one-byte length, the count of subjects as
//! four bytes and 16 bytes for each, one byte of flags, 16 bytes for a correlation id and 16 for a task where
//! the flags name them, and the payload bytes behind a four-byte length. An acknowledgement follows with its
//! position as eight bytes.

use tod_core::ports::intake::Arrival;
use tod_core::records::{
    ContentHash, CorrelationId, DeliveryKey, EventKind, SourceId, SubjectId, TaskId,
};

pub const MAGIC: &[u8; 8] = b"TODINL\x01\n";
pub const HEADER: usize = MAGIC.len() + 8;

const LEN: usize = 4;
const HASH: usize = 32;
const PUSH: u8 = 1;
const ACK: u8 = 2;
const HAS_CORRELATION: u8 = 1;
const HAS_TASK: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Push { source: SourceId, arrival: Arrival },
    Ack { source: SourceId, through: u64 },
}

fn le16(len: usize) -> [u8; 2] {
    u16::try_from(len)
        .expect("a bounded text's length")
        .to_le_bytes()
}

fn le32(len: usize) -> [u8; 4] {
    u32::try_from(len)
        .expect("a length within a frame's range")
        .to_le_bytes()
}

fn sealed(payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(LEN + payload.len() + HASH);
    bytes.extend_from_slice(&le32(payload.len()));
    bytes.extend_from_slice(payload);
    bytes.extend_from_slice(ContentHash::of(payload).as_bytes());
    bytes
}

fn opened(tag: u8, source: &SourceId) -> Vec<u8> {
    let mut payload = vec![tag];
    payload.extend_from_slice(&le16(source.as_str().len()));
    payload.extend_from_slice(source.as_str().as_bytes());
    payload
}

/// The frame of one push. `None` for a payload or a count of subjects past the range of four bytes.
#[must_use]
pub fn push_frame(source: &SourceId, arrival: &Arrival) -> Option<Vec<u8>> {
    let subjects = u32::try_from(arrival.subjects().len()).ok()?;
    let body = u32::try_from(arrival.payload().len()).ok()?;
    let mut payload = opened(PUSH, source);
    payload.extend_from_slice(&le16(arrival.key().as_str().len()));
    payload.extend_from_slice(arrival.key().as_str().as_bytes());
    payload.push(u8::try_from(arrival.kind().as_str().len()).expect("a label's length"));
    payload.extend_from_slice(arrival.kind().as_str().as_bytes());
    payload.extend_from_slice(&subjects.to_le_bytes());
    for subject in arrival.subjects() {
        payload.extend_from_slice(&subject.to_bytes());
    }
    let flags = if arrival.correlation_id().is_some() {
        HAS_CORRELATION
    } else {
        0
    } | if arrival.task().is_some() {
        HAS_TASK
    } else {
        0
    };
    payload.push(flags);
    if let Some(id) = arrival.correlation_id() {
        payload.extend_from_slice(&id.to_bytes());
    }
    if let Some(id) = arrival.task() {
        payload.extend_from_slice(&id.to_bytes());
    }
    payload.extend_from_slice(&body.to_le_bytes());
    payload.extend_from_slice(arrival.payload());
    u32::try_from(payload.len()).ok()?;
    Some(sealed(&payload))
}

#[must_use]
pub fn ack_frame(source: &SourceId, through: u64) -> Vec<u8> {
    let mut payload = opened(ACK, source);
    payload.extend_from_slice(&through.to_le_bytes());
    sealed(&payload)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Frame {
        len: usize,
        entry: Entry,
    },
    /// `next` returns `Torn` for an incomplete length prefix, an incomplete frame, or a hash mismatch in a frame
    /// that ends at EOF.
    Torn,
    Damaged(&'static str),
}

/// `Cursor` reads a payload front to back and returns `None` past its end.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(len)?;
        let taken = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|one| one[0])
    }

    fn le16(&mut self) -> Option<usize> {
        let two: [u8; 2] = self.take(2)?.try_into().ok()?;
        Some(usize::from(u16::from_le_bytes(two)))
    }

    fn le32(&mut self) -> Option<usize> {
        let four: [u8; 4] = self.take(4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(four)).ok()
    }

    fn le64(&mut self) -> Option<u64> {
        let eight: [u8; 8] = self.take(8)?.try_into().ok()?;
        Some(u64::from_le_bytes(eight))
    }

    fn text(&mut self, len: usize) -> Option<&'a str> {
        std::str::from_utf8(self.take(len)?).ok()
    }

    /// The 16 bytes of a minted id as its 32 hexadecimal digits, the form the id types parse.
    fn id(&mut self) -> Option<String> {
        let sixteen: [u8; 16] = self.take(16)?.try_into().ok()?;
        Some(format!("{:032x}", u128::from_be_bytes(sixteen)))
    }
}

/// The caller passes every byte from the next frame's length prefix to EOF.
#[must_use]
pub fn next(bytes: &[u8]) -> Next {
    let Some(four) = bytes.get(..LEN) else {
        return Next::Torn;
    };
    let four: [u8; 4] = four.try_into().expect("four bytes");
    let Ok(payload_len) = usize::try_from(u32::from_le_bytes(four)) else {
        return Next::Damaged("a frame's length lies outside this host's range");
    };
    let len = LEN + payload_len + HASH;
    if bytes.len() < len {
        return Next::Torn;
    }
    let payload = &bytes[LEN..LEN + payload_len];
    if ContentHash::of(payload).as_bytes() != &bytes[LEN + payload_len..len] {
        return if bytes.len() == len {
            Next::Torn
        } else {
            Next::Damaged("a frame's hash differs from its payload's and frames follow it")
        };
    }
    match entry_of(payload) {
        Some(entry) => Next::Frame { len, entry },
        None => Next::Damaged("a frame's payload holds no whole push or acknowledgement"),
    }
}

fn entry_of(payload: &[u8]) -> Option<Entry> {
    let mut cursor = Cursor {
        bytes: payload,
        at: 0,
    };
    let tag = cursor.byte()?;
    let len = cursor.le16()?;
    let source = SourceId::new(cursor.text(len)?).ok()?;
    let entry = match tag {
        PUSH => {
            let len = cursor.le16()?;
            let key = DeliveryKey::new(cursor.text(len)?).ok()?;
            let len = usize::from(cursor.byte()?);
            let kind = EventKind::new(cursor.text(len)?).ok()?;
            let count = cursor.le32()?;
            let mut subjects = Vec::with_capacity(count.min(1 << 16));
            for _ in 0..count {
                subjects.push(cursor.id()?.parse::<SubjectId>().ok()?);
            }
            let flags = cursor.byte()?;
            let mut correlation = None;
            if flags & HAS_CORRELATION != 0 {
                correlation = Some(cursor.id()?.parse::<CorrelationId>().ok()?);
            }
            let mut task = None;
            if flags & HAS_TASK != 0 {
                task = Some(cursor.id()?.parse::<TaskId>().ok()?);
            }
            let len = cursor.le32()?;
            let mut arrival = Arrival::new(key, kind, subjects, cursor.take(len)?.to_vec());
            if let Some(id) = correlation {
                arrival = arrival.with_correlation_id(id);
            }
            if let Some(id) = task {
                arrival = arrival.with_task(id);
            }
            Entry::Push { source, arrival }
        }
        ACK => Entry::Ack {
            source,
            through: cursor.le64()?,
        },
        _ => return None,
    };
    (cursor.at == payload.len()).then_some(entry)
}
