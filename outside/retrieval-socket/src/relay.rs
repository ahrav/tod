//! The relay processes one adapter request at a time over its own provider connection.
//! Only the fault at the front of `armed` can apply to a request.

use std::collections::VecDeque;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use retrieval_port::frames::{In, Out};

use crate::link::write_frame;
use crate::remote::started;
use crate::served::read_frame;

pub const DELAY_UP: u8 = 1;
pub const DELAY_DOWN: u8 = 2;
pub const SPLIT_UP: u8 = 3;
pub const SPLIT_DOWN: u8 = 4;
pub const TRICKLE_DOWN: u8 = 5;
pub const CUT_UP: u8 = 6;
pub const CUT_DOWN: u8 = 7;
pub const LOSE_UP: u8 = 8;
pub const LOSE_DOWN: u8 = 9;
pub const TWICE_UP: u8 = 10;
pub const TWICE_DOWN: u8 = 11;
pub const SWAP_DOWN: u8 = 12;
pub const DEAF: u8 = 13;
pub const DEAF_ALL: u8 = 14;

pub const ARM: u8 = 1;
pub const HEAR: u8 = 2;
pub const QUIT: u8 = 3;
pub const CLEAR: u8 = 4;

#[derive(Default)]
pub struct Relayed {
    pub armed: Mutex<VecDeque<(u8, u8, u64)>>,
    pub hears: AtomicBool,
    /// While `deaf` is set, every connection of the relay stops reading requests.
    pub deaf: AtomicBool,
}

pub type Shared = Arc<Relayed>;

fn framed(frame: &[u8]) -> Vec<u8> {
    let mut bytes = (frame.len() as u32).to_be_bytes().to_vec();
    bytes.extend(frame);
    bytes
}

fn pieces(stream: &mut UnixStream, bytes: &[u8], at: usize, pause: Duration) -> bool {
    let (first, rest) = bytes.split_at(at.min(bytes.len()));
    let written = stream.write_all(first).and_then(|()| stream.flush());
    std::thread::sleep(pause);
    written.and_then(|()| stream.write_all(rest)).is_ok()
}

/// `value` holds a byte count in its low 16 bits and milliseconds above them.
const fn halves(value: u64) -> (usize, Duration) {
    (
        (value & 0xffff) as usize,
        Duration::from_millis(value >> 16),
    )
}

pub fn pump(shared: &Relayed, mut down: UnixStream, provider: &Path) {
    let mut up: Option<UnixStream> = None;
    let mut held: Option<Vec<u8>> = None;
    loop {
        while shared.deaf.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let Some(request) = read_frame(&mut down) else {
            return;
        };
        let tag = request.first().copied().unwrap_or(0);
        let fault = {
            let mut armed = shared.armed.lock().unwrap_or_else(PoisonError::into_inner);
            armed.pop_front_if(|armed| armed.1 == 0 || armed.1 == tag)
        };
        let (kind, value) = fault.map_or((0, 0), |(kind, _, value)| (kind, value));
        if kind == DEAF {
            shared.hears.store(false, Ordering::SeqCst);
            while !shared.hears.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if kind == DEAF_ALL {
            shared.deaf.store(true, Ordering::SeqCst);
            continue;
        }
        if kind == LOSE_UP {
            return;
        }
        if up.is_none() {
            up = UnixStream::connect(provider).ok();
        }
        let Some(provider) = up.as_mut() else {
            return;
        };
        let sent = framed(&request);
        let (at, pause) = halves(value);
        let forwarded = match kind {
            DELAY_UP => pieces(provider, &sent, 0, Duration::from_millis(value)),
            SPLIT_UP => pieces(provider, &sent, at, pause),
            CUT_UP => {
                let _ = provider.write_all(&sent[..at.min(sent.len())]);
                return;
            }
            TWICE_UP => provider.write_all(&[sent.clone(), sent].concat()).is_ok(),
            _ => provider.write_all(&sent).is_ok(),
        };
        let replies = if kind == TWICE_UP { 2 } else { 1 };
        let read: Option<Vec<Vec<u8>>> = (0..replies).map(|_| read_frame(provider)).collect();
        let (true, Some(replies)) = (forwarded, read) else {
            return;
        };
        for reply in replies {
            let bytes = framed(&reply);
            let written = match kind {
                DELAY_DOWN => pieces(&mut down, &bytes, 0, Duration::from_millis(value)),
                SPLIT_DOWN => pieces(&mut down, &bytes, at, pause),
                TRICKLE_DOWN => bytes.chunks(1).all(|byte| {
                    std::thread::sleep(Duration::from_micros(value));
                    down.write_all(byte).is_ok()
                }),
                CUT_DOWN => {
                    let _ = down.write_all(&bytes[..at.min(bytes.len())]);
                    return;
                }
                LOSE_DOWN => return,
                TWICE_DOWN => down.write_all(&[bytes.clone(), bytes].concat()).is_ok(),
                SWAP_DOWN => {
                    held = Some(bytes);
                    continue;
                }
                _ => down.write_all(&bytes).is_ok(),
            };
            let late = held.take().is_none_or(|late| down.write_all(&late).is_ok());
            if !written || !late {
                return;
            }
        }
    }
}

pub fn control(shared: &Relayed, mut stream: UnixStream) {
    while let Some(frame) = read_frame(&mut stream) {
        let mut frame = In(&frame);
        match frame.byte() {
            Some(ARM) => {
                let armed = (frame.byte(), frame.byte(), frame.long());
                if let (Some(kind), Some(on), Some(value)) = armed {
                    let mut queue = shared.armed.lock().unwrap_or_else(PoisonError::into_inner);
                    queue.push_back((kind, on, value));
                }
            }
            Some(HEAR) => {
                shared.hears.store(true, Ordering::SeqCst);
                shared.deaf.store(false, Ordering::SeqCst);
            }
            Some(CLEAR) => {
                let mut queue = shared.armed.lock().unwrap_or_else(PoisonError::into_inner);
                queue.clear();
            }
            Some(QUIT) => std::process::exit(0),
            _ => {}
        }
        if write_frame(&mut stream, &[0]).is_err() {
            return;
        }
    }
}

pub struct Knob(Mutex<UnixStream>);

pub struct Relay {
    pub path: PathBuf,
    child: Child,
    knob: Knob,
}

impl std::ops::Deref for Relay {
    type Target = Knob;

    fn deref(&self) -> &Knob {
        &self.knob
    }
}

impl Relay {
    pub fn start(program: &Path, dir: &Path) -> Self {
        let (child, control) = started(program, dir, "relay-control.sock");
        Self {
            path: dir.join("relay.sock"),
            child,
            knob: Knob(Mutex::new(control)),
        }
    }
}

impl Knob {
    pub fn open(dir: &Path) -> Self {
        let control = UnixStream::connect(dir.join("relay-control.sock"));
        Self(Mutex::new(control.expect("the relay's control socket")))
    }

    fn tell(&self, out: Out) {
        let mut control = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let told = write_frame(&mut *control, &out.0).ok();
        let heard = told.and_then(|()| read_frame(&mut *control));
        assert_eq!(heard, Some(vec![0]), "the relay takes a control");
    }

    pub fn arm(&self, kind: u8, on: u8, value: u64) {
        self.tell(Out::tag(ARM).byte(kind).byte(on).long(value));
    }

    pub fn hear(&self) {
        self.tell(Out::tag(HEAR));
    }

    pub fn clear(&self) {
        self.tell(Out::tag(CLEAR));
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
