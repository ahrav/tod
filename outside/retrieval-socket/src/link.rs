//! A frame crosses the socket behind its byte count in four bytes, most significant byte first.

use std::io::{ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tod_core::records::Timestamp;

pub const MAX_FRAME: usize = 1 << 20;
pub(crate) const SLICE: Duration = Duration::from_millis(20);

pub type Reading = Arc<dyn Fn() -> Timestamp + Send + Sync>;

pub fn write_frame(stream: &mut impl Write, frame: &[u8]) -> std::io::Result<()> {
    let count = u32::try_from(frame.len()).map_err(|_| ErrorKind::InvalidInput)?;
    let mut bytes = count.to_be_bytes().to_vec();
    bytes.extend(frame);
    stream.write_all(&bytes)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Framed {
    Whole(Vec<u8>),
    Partial,
    Oversized,
}

/// `whole` removes the first complete frame from `pending`. It leaves `pending` unchanged and returns `Partial`
/// for an incomplete header or payload, or `Oversized` for a count above `MAX_FRAME`.
pub fn whole(pending: &mut Vec<u8>) -> Framed {
    let Some(head) = pending.first_chunk::<4>() else {
        return Framed::Partial;
    };
    let count = u32::from_be_bytes(*head) as usize;
    if count > MAX_FRAME {
        return Framed::Oversized;
    }
    if pending.len() < 4 + count {
        return Framed::Partial;
    }
    let frame = pending[4..4 + count].to_vec();
    pending.drain(..4 + count);
    Framed::Whole(frame)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    Clock,
    Timer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mend {
    Keep,
    Fresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sending {
    ByDeadline,
    Unbounded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waiting {
    BySocket,
    ByPoll,
    ByThread,
}

#[derive(Default)]
pub(crate) struct Link {
    pub(crate) stream: Option<UnixStream>,
    pub(crate) pending: Vec<u8>,
}

impl Link {
    pub(crate) fn close(&mut self) {
        self.stream = None;
        self.pending.clear();
    }

    /// `unfinished` is true when `pending` ends in an incomplete frame or holds a count above `MAX_FRAME`.
    pub(crate) fn unfinished(&self) -> bool {
        let mut rest = self.pending.as_slice();
        while let Some(head) = rest.first_chunk::<4>() {
            let count = u32::from_be_bytes(*head) as usize;
            match rest.get(4 + count..) {
                Some(behind) if count <= MAX_FRAME => rest = behind,
                _ => return true,
            }
        }
        !rest.is_empty()
    }
}

pub struct Socket {
    pub path: PathBuf,
    pub clock: Reading,
    pub wait: Wait,
    pub mend: Mend,
    pub sending: Sending,
    pub(crate) link: Mutex<Link>,
}
