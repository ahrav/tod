//! The adapter and provider exchange one byte-encoded request and reply.
//!
//! A request is one header line and the text: `PUT <space> <doc> <wait> <len>` or `FIND <space> <limit> <from>
//! <len>`, with `space` and `doc` in hexadecimal. A reply is one header line, `<status> seq=<n> seen=<n>
//! shards=<ok>/<all> cut=<0|1> more=<0|1> docs=<count>`, and one line of hexadecimal for each document.

/// The provider gives at most `PAGE` documents in one reply.
pub const PAGE: usize = 5;
/// The provider's index has `SHARDS` parts.
pub const SHARDS: u8 = 4;
/// The provider limits each document's text to `MAX_TEXT` bytes.
pub const MAX_TEXT: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Put {
        space: Vec<u8>,
        doc: Vec<u8>,
        wait: bool,
        text: String,
    },
    Find {
        space: Vec<u8>,
        limit: u64,
        from: u64,
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reply {
    pub status: u16,
    pub seq: u64,
    pub seen: u64,
    pub shards_ok: u8,
    pub shards: u8,
    pub cut: bool,
    pub more: bool,
    pub docs: Vec<Vec<u8>>,
}

#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[must_use]
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let pair = |at: usize| u8::from_str_radix(&text[at..at + 2], 16).ok();
    (0..digits.len()).step_by(2).map(pair).collect()
}

impl Request {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let (head, text) = match self {
            Self::Put {
                space,
                doc,
                wait,
                text,
            } => {
                let wait = u8::from(*wait);
                let head = format!("PUT {} {} {wait} {}", hex(space), hex(doc), text.len());
                (head, text)
            }
            Self::Find {
                space,
                limit,
                from,
                text,
            } => {
                let head = format!("FIND {} {limit} {from} {}", hex(space), text.len());
                (head, text)
            }
        };
        [head.as_bytes(), b"\n", text.as_bytes()].concat()
    }

    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let split = bytes.iter().position(|&byte| byte == b'\n')?;
        let head = std::str::from_utf8(&bytes[..split]).ok()?;
        let text = std::str::from_utf8(&bytes[split + 1..]).ok()?.to_owned();
        let fields: Vec<&str> = head.split(' ').collect();
        let len: usize = fields.get(4)?.parse().ok()?;
        if fields.len() != 5 || len != text.len() {
            return None;
        }
        let space = unhex(fields[1])?;
        match fields[0] {
            "PUT" => Some(Self::Put {
                space,
                doc: unhex(fields[2])?,
                wait: fields[3] == "1",
                text,
            }),
            "FIND" => Some(Self::Find {
                space,
                limit: fields[2].parse().ok()?,
                from: fields[3].parse().ok()?,
                text,
            }),
            _ => None,
        }
    }
}

impl Reply {
    #[must_use]
    pub fn status(status: u16) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let (cut, more) = (u8::from(self.cut), u8::from(self.more));
        let mut text = format!(
            "{} seq={} seen={} shards={}/{} cut={cut} more={more} docs={}\n",
            self.status,
            self.seq,
            self.seen,
            self.shards_ok,
            self.shards,
            self.docs.len()
        );
        for doc in &self.docs {
            text.push_str(&hex(doc));
            text.push('\n');
        }
        text.into_bytes()
    }

    /// `decode` requires a newline-terminated UTF-8 reply with a valid header followed by exactly `docs`
    /// hexadecimal document lines.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.strip_suffix('\n')?.split('\n');
        let fields: Vec<&str> = lines.next()?.split(' ').collect();
        if fields.len() != 7 {
            return None;
        }
        let named = |at: usize, name: &str| fields[at].strip_prefix(name)?.strip_prefix('=');
        let flag = |at: usize, name: &str| match named(at, name)? {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        };
        let (shards_ok, shards) = named(3, "shards")?.split_once('/')?;
        let count: usize = named(6, "docs")?.parse().ok()?;
        let docs: Vec<Vec<u8>> = lines.map(unhex).collect::<Option<_>>()?;
        let reply = Self {
            status: fields[0].parse().ok()?,
            seq: named(1, "seq")?.parse().ok()?,
            seen: named(2, "seen")?.parse().ok()?,
            shards_ok: shards_ok.parse().ok()?,
            shards: shards.parse().ok()?,
            cut: flag(4, "cut")?,
            more: flag(5, "more")?,
            docs,
        };
        (reply.docs.len() == count).then_some(reply)
    }
}
