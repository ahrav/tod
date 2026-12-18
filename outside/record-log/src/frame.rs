//! The log starts with `MAGIC`, followed by one frame per commit.
//!
//! A frame is the payload's length as four little-endian bytes, the payload, and the 32 bytes of the payload's
//! content hash. The payload is the committing store's clock mark as eight little-endian bytes, the count of
//! its rows as four, and each row: the kind's code as one byte, the row's store version as eight, the body's
//! length as four and the body that `tod_core::records::encode` gives.

use tod_core::ports::record_store::{Record, RecordKind, TRANSACTION_BOUND};
use tod_core::records::{ContentHash, MAX_BODY_LEN, decode};

pub const MAGIC: &[u8; 8] = b"TODLOG\x01\n";

const LEN: usize = 4;
const HASH: usize = 32;
const ROW_HEAD: usize = 1 + 8 + 4;
const PAYLOAD_HEAD: usize = 8 + 4;

/// `next` classifies payload lengths above `MAX_PAYLOAD` as `Next::Damaged`.
pub const MAX_PAYLOAD: usize = PAYLOAD_HEAD + TRANSACTION_BOUND * (ROW_HEAD + MAX_BODY_LEN);

/// `body` is the output of `tod_core::records::encode`.
pub struct Row<'a> {
    pub kind: RecordKind,
    pub version: u64,
    pub body: &'a [u8],
}

fn le32(len: usize) -> [u8; 4] {
    u32::try_from(len)
        .expect("a length within a commit's range")
        .to_le_bytes()
}

#[must_use]
pub fn frame(mark: u64, rows: &[Row<'_>]) -> Vec<u8> {
    let bodies: usize = rows.iter().map(|row| ROW_HEAD + row.body.len()).sum();
    let payload_len = PAYLOAD_HEAD + bodies;
    let mut bytes = Vec::with_capacity(LEN + payload_len + HASH);
    bytes.extend_from_slice(&le32(payload_len));
    bytes.extend_from_slice(&mark.to_le_bytes());
    bytes.extend_from_slice(&le32(rows.len()));
    for row in rows {
        bytes.push(row.kind.code());
        bytes.extend_from_slice(&row.version.to_le_bytes());
        bytes.extend_from_slice(&le32(row.body.len()));
        bytes.extend_from_slice(row.body);
    }
    let hash = ContentHash::of(&bytes[LEN..]);
    bytes.extend_from_slice(hash.as_bytes());
    bytes
}

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Frame {
        len: usize,
        mark: u64,
        rows: Vec<(Record, u64)>,
    },
    /// `next` returns `Torn` for an incomplete length prefix, an in-range length with an incomplete frame, or a
    /// hash mismatch in a frame that ends at EOF.
    Torn,
    Damaged(&'static str),
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    let four: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    usize::try_from(u32::from_le_bytes(four)).ok()
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    let eight: [u8; 8] = bytes.get(at..at + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(eight))
}

fn kind_of(code: u8) -> Option<RecordKind> {
    RecordKind::ALL.into_iter().find(|kind| kind.code() == code)
}

/// The caller passes every byte from the next frame's length prefix to EOF.
#[must_use]
pub fn next(bytes: &[u8]) -> Next {
    let Some(payload_len) = u32_at(bytes, 0) else {
        return Next::Torn;
    };
    if !(PAYLOAD_HEAD..=MAX_PAYLOAD).contains(&payload_len) {
        return Next::Damaged("a frame's length lies outside a commit's range");
    }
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
    match rows_of(payload) {
        Some((mark, rows)) => Next::Frame { len, mark, rows },
        None => Next::Damaged("a frame's payload holds no whole list of rows"),
    }
}

fn rows_of(payload: &[u8]) -> Option<(u64, Vec<(Record, u64)>)> {
    let mark = u64_at(payload, 0)?;
    let count = u32_at(payload, 8)?;
    let mut rows = Vec::with_capacity(count.min(TRANSACTION_BOUND));
    let mut at = PAYLOAD_HEAD;
    for _ in 0..count {
        let kind = kind_of(*payload.get(at)?)?;
        let version = u64_at(payload, at + 1)?;
        let body_len = u32_at(payload, at + 9)?;
        let body = payload.get(at + ROW_HEAD..at + ROW_HEAD + body_len)?;
        rows.push((decode(kind, body).ok()?, version));
        at += ROW_HEAD + body_len;
    }
    (at == payload.len()).then_some((mark, rows))
}
