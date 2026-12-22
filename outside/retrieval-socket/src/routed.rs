//! `Routed` matches buffered replies to the sending thread by reply tag and request ID.

use std::collections::{BTreeMap, HashMap};
use std::io::{ErrorKind, Read};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, TryLockError};
use std::thread::ThreadId;
use std::time::Duration;

use retrieval_port::adapter::Transport;
use retrieval_port::frames::REPLY;
use tod_core::records::Timestamp;

use crate::link::{Framed, Reading, SLICE, Sending, whole, write_frame};

type Named = (u8, [u8; 16]);

const KEPT: usize = 64;
const POLL: Duration = Duration::from_micros(200);

#[derive(Default)]
struct State {
    reader: Option<UnixStream>,
    reading: bool,
    closed: bool,
    pending: Vec<u8>,
    frames: BTreeMap<Named, Vec<u8>>,
    awaited: HashMap<ThreadId, Named>,
}

pub struct Routed {
    path: PathBuf,
    clock: Reading,
    pub sending: Sending,
    writer: Mutex<Option<UnixStream>>,
    state: Mutex<State>,
    moved: Condvar,
}

fn named(frame: &[u8], reply: u8) -> Option<Named> {
    Some((frame.first()? | reply, frame.get(1..17)?.try_into().ok()?))
}

impl Routed {
    pub fn new(path: PathBuf, clock: Reading) -> Self {
        Self {
            path,
            clock,
            sending: Sending::ByDeadline,
            writer: Mutex::default(),
            state: Mutex::default(),
            moved: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn remaining(&self, until: Timestamp) -> Option<Duration> {
        let left = until.as_millis().checked_sub((self.clock)().as_millis())?;
        Some(Duration::from_millis(left.saturating_add(1)))
    }

    fn writer_by(&self, until: Timestamp) -> Option<MutexGuard<'_, Option<UnixStream>>> {
        loop {
            match self.writer.try_lock() {
                Ok(writer) => return Some(writer),
                Err(TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
                Err(TryLockError::WouldBlock) => {}
            }
            self.remaining(until)?;
            std::thread::sleep(POLL);
        }
    }

    fn written(&self, frame: &[u8], until: Timestamp) -> bool {
        let Some(mut writer) = self.writer_by(until) else {
            return false;
        };
        if let Some(key) = named(frame, REPLY) {
            self.state()
                .awaited
                .insert(std::thread::current().id(), key);
        }
        for _ in 0..2 {
            let Some(left) = self.remaining(until) else {
                return false;
            };
            let mut state = self.state();
            if state.closed || writer.is_none() {
                let made = UnixStream::connect(&self.path).ok();
                let pair = made.and_then(|stream| Some((stream.try_clone().ok()?, stream)));
                let (reader, sender) = pair.unzip();
                *state = State {
                    reader,
                    awaited: std::mem::take(&mut state.awaited),
                    ..State::default()
                };
                *writer = sender;
            }
            drop(state);
            let Some(stream) = writer.as_mut() else {
                return false;
            };
            let timed = stream.set_write_timeout(Some(left)).is_ok();
            if timed && write_frame(stream, frame).is_ok() {
                return true;
            }
            *writer = None;
            self.state().closed = true;
            self.moved.notify_all();
        }
        false
    }

    fn left(&self, until: Timestamp) -> Option<Duration> {
        let left = until.as_millis().checked_sub((self.clock)().as_millis())?;
        Some(Duration::from_millis(left.saturating_add(1)).min(SLICE))
    }

    fn read(&self, mut stream: UnixStream, slice: Duration) -> MutexGuard<'_, State> {
        let mut bytes = [0_u8; 4096];
        let read = stream
            .set_read_timeout(Some(slice))
            .and_then(|()| stream.read(&mut bytes));
        let mut state = self.state();
        state.reading = false;
        let waited = |kind| matches!(kind, ErrorKind::WouldBlock | ErrorKind::TimedOut);
        match read {
            Ok(count) if count > 0 => {
                state.pending.extend(&bytes[..count]);
                loop {
                    match whole(&mut state.pending) {
                        Framed::Whole(frame) => {
                            if state.frames.len() >= KEPT {
                                state.frames.pop_first();
                            }
                            if let Some(key) = named(&frame, 0) {
                                state.frames.insert(key, frame);
                            }
                        }
                        Framed::Partial => {
                            state.reader = Some(stream);
                            break;
                        }
                        Framed::Oversized => {
                            state.closed = true;
                            break;
                        }
                    }
                }
            }
            Err(error) if waited(error.kind()) || error.kind() == ErrorKind::Interrupted => {
                state.reader = Some(stream);
            }
            Ok(_) | Err(_) => state.closed = true,
        }
        self.moved.notify_all();
        state
    }
}

impl Transport for Routed {
    fn send(&self, frame: Vec<u8>) -> bool {
        let mut writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        let mut state = self.state();
        if let Some(key) = named(&frame, REPLY) {
            state.awaited.insert(std::thread::current().id(), key);
        }
        for _ in 0..2 {
            if state.closed || writer.is_none() {
                let made = UnixStream::connect(&self.path).ok();
                let pair = made.and_then(|stream| Some((stream.try_clone().ok()?, stream)));
                let (reader, sender) = pair.unzip();
                *state = State {
                    reader,
                    awaited: std::mem::take(&mut state.awaited),
                    ..State::default()
                };
                *writer = sender;
            }
            let Some(stream) = writer.as_mut() else {
                return false;
            };
            if write_frame(stream, &frame).is_ok() {
                return true;
            }
            state.closed = true;
        }
        false
    }

    fn send_by(&self, frame: Vec<u8>, until: Timestamp) -> bool {
        match self.sending {
            Sending::ByDeadline => self.written(&frame, until),
            Sending::Unbounded => self.send(frame),
        }
    }

    fn receive(&self, until: Timestamp) -> Option<Vec<u8>> {
        let mut state = self.state();
        let key = *state.awaited.get(&std::thread::current().id())?;
        loop {
            if let Some(frame) = state.frames.remove(&key) {
                return Some(frame);
            }
            let Some(slice) = self.left(until) else {
                state.closed |= !state.pending.is_empty();
                self.moved.notify_all();
                return None;
            };
            if state.closed {
                return None;
            }
            match state.reader.take() {
                Some(stream) => {
                    state.reading = true;
                    drop(state);
                    state = self.read(stream, slice);
                }
                None if state.reading => {
                    let waited = self.moved.wait_timeout(state, slice);
                    state = waited.unwrap_or_else(PoisonError::into_inner).0;
                }
                None => return None,
            }
        }
    }
}
