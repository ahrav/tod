//! The frame between the host and a run's child. Byte 0 is the kind: `REQUEST`, sent by the child, or `REPLY`,
//! sent by the host. Bytes 1 to 4 are the body's length, unsigned, least significant byte first. The body is the
//! `postcard` form of one `RunRequest` or one `RunReply`, at most `MAX_FRAME_BODY_LEN` bytes.
//!
//! The reader judges the kind and the length before it reads a body byte or makes a buffer of that length, and
//! it decodes the body to exactly one value that uses every byte.

use std::io::{self, Read};

use tod_core::run::{MAX_FRAME_BODY_LEN, RunReply, RunRequest};

pub const REQUEST: u8 = 1;
pub const REPLY: u8 = 2;
pub const HEADER_LEN: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Truncated,
    Kind(u8),
    Length(u32),
    Decode,
    Trailing,
    Encode,
}

/// `request_frame` returns `Fault::Encode` if serialization fails or the encoded body exceeds
/// `MAX_FRAME_BODY_LEN` bytes.
pub fn request_frame(request: &RunRequest) -> Result<Vec<u8>, Fault> {
    frame(REQUEST, postcard::to_allocvec(request))
}

/// `reply_frame` returns `Fault::Encode` if serialization fails or the encoded body exceeds `MAX_FRAME_BODY_LEN`
/// bytes.
pub fn reply_frame(reply: &RunReply) -> Result<Vec<u8>, Fault> {
    frame(REPLY, postcard::to_allocvec(reply))
}

/// `read_request` returns `Ok(None)` if the stream ends before the frame's first byte.
pub fn read_request(input: &mut impl Read) -> Result<Option<RunRequest>, Fault> {
    let Some(body) = read_body(input, REQUEST)? else {
        return Ok(None);
    };
    strict(postcard::take_from_bytes(&body)).map(Some)
}

/// `read_reply` returns `Ok(None)` if the stream ends before the frame's first byte.
pub fn read_reply(input: &mut impl Read) -> Result<Option<RunReply>, Fault> {
    let Some(body) = read_body(input, REPLY)? else {
        return Ok(None);
    };
    strict(postcard::take_from_bytes(&body)).map(Some)
}

fn frame(kind: u8, body: postcard::Result<Vec<u8>>) -> Result<Vec<u8>, Fault> {
    let body = body.map_err(|_| Fault::Encode)?;
    if body.len() > MAX_FRAME_BODY_LEN {
        return Err(Fault::Encode);
    }
    let len = u32::try_from(body.len()).map_err(|_| Fault::Encode)?;
    let mut frame = Vec::with_capacity(HEADER_LEN + body.len());
    frame.push(kind);
    frame.extend_from_slice(&len.to_le_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

fn strict<T>(taken: postcard::Result<(T, &[u8])>) -> Result<T, Fault> {
    match taken {
        Ok((value, [])) => Ok(value),
        Ok(_) => Err(Fault::Trailing),
        Err(_) => Err(Fault::Decode),
    }
}

/// A read error counts as the end of the stream at the byte where it stands.
fn read_body(input: &mut impl Read, kind: u8) -> Result<Option<Vec<u8>>, Fault> {
    let mut header = [0; HEADER_LEN];
    let mut filled = 0;
    while filled < HEADER_LEN {
        match input.read(&mut header[filled..]) {
            Ok(read) if read > 0 => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            _ if filled == 0 => return Ok(None),
            _ => return Err(Fault::Truncated),
        }
    }
    if header[0] != kind {
        return Err(Fault::Kind(header[0]));
    }
    let len = u32::from_le_bytes([header[1], header[2], header[3], header[4]]);
    let size = usize::try_from(len)
        .ok()
        .filter(|size| *size <= MAX_FRAME_BODY_LEN)
        .ok_or(Fault::Length(len))?;
    let mut body = vec![0; size];
    input.read_exact(&mut body).map_err(|_| Fault::Truncated)?;
    Ok(Some(body))
}

#[cfg(test)]
mod tests {
    use std::io::{self, Read};

    use super::{Fault, HEADER_LEN, read_reply, read_request, reply_frame, request_frame};
    use tod_core::run::{MAX_FRAME_BODY_LEN, RunReply, RunRequest};

    /// Gives the header and fails every read past it.
    struct HeaderOnly([u8; HEADER_LEN], usize);

    impl Read for HeaderOnly {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let rest = &self.0[self.1..];
            if rest.is_empty() {
                return Err(io::Error::other("a read past the header"));
            }
            let len = rest.len().min(buf.len());
            buf[..len].copy_from_slice(&rest[..len]);
            self.1 += len;
            Ok(len)
        }
    }

    fn model(body: usize) -> RunReply {
        RunReply::Model(vec![0; body - 4])
    }

    #[test]
    fn the_bound_is_legal_and_one_over_it_is_refused() {
        let frame = reply_frame(&model(MAX_FRAME_BODY_LEN)).expect("a body at the bound encodes");
        assert_eq!(frame.len(), HEADER_LEN + MAX_FRAME_BODY_LEN);
        assert_eq!(
            read_reply(&mut &frame[..]),
            Ok(Some(model(MAX_FRAME_BODY_LEN)))
        );
        assert_eq!(
            reply_frame(&model(MAX_FRAME_BODY_LEN + 1)),
            Err(Fault::Encode)
        );
        let request = RunRequest::ModelCall(vec![0; MAX_FRAME_BODY_LEN - 4]);
        let frame = request_frame(&request).expect("a request at the bound encodes");
        assert_eq!(read_request(&mut &frame[..]), Ok(Some(request)));
        let over = u32::try_from(MAX_FRAME_BODY_LEN + 1).expect("the bound fits 32 bits");
        let [a, b, c, d] = over.to_le_bytes();
        assert_eq!(
            read_request(&mut HeaderOnly([1, a, b, c, d], 0)),
            Err(Fault::Length(over))
        );
        assert_eq!(read_request(&mut &[1, 0, 0, 0, 0][..]), Err(Fault::Decode));
    }

    #[test]
    fn a_model_call_frame_has_its_pinned_bytes() {
        let request = RunRequest::ModelCall(vec![7]);
        let bytes = [1, 3, 0, 0, 0, 7, 1, 7];
        assert_eq!(request_frame(&request), Ok(bytes.to_vec()));
        assert_eq!(read_request(&mut &bytes[..]), Ok(Some(request)));
    }
}
