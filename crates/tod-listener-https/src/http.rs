use std::io::{self, Read};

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

/// Each read asks for at most the room left in a buffer of [`HEAD_BYTES`], and the read that completes the
/// head is the last. `read_head` returns the head and any trailing bytes from that read. `read_head` invokes the
/// parser when a read contains a line feed and bytes remain after the leading empty lines. A leading empty line
/// can supply the line feed.
///
/// # Errors
///
/// `read_head` returns [`HeadError`] if an incomplete head fills the buffer, the head exceeds [`HEADERS`]
/// header lines, the parser reports malformed input, the stream ends before the head is complete, or a read
/// fails with an error other than `io::ErrorKind::Interrupted`.
pub fn read_head(reader: &mut impl Read) -> Result<(Head, Vec<u8>), HeadError> {
    let mut buffer = vec![0; HEAD_BYTES];
    let (mut filled, mut lead) = (0, 0);
    loop {
        if filled == HEAD_BYTES {
            return Err(HeadError::Long);
        }
        let read = match reader.read(&mut buffer[filled..]) {
            Ok(0) => return Err(HeadError::Ended),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(HeadError::Ended);
            }
            Err(error) => return Err(HeadError::Stream(error.kind())),
        };
        let line_ended = buffer[filled..filled + read].contains(&b'\n');
        filled += read;
        while let [b'\n', ..] | [b'\r', b'\n', ..] = &buffer[lead..filled] {
            lead += if buffer[lead] == b'\n' { 1 } else { 2 };
        }
        if !line_ended || matches!(&buffer[lead..filled], [] | [b'\r']) {
            continue;
        }
        let mut slots = [httparse::EMPTY_HEADER; HEADERS];
        let mut request = httparse::Request::new(&mut slots);
        match request.parse(&buffer[..filled]) {
            Ok(httparse::Status::Complete(end)) => {
                let head = Head {
                    method: request.method.unwrap_or_default().to_owned(),
                    target: request.path.unwrap_or_default().to_owned(),
                    headers: request
                        .headers
                        .iter()
                        .map(|header| (header.name.to_owned(), header.value.to_vec()))
                        .collect(),
                };
                return Ok((head, buffer[end..filled].to_vec()));
            }
            Ok(httparse::Status::Partial) => {}
            Err(httparse::Error::TooManyHeaders) => return Err(HeadError::Many),
            Err(_) => return Err(HeadError::Malformed),
        }
    }
}
