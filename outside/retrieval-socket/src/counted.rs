use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::ThreadId;

use retrieval_port::adapter::Transport;
use retrieval_port::frames::REPLY;
use tod_core::records::Timestamp;

type Named = Option<(u8, [u8; 16])>;

fn named(frame: &[u8], reply: u8) -> Named {
    Some((frame.first()? | reply, frame.get(1..17)?.try_into().ok()?))
}

/// `Counted` counts the frames that `receive` hands a thread whose last sent request they do not answer.
pub struct Counted<T> {
    inner: T,
    awaited: Mutex<HashMap<ThreadId, Named>>,
    pub other: AtomicU64,
}

impl<T> Counted<T> {
    pub fn new(inner: T) -> Self {
        Self {
            inner,
            awaited: Mutex::default(),
            other: AtomicU64::new(0),
        }
    }
}

impl<T: Transport> Transport for Counted<T> {
    fn send(&self, frame: Vec<u8>) -> bool {
        let mut awaited = self.awaited.lock().unwrap_or_else(PoisonError::into_inner);
        awaited.insert(std::thread::current().id(), named(&frame, REPLY));
        drop(awaited);
        self.inner.send(frame)
    }

    fn send_by(&self, frame: Vec<u8>, until: Timestamp) -> bool {
        let mut awaited = self.awaited.lock().unwrap_or_else(PoisonError::into_inner);
        awaited.insert(std::thread::current().id(), named(&frame, REPLY));
        drop(awaited);
        self.inner.send_by(frame, until)
    }

    fn receive(&self, until: Timestamp) -> Option<Vec<u8>> {
        let frame = self.inner.receive(until)?;
        let awaited = self.awaited.lock().unwrap_or_else(PoisonError::into_inner);
        if awaited.get(&std::thread::current().id()) != Some(&named(&frame, 0)) {
            self.other.fetch_add(1, Ordering::SeqCst);
        }
        Some(frame)
    }
}
