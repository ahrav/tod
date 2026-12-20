//! `bytes` encodes and decodes wire requests and replies.

use std::collections::BTreeSet;
use std::io;
use std::sync::{Mutex, PoisonError};

mod answers;
mod asks;

pub use answers::{reply_from, reply_into};
pub use asks::{request_from, request_into};

pub const REQUEST: u8 = 1;
pub const REPLY: u8 = 2;
pub const CONTROL: u8 = 3;
pub const ANSWER: u8 = 4;

pub const MAX_BODY: usize = 1 << 20;

static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

/// `kept` returns one stored copy of `text` for the life of the process.
pub fn kept(text: &str) -> &'static str {
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(name) = names.get(text) {
        return name;
    }
    let name: &'static str = Box::leak(text.to_owned().into_boxed_str());
    names.insert(name);
    name
}

#[derive(Debug, Default)]
pub struct Out(pub Vec<u8>);

impl Out {
    pub fn byte(&mut self, value: u8) {
        self.0.push(value);
    }

    pub fn word(&mut self, value: u64) {
        self.0.extend(value.to_be_bytes());
    }

    pub fn wide(&mut self, value: u128) {
        self.0.extend(value.to_be_bytes());
    }

    pub fn text(&mut self, text: &str) {
        self.word(text.len() as u64);
        self.0.extend(text.bytes());
    }

    pub fn maybe(&mut self, value: Option<u64>) {
        self.byte(u8::from(value.is_some()));
        self.word(value.unwrap_or(0));
    }

    pub fn texts<'a>(&mut self, texts: impl ExactSizeIterator<Item = &'a str>) {
        self.word(texts.len() as u64);
        for text in texts {
            self.text(text);
        }
    }
}

#[derive(Debug)]
pub struct In<'a>(pub &'a [u8]);

impl In<'_> {
    fn take(&mut self, count: usize) -> Option<&[u8]> {
        let (head, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(head)
    }

    pub fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    pub fn word(&mut self) -> Option<u64> {
        let bytes = self.take(8)?.try_into().ok()?;
        Some(u64::from_be_bytes(bytes))
    }

    pub fn wide(&mut self) -> Option<u128> {
        let bytes = self.take(16)?.try_into().ok()?;
        Some(u128::from_be_bytes(bytes))
    }

    pub fn text(&mut self) -> Option<&'static str> {
        let count = usize::try_from(self.word()?).ok()?;
        std::str::from_utf8(self.take(count)?).ok().map(kept)
    }

    pub fn maybe(&mut self) -> Option<Option<u64>> {
        let stated = self.byte()?;
        let value = self.word()?;
        Some((stated == 1).then_some(value))
    }

    pub fn count(&mut self) -> Option<usize> {
        let count = usize::try_from(self.word()?).ok()?;
        (count <= self.0.len()).then_some(count)
    }

    pub fn texts(&mut self) -> Option<Vec<&'static str>> {
        let count = self.count()?;
        (0..count).map(|_| self.text()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// `write_frame` writes the body's length in four bytes, the kind in one byte, and the body.
pub fn write_frame(stream: &mut impl io::Write, kind: u8, body: &[u8]) -> io::Result<()> {
    let mut frame = Vec::with_capacity(body.len() + 5);
    frame.extend((body.len() as u32).to_be_bytes());
    frame.push(kind);
    frame.extend(body);
    stream.write_all(&frame)?;
    stream.flush()
}

/// `read_frame` returns the next frame's kind and body, and `None` at the end of the stream.
pub fn read_frame(stream: &mut impl io::Read) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0; 5];
    match stream.read_exact(&mut head) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if length > MAX_BODY {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too long"));
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body)?;
    Ok(Some((head[4], body)))
}

impl Out {
    pub fn maybe_wide(&mut self, value: Option<u128>) {
        self.byte(u8::from(value.is_some()));
        self.wide(value.unwrap_or(0));
    }
}

impl In<'_> {
    pub fn maybe_wide(&mut self) -> Option<Option<u128>> {
        let stated = self.byte()?;
        let value = self.wide()?;
        Some((stated == 1).then_some(value))
    }
}
