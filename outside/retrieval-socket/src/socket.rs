//! `send` opens the connection on demand; `send` and `receive` share it across frames.

use std::io::{ErrorKind, Read};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use retrieval_port::adapter::Transport;
use tod_core::records::Timestamp;

use crate::link::{Framed, Link, Mend, Reading, SLICE, Socket, Wait, whole, write_frame};

impl Socket {
    pub fn new(path: PathBuf, clock: Reading, wait: Wait, mend: Mend) -> Self {
        Self {
            path,
            clock,
            wait,
            mend,
            link: Mutex::default(),
        }
    }

    fn link(&self) -> MutexGuard<'_, Link> {
        self.link.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn left(&self, until: Timestamp) -> Option<Duration> {
        let now = (self.clock)().as_millis();
        let left = until.as_millis().checked_sub(now)?;
        Some(Duration::from_millis(left.saturating_add(1)))
    }
}

impl Transport for Socket {
    fn send(&self, frame: Vec<u8>) -> bool {
        let mut link = self.link();
        if self.mend == Mend::Fresh && link.unfinished() {
            link.close();
        }
        for _ in 0..2 {
            if link.stream.is_none() {
                link.pending.clear();
                link.stream = UnixStream::connect(&self.path).ok();
            }
            let Some(stream) = link.stream.as_mut() else {
                return false;
            };
            if write_frame(stream, &frame).is_ok() {
                return true;
            }
            link.close();
        }
        false
    }

    fn receive(&self, until: Timestamp) -> Option<Vec<u8>> {
        let mut link = self.link();
        let (began, first) = (Instant::now(), self.left(until));
        let mut bytes = [0_u8; 4096];
        loop {
            match whole(&mut link.pending) {
                Framed::Whole(frame) => return Some(frame),
                Framed::Partial => {}
                Framed::Oversized => {
                    link.close();
                    return None;
                }
            }
            let left = match self.wait {
                Wait::Clock => self.left(until)?.min(SLICE),
                Wait::Timer => first?.checked_sub(began.elapsed())?,
            };
            let stream = link.stream.as_mut()?;
            let slice = left.max(Duration::from_micros(100));
            stream.set_read_timeout(Some(slice)).ok()?;
            match stream.read(&mut bytes) {
                Ok(0) => {
                    link.close();
                    return None;
                }
                Ok(count) => link.pending.extend(&bytes[..count]),
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) => {}
                Err(_) => {
                    link.close();
                    return None;
                }
            }
        }
    }
}
