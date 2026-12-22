//! Only the fault at the front of `armed` can apply to a request.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use retrieval_port::flaw::Flaw;
use retrieval_port::frames::{In, READ};
use retrieval_port::provider::{Id, Provider};

use crate::link::write_frame;

pub const SILENT: u8 = 1;
pub const HOLD: u8 = 2;
pub const SHORT: u8 = 3;
pub const LONG: u8 = 4;
pub const GARBLED: u8 = 5;
pub const DIE_AHEAD: u8 = 6;
pub const DIE_INSIDE: u8 = 7;
pub const EARLIER_AHEAD: u8 = 8;
pub const EARLIER_BEHIND: u8 = 9;
pub const STALL: u8 = 10;
pub const HUGE: u8 = 11;
/// When `In` can read the reply's byte, ID, text, and word, `REJECT` replaces the remaining payload with one
/// rejection byte: 6 for `READ`, 3 for other tags.
pub const REJECT: u8 = 12;

pub struct Served {
    pub provider: Provider,
    pub armed: VecDeque<(u8, u8, u64)>,
    pub last: Option<Vec<u8>>,
    pub log: Vec<(u8, Id)>,
    pub skew: i64,
}

pub type Shared = Arc<Mutex<Served>>;

pub fn shared() -> Shared {
    Arc::new(Mutex::new(Served {
        provider: Provider::new(Flaw::None),
        armed: VecDeque::new(),
        last: None,
        log: Vec::new(),
        skew: 0,
    }))
}

pub fn locked(shared: &Shared) -> MutexGuard<'_, Served> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn wall_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as u64)
}

pub fn read_frame(stream: &mut impl Read) -> Option<Vec<u8>> {
    let mut head = [0_u8; 4];
    stream.read_exact(&mut head).ok()?;
    let mut frame = vec![0_u8; u32::from_be_bytes(head) as usize];
    stream.read_exact(&mut frame).ok()?;
    Some(frame)
}

fn partly(stream: &mut UnixStream, reply: &[u8], kept: u64) {
    let mut bytes = (reply.len() as u32).to_be_bytes().to_vec();
    bytes.extend(&reply[..reply.len().min(kept as usize)]);
    let _ = stream.write_all(&bytes);
}

pub fn serve_data(shared: &Shared, mut stream: UnixStream) {
    while let Some(frame) = read_frame(&mut stream) {
        let mut served = locked(shared);
        let tag = frame.first().copied().unwrap_or(0);
        let id = frame.get(1..17).and_then(|id| id.try_into().ok());
        served.log.push((tag, id.unwrap_or([0; 16])));
        let named = |armed: &(u8, u8, u64)| armed.1 == 0 || armed.1 == tag;
        let fault = served.armed.pop_front_if(|armed| named(armed));
        let (kind, value) = fault.map_or((0, 0), |(kind, _, value)| (kind, value));
        if kind == DIE_AHEAD {
            std::process::exit(3);
        }
        let now = wall_ms().saturating_add_signed(served.skew);
        let Some(mut reply) = served.provider.serve(&frame, now) else {
            continue;
        };
        let earlier = served.last.replace(reply.clone());
        drop(served);
        match kind {
            SILENT => continue,
            HOLD => {
                if let Ok(mut late) = stream.try_clone() {
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(value));
                        let _ = write_frame(&mut late, &reply);
                    });
                }
                continue;
            }
            SHORT => reply.truncate(17 + value as usize),
            LONG => reply.extend([0xde, 0xad, 0xbe, 0xef]),
            GARBLED => reply[17..].fill(0xff),
            DIE_INSIDE | STALL => {
                partly(&mut stream, &reply, value);
                if kind == DIE_INSIDE {
                    std::process::exit(3);
                }
                continue;
            }
            EARLIER_AHEAD => {
                if let Some(earlier) = &earlier {
                    let _ = write_frame(&mut stream, earlier);
                }
            }
            HUGE => drop(stream.write_all(&[0xff; 4])),
            REJECT => {
                let mut head = In(&reply);
                let named = head.byte().and(head.id()).and(head.text()).and(head.word());
                if named.is_some() {
                    let kept = reply.len() - head.0.len();
                    reply.truncate(kept);
                    reply.push(if tag == READ { 6 } else { 3 });
                }
            }
            _ => {}
        }
        let _ = write_frame(&mut stream, &reply);
        if let (EARLIER_BEHIND, Some(earlier)) = (kind, earlier) {
            let _ = write_frame(&mut stream, &earlier);
        }
    }
}
