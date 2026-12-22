//! `Remote` sends each `Query` to a source process over a Unix socket, one connection a request.

use std::io::{Read as _, Write as _};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use crate::source::{Asks, Mode, Query, Reply, Row};

#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::from("-");
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[must_use]
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if text == "-" {
        return Some(Vec::new());
    }
    let pairs = text.as_bytes().chunks(2);
    let byte = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
    pairs.map(byte).collect()
}

fn bound(value: Option<u64>) -> String {
    value.map_or_else(|| String::from("-"), |value| value.to_string())
}

fn unbound(text: &str) -> Option<Option<u64>> {
    if text == "-" {
        return Some(None);
    }
    text.parse().ok().map(Some)
}

#[must_use]
pub fn query_line(query: &Query) -> String {
    let (from, to) = query
        .span
        .map_or((None, None), |(from, to)| (Some(from), Some(to)));
    let (name, prefix) = (hex(query.name.as_bytes()), u8::from(query.prefix));
    format!("query {name} {prefix} {} {}\n", bound(from), bound(to))
}

#[must_use]
pub fn query_of(words: &[&str]) -> Option<Query> {
    let [name, prefix, from, to] = words else {
        return None;
    };
    let name = String::from_utf8(unhex(name)?).ok()?;
    let span = unbound(from)?.zip(unbound(to)?);
    Some(Query {
        name,
        prefix: *prefix == "1",
        span,
    })
}

#[must_use]
pub fn reply_text(reply: &Reply) -> String {
    let Reply::Rows {
        rows,
        etag,
        held,
        lagging,
        through,
        truncated,
    } = reply
    else {
        let word = match reply {
            Reply::Forbidden => "forbidden",
            Reply::NoSuchResource => "missing",
            Reply::Garbled | Reply::Rows { .. } => "garbled",
            Reply::NoRoute => "noroute",
        };
        return format!("{word}\n");
    };
    let (lagging, truncated) = (u8::from(*lagging), u8::from(*truncated));
    let through = bound(*through);
    let mut text = format!(
        "rows {etag} {held} {lagging} {through} {truncated} {}\n",
        rows.len()
    );
    for row in rows {
        text += &format!("{} {} {}\n", row.at, row.serial, hex(&row.body));
    }
    text
}

#[must_use]
pub fn reply_of(text: &str) -> Option<Reply> {
    let mut lines = text.lines();
    let head: Vec<&str> = lines.next()?.split(' ').collect();
    match head.as_slice() {
        ["forbidden"] => Some(Reply::Forbidden),
        ["missing"] => Some(Reply::NoSuchResource),
        ["noroute"] => Some(Reply::NoRoute),
        ["rows", etag, held, lagging, through, truncated, count] => {
            let count: usize = count.parse().ok()?;
            let row = |line: &str| {
                let mut words = line.split(' ');
                let (at, serial) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?);
                let body = unhex(words.next()?)?;
                Some(Row { at, serial, body })
            };
            let rows: Vec<Row> = lines.map(row).collect::<Option<_>>()?;
            (rows.len() == count).then_some(Reply::Rows {
                rows,
                etag: (*etag).to_owned(),
                held: held.parse().ok()?,
                lagging: *lagging == "1",
                through: unbound(through)?,
                truncated: *truncated == "1",
            })
        }
        _ => None,
    }
}

pub struct Remote {
    path: PathBuf,
    wait: Option<Duration>,
    /// When `own` is true, `wait` contains a duration.
    own: bool,
}

impl Remote {
    #[must_use]
    pub const fn new(path: PathBuf, wait: Option<Duration>) -> Self {
        let own = false;
        Self { path, wait, own }
    }

    #[must_use]
    pub const fn with_a_timer(path: PathBuf, wait: Duration) -> Self {
        let (wait, own) = (Some(wait), true);
        Self { path, wait, own }
    }

    fn timed(&self, line: &str, wait: Duration) -> Option<String> {
        let mut stream = UnixStream::connect(&self.path).ok()?;
        stream.write_all(line.as_bytes()).ok()?;
        let mut reader = stream.try_clone().ok()?;
        let (told, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let mut text = String::new();
            let read = reader.read_to_string(&mut text).ok().map(|_| text);
            told.send(read)
        });
        let reply = heard.recv_timeout(wait);
        if reply.is_err() {
            let _ = stream.shutdown(Shutdown::Both);
        }
        reply.ok().flatten()
    }

    fn send(&self, line: &str, wait: Option<Duration>) -> Option<String> {
        let mut stream = UnixStream::connect(&self.path).ok()?;
        stream.set_read_timeout(wait).ok()?;
        stream.write_all(line.as_bytes()).ok()?;
        let mut text = String::new();
        stream.read_to_string(&mut text).ok()?;
        Some(text)
    }

    fn told(&self, line: &str) -> String {
        let text = self.send(line, Some(Duration::from_secs(5)));
        text.expect("the source process answers a control")
    }

    fn count(&self, line: &str) -> u64 {
        let text = self.told(line);
        text.trim().parse().expect("the source process counts")
    }

    #[must_use]
    pub fn up(&self) -> bool {
        self.send("queries\n", Some(Duration::from_secs(1)))
            .is_some()
    }

    pub fn write(&self, name: &str, at: u64, body: &[u8]) {
        self.told(&format!(
            "write {} {at} {}\n",
            hex(name.as_bytes()),
            hex(body)
        ));
    }

    pub fn set(&self, mode: Mode) {
        let word = match mode {
            Mode::Up => "up",
            Mode::Refuses => "refuses",
            Mode::Down => "down",
            Mode::Garbled => "garbled",
            Mode::Cut => "cut",
            Mode::Lagging => "lagging",
            Mode::CutAndLagging => "cutlagging",
        };
        self.told(&format!("mode {word}\n"));
    }

    pub fn delay(&self, millis: u64) {
        self.told(&format!("delay {millis}\n"));
    }

    pub fn hold(&self) {
        self.told("hold\n");
    }

    pub fn hold_only(&self, name: &str) {
        self.told(&format!("holdname {}\n", hex(name.as_bytes())));
    }

    pub fn release(&self) {
        self.told("release\n");
    }

    pub fn stop(&self) {
        let _ = self.send("stop\n", Some(Duration::from_secs(1)));
    }

    #[must_use]
    pub fn waiting(&self) -> u64 {
        self.count("waiting\n")
    }

    #[must_use]
    pub fn queries(&self) -> u64 {
        self.count("queries\n")
    }
}

impl Asks for Remote {
    fn ask(&self, query: &Query) -> Reply {
        let line = query_line(query);
        let told = match self.wait {
            Some(wait) if self.own => self.timed(&line, wait),
            wait => self.send(&line, wait),
        };
        let Some(text) = told else {
            return Reply::NoRoute;
        };
        reply_of(&text).unwrap_or(Reply::Garbled)
    }
}
