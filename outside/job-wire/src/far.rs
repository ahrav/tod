use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::Duration;

use crate::backend::{Ask, Backend, Id, Line, Reply};

pub const FRAME: usize = 1 << 20;

struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(head)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|taken| taken[0])
    }

    fn short(&mut self) -> Option<u32> {
        let taken = self.take(4)?.try_into().ok()?;
        Some(u32::from_be_bytes(taken))
    }

    fn long(&mut self) -> Option<u64> {
        let taken = self.take(8)?.try_into().ok()?;
        Some(u64::from_be_bytes(taken))
    }

    fn id(&mut self) -> Option<Id> {
        self.take(16)?.try_into().ok()
    }

    fn rest(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.0).to_vec()
    }
}

#[must_use]
pub fn ask_bytes(ask: &Ask) -> Vec<u8> {
    let mut out = Vec::new();
    match ask {
        Ask::Start { owner, until } => {
            out.push(0);
            out.extend(owner);
            out.extend(until.to_be_bytes());
        }
        Ask::List { owner } => {
            out.push(1);
            out.extend(owner.iter().flatten());
        }
        Ask::Stop { handle } => {
            out.push(2);
            out.extend(handle.to_be_bytes());
        }
        Ask::Run { handle, id, body } => {
            out.push(3);
            out.extend(handle.to_be_bytes());
            out.extend(id);
            out.extend(body);
        }
        Ask::Has { id } => {
            out.push(4);
            out.extend(id);
        }
        Ask::Output { id, from, max } => {
            out.push(5);
            out.extend(id);
            out.extend(from.to_be_bytes());
            out.extend(max.to_be_bytes());
        }
        Ask::Job { id } => {
            out.push(6);
            out.extend(id);
        }
        Ask::Instance { handle } => {
            out.push(7);
            out.extend(handle.to_be_bytes());
        }
        Ask::Clock => out.push(8),
    }
    out
}

#[must_use]
pub fn ask_of(bytes: &[u8]) -> Option<Ask> {
    let mut fields = Fields(bytes);
    let ask = match fields.byte()? {
        0 => Ask::Start {
            owner: fields.id()?,
            until: fields.long()?,
        },
        1 if fields.0.is_empty() => Ask::List { owner: None },
        1 => Ask::List {
            owner: Some(fields.id()?),
        },
        2 => Ask::Stop {
            handle: fields.long()?,
        },
        3 => Ask::Run {
            handle: fields.long()?,
            id: fields.id()?,
            body: fields.rest(),
        },
        4 => Ask::Has { id: fields.id()? },
        5 => Ask::Output {
            id: fields.id()?,
            from: fields.long()?,
            max: fields.short()?,
        },
        6 => Ask::Job { id: fields.id()? },
        7 => Ask::Instance {
            handle: fields.long()?,
        },
        8 => Ask::Clock,
        _ => return None,
    };
    fields.0.is_empty().then_some(ask)
}

#[must_use]
pub fn reply_bytes(reply: &Reply) -> Vec<u8> {
    let mut out = Vec::new();
    match reply {
        Reply::Started(handle) => {
            out.push(0);
            out.extend(handle.to_be_bytes());
        }
        Reply::Full => out.push(1),
        Reply::Listed(rows) => {
            out.push(2);
            for (handle, until) in rows {
                out.extend(handle.to_be_bytes());
                out.extend(until.to_be_bytes());
            }
        }
        Reply::Stopped => out.push(3),
        Reply::Accepted => out.push(4),
        Reply::Known => out.push(5),
        Reply::NoInstance => out.push(6),
        Reply::Has(held) => out.extend([7, u8::from(*held)]),
        Reply::Bytes(bytes) => {
            out.push(8);
            out.extend(bytes);
        }
        Reply::NoJob => out.push(9),
        Reply::PastEnd => out.push(10),
        Reply::Up => out.push(11),
        Reply::Down => out.push(12),
        Reply::Never => out.push(13),
        Reply::Clock(now) => {
            out.push(14);
            out.extend(now.to_be_bytes());
        }
        Reply::Declined => out.push(15),
    }
    out
}

#[must_use]
pub fn reply_of(bytes: &[u8]) -> Option<Reply> {
    let mut fields = Fields(bytes);
    let reply = match fields.byte()? {
        0 => Reply::Started(fields.long()?),
        1 => Reply::Full,
        2 => {
            let mut rows = Vec::new();
            while !fields.0.is_empty() {
                rows.push((fields.long()?, fields.long()?));
            }
            Reply::Listed(rows)
        }
        3 => Reply::Stopped,
        4 => Reply::Accepted,
        5 => Reply::Known,
        6 => Reply::NoInstance,
        7 => Reply::Has(fields.byte()? == 1),
        8 => Reply::Bytes(fields.rest()),
        9 => Reply::NoJob,
        10 => Reply::PastEnd,
        11 => Reply::Up,
        12 => Reply::Down,
        13 => Reply::Never,
        14 => Reply::Clock(fields.long()?),
        15 => Reply::Declined,
        _ => return None,
    };
    fields.0.is_empty().then_some(reply)
}

fn send(stream: &mut UnixStream, body: &[u8]) -> Result<()> {
    let length = u32::try_from(body.len())
        .ok()
        .filter(|_| body.len() <= FRAME);
    let length = length.ok_or_else(|| Error::from(ErrorKind::InvalidInput))?;
    stream.write_all(&length.to_be_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn receive(stream: &mut UnixStream) -> Result<Vec<u8>> {
    let mut length = [0_u8; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if length > FRAME {
        return Err(Error::from(ErrorKind::InvalidData));
    }
    let mut body = vec![0_u8; length];
    stream.read_exact(&mut body)?;
    Ok(body)
}

/// How long the server holds a `Start` request: `ahead` before the backend takes it, so the instance stands at
/// the wait's end, and `behind` between the backend's answer and the reply, so the instance is listed while its
/// maker still waits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pace {
    pub ahead: Duration,
    pub behind: Duration,
}

fn answer(mut stream: UnixStream, line: &Line, bound: Duration, pace: Pace) {
    while let Ok(body) = receive(&mut stream) {
        let Some(ask) = ask_of(&body) else { break };
        let start = matches!(ask, Ask::Start { .. });
        if start {
            std::thread::sleep(pace.ahead);
        }
        let Ok(reply) = line.ask(ask, bound) else {
            break;
        };
        if start {
            std::thread::sleep(pace.behind);
        }
        if send(&mut stream, &reply_bytes(&reply)).is_err() {
            break;
        }
    }
}

pub fn serve(backend: &Backend, listener: UnixListener, bound: Duration) {
    serve_paced(backend, listener, bound, Pace::default());
}

/// Each connection has a thread of its own, so one connection's held `Start` delays no other connection.
pub fn serve_paced(backend: &Backend, listener: UnixListener, bound: Duration, pace: Pace) {
    let line = backend.line();
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let line = line.clone();
            std::thread::spawn(move || answer(stream, &line, bound, pace));
        }
    });
}

pub fn line(path: &Path) -> Result<Line> {
    let mut stream = UnixStream::connect(path)?;
    Ok(Line::through(move |ask| {
        send(&mut stream, &ask_bytes(&ask)).ok()?;
        reply_of(&receive(&mut stream).ok()?)
    }))
}
