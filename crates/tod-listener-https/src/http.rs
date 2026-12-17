use std::io::{self, BufRead};

/// The greatest length of a head in bytes, its closing empty line included.
pub const HEAD_BYTES: usize = 16 * 1024;

/// The greatest count of header lines in a head.
pub const HEADERS: usize = 64;

/// `Head` preserves headers in the order the peer sent them.
pub struct Head {
    method: String,
    target: String,
    headers: Vec<(String, Vec<u8>)>,
}

impl Head {
    #[must_use]
    pub fn method(&self) -> &str {
        &self.method
    }

    #[must_use]
    pub fn target(&self) -> &str {
        &self.target
    }

    /// Header names match in any ASCII case.
    pub fn values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a [u8]> + 'a {
        let named = self.headers.iter();
        named
            .filter(move |(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_slice())
    }
}

/// Each variant holds no byte of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadError {
    /// The incomplete head fills all [`HEAD_BYTES`] bytes.
    Long,
    /// The head holds more than [`HEADERS`] header lines.
    Many,
    Malformed,
    /// The stream ends inside the head.
    Ended,
    Stream(io::ErrorKind),
}

/// Consumes the head through its closing empty line. Any body bytes in the same buffered chunk stay in the
/// reader. Leading empty lines count toward [`HEAD_BYTES`].
///
/// # Errors
///
/// `read_head` returns [`HeadError`] if an incomplete head fills the buffer, the head exceeds [`HEADERS`]
/// header lines, the parser reports malformed input, the stream ends before the head is complete, or a read
/// fails with an error other than `io::ErrorKind::Interrupted`.
pub fn read_head(reader: &mut impl BufRead) -> Result<Head, HeadError> {
    let mut buffer = Vec::with_capacity(HEAD_BYTES);
    let (mut line, mut lead) = (0, 0);
    loop {
        let filled = buffer.len();
        if filled == HEAD_BYTES {
            return Err(HeadError::Long);
        }
        let chunk = match reader.fill_buf() {
            Ok([]) => return Err(HeadError::Ended),
            Ok(chunk) => &chunk[..chunk.len().min(HEAD_BYTES - filled)],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(HeadError::Ended);
            }
            Err(error) => return Err(HeadError::Stream(error.kind())),
        };
        for part in chunk.split_inclusive(|&byte| byte == b'\n') {
            buffer.extend_from_slice(part);
            if part.ends_with(b"\n") {
                let start = line;
                line = buffer.len();
                if matches!(&buffer[start..], b"\n" | b"\r\n") {
                    if start != lead {
                        break;
                    }
                    lead = line;
                }
            }
        }
        reader.consume(buffer.len() - filled);
        if line <= filled || matches!(&buffer[lead..], [] | [b'\r']) {
            continue;
        }
        let mut slots = [httparse::EMPTY_HEADER; HEADERS];
        let mut request = httparse::Request::new(&mut slots);
        match request.parse(&buffer[lead..]) {
            Ok(httparse::Status::Complete(_)) => {
                return Ok(Head {
                    method: request.method.unwrap_or_default().to_owned(),
                    target: request.path.unwrap_or_default().to_owned(),
                    headers: request
                        .headers
                        .iter()
                        .map(|header| (header.name.to_owned(), header.value.to_vec()))
                        .collect(),
                });
            }
            Ok(httparse::Status::Partial) => {}
            Err(httparse::Error::TooManyHeaders) => return Err(HeadError::Many),
            Err(_) => return Err(HeadError::Malformed),
        }
    }
}
