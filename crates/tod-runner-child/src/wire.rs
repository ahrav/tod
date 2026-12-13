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
/// The kind byte and the four length bytes.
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
    postcard::serialize_with_flavor(request, Capped::new(REQUEST)).map_err(|_| Fault::Encode)
}

/// `reply_frame` returns `Fault::Encode` if serialization fails or the encoded body exceeds `MAX_FRAME_BODY_LEN`
/// bytes.
pub fn reply_frame(reply: &RunReply) -> Result<Vec<u8>, Fault> {
    postcard::serialize_with_flavor(reply, Capped::new(REPLY)).map_err(|_| Fault::Encode)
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

/// `Capped` holds the five header bytes, then the body. It rejects a write that would exceed `MAX_FRAME_BODY_LEN`
/// body bytes before reserving space, and `finalize` writes the body's length into the header.
struct Capped(Vec<u8>);

impl Capped {
    fn new(kind: u8) -> Self {
        let mut frame = Vec::with_capacity(HEADER_LEN);
        frame.extend_from_slice(&[kind, 0, 0, 0, 0]);
        Self(frame)
    }
}

impl postcard::ser_flavors::Flavor for Capped {
    type Output = Vec<u8>;

    fn try_extend(&mut self, data: &[u8]) -> postcard::Result<()> {
        let full = HEADER_LEN + MAX_FRAME_BODY_LEN;
        let needed = self.0.len() + data.len();
        if needed > full {
            return Err(postcard::Error::SerializeBufferFull);
        }
        if needed > self.0.capacity() {
            let target = (self.0.capacity() * 2).clamp(needed, full);
            self.0.reserve_exact(target - self.0.len());
        }
        self.0.extend_from_slice(data);
        Ok(())
    }

    fn try_push(&mut self, data: u8) -> postcard::Result<()> {
        self.try_extend(&[data])
    }

    fn finalize(mut self) -> postcard::Result<Vec<u8>> {
        let len = u32::try_from(self.0.len() - HEADER_LEN)
            .map_err(|_| postcard::Error::SerializeBufferFull)?;
        self.0[1..HEADER_LEN].copy_from_slice(&len.to_le_bytes());
        Ok(self.0)
    }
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
    use std::io::{self, Cursor, Read};

    use super::{Capped, Fault, HEADER_LEN, read_reply, read_request, reply_frame, request_frame};
    use postcard::ser_flavors::Flavor;
    use tod_core::ports::record_store::Record;
    use tod_core::records::{
        self, CompartmentId, EventId, SchemaVersion, ScopeId, Serves, Statement, Task, TaskId,
        Timestamp,
    };
    use tod_core::run::{MAX_FRAME_BODY_LEN, RunReply, RunRequest};
    use tod_core::verbs::{Question, WakeContext};

    /// `Trickle` exercises `read_request`'s handling of short reads and `Interrupted` retries. It gives its
    /// bytes one a read, each behind one `Interrupted`, then its end once: the end of its stream, or the error
    /// `BrokenPipe` where `fails` is set. A read behind that end panics.
    struct Trickle<'a> {
        bytes: &'a [u8],
        interrupt: bool,
        fails: bool,
        ended: bool,
    }

    impl<'a> Trickle<'a> {
        fn new(bytes: &'a [u8]) -> Self {
            Self {
                bytes,
                interrupt: false,
                fails: false,
                ended: false,
            }
        }

        fn failing(bytes: &'a [u8]) -> Self {
            Self {
                fails: true,
                ..Self::new(bytes)
            }
        }
    }

    impl Read for Trickle<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.interrupt = !self.interrupt;
            if self.interrupt {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let Some((first, rest)) = self.bytes.split_first() else {
                assert!(!self.ended, "the reader reads on behind its stream's end");
                self.ended = true;
                return if self.fails {
                    Err(io::ErrorKind::BrokenPipe.into())
                } else {
                    Ok(0)
                };
            };
            buf[0] = *first;
            self.bytes = rest;
            Ok(1)
        }
    }

    fn judged(header: [u8; HEADER_LEN]) -> (Result<Option<RunRequest>, Fault>, u64) {
        let mut bytes = header.to_vec();
        bytes.extend_from_slice(&[0; 16]);
        let mut input = Cursor::new(bytes);
        (read_request(&mut input), input.position())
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
            judged([1, a, b, c, d]),
            (Err(Fault::Length(over)), 5),
            "a length over the bound is refused from the header alone"
        );
        for kind in [0, 2] {
            assert_eq!(
                judged([kind, 16, 0, 0, 0]),
                (Err(Fault::Kind(kind)), 5),
                "a wrong kind is refused from the header alone"
            );
        }
        assert_eq!(read_request(&mut &[1, 0, 0, 0, 0][..]), Err(Fault::Decode));
    }

    #[test]
    fn a_capped_frame_refuses_a_byte_past_the_bound_within_its_bound() {
        let mut frame = Capped::new(2);
        for _ in 0..MAX_FRAME_BODY_LEN / 4096 {
            frame
                .try_extend(&[0; 4096])
                .expect("a body up to the bound");
        }
        frame
            .try_extend(&[0; MAX_FRAME_BODY_LEN % 4096])
            .expect("a body at the bound");
        assert_eq!(
            frame.try_push(0),
            Err(postcard::Error::SerializeBufferFull),
            "one byte past the bound is refused"
        );
        assert!(
            frame.0.capacity() <= HEADER_LEN + MAX_FRAME_BODY_LEN,
            "the buffer never grows past one frame: {}",
            frame.0.capacity()
        );
        let over = RunReply::Model(vec![0; 4 * MAX_FRAME_BODY_LEN]);
        assert_eq!(reply_frame(&over), Err(Fault::Encode));
    }

    #[test]
    fn a_frame_read_in_pieces_with_interruptions_decodes() {
        let frame = [1, 3, 0, 0, 0, 7, 1, 7];
        assert_eq!(
            read_request(&mut Trickle::new(&frame)),
            Ok(Some(RunRequest::ModelCall(vec![7])))
        );
        assert_eq!(read_request(&mut Trickle::new(&[])), Ok(None));
        assert_eq!(
            read_request(&mut Trickle::failing(&[])),
            Ok(None),
            "a read error ahead of a frame's first byte counts as the stream's end"
        );
        for cut in 1..frame.len() {
            assert_eq!(
                read_request(&mut Trickle::new(&frame[..cut])),
                Err(Fault::Truncated),
                "a frame cut after {cut} bytes"
            );
            assert_eq!(
                read_request(&mut Trickle::failing(&frame[..cut])),
                Err(Fault::Truncated),
                "a read error after {cut} bytes of a frame"
            );
        }
        let trailing = [1, 4, 0, 0, 0, 7, 1, 7, 0];
        assert_eq!(
            read_request(&mut Trickle::new(&trailing)),
            Err(Fault::Trailing)
        );
    }

    #[test]
    fn a_model_call_frame_has_its_pinned_bytes() {
        let request = RunRequest::ModelCall(vec![7]);
        let bytes = [1, 3, 0, 0, 0, 7, 1, 7];
        assert_eq!(request_frame(&request), Ok(bytes.to_vec()));
        assert_eq!(read_request(&mut &bytes[..]), Ok(Some(request)));
        let reply = [2, 1, 0, 0, 0, 2];
        assert_eq!(reply_frame(&RunReply::Stepped), Ok(reply.to_vec()));
        assert_eq!(read_reply(&mut &reply[..]), Ok(Some(RunReply::Stepped)));
    }

    /// A task row whose schema version `records::encode` refuses.
    fn later_task() -> Task {
        let at = Timestamp::from_millis;
        let scope = ScopeId::mint(at(1), 1).expect("a time inside the id range");
        let id = TaskId::mint(at(2), 2).expect("a time inside the id range");
        let mut task = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at(3));
        task.schema_version = SchemaVersion::new(2).expect("a version");
        task
    }

    #[test]
    fn a_wake_context_crosses_in_the_derived_form_and_a_record_in_the_stored_form() {
        let task = later_task();
        assert!(
            records::encode(&Record::Task(task.clone())).is_err(),
            "the stored form refuses a task row of another schema version"
        );
        assert_eq!(
            reply_frame(&RunReply::Record(Record::Task(task.clone()))),
            Err(Fault::Encode),
            "a Record reply crosses in the stored form, so the refused row fails the encode"
        );
        let context = |events| {
            RunReply::WakeContext(WakeContext::new(
                task.clone(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                events,
            ))
        };
        let whole = context(Vec::new());
        let frame = reply_frame(&whole).expect("a wake context's rows cross in the derived form");
        assert_eq!(
            read_reply(&mut &frame[..]),
            Ok(Some(whole)),
            "the row that the stored form refuses crosses whole inside a wake context"
        );
        let event =
            EventId::mint(Timestamp::from_millis(4), 4).expect("a time inside the id range");
        assert_eq!(
            reply_frame(&context(vec![event; MAX_FRAME_BODY_LEN / 16 + 1])),
            Err(Fault::Encode),
            "a wake context whose rows pass the frame bound fails the encode"
        );
    }

    /// The frame of an `AskPerson` request with `text`, written field by field: the request kind 6, then the
    /// text's length and bytes.
    fn question_frame(text: &str) -> Vec<u8> {
        let body = postcard::to_allocvec(&(6_u8, text)).expect("a kind and a text encode");
        let len = u32::try_from(body.len()).expect("a body length fits 32 bits");
        let mut frame = vec![super::REQUEST];
        frame.extend_from_slice(&len.to_le_bytes());
        frame.extend_from_slice(&body);
        frame
    }

    #[test]
    fn a_question_whose_text_its_type_refuses_is_a_decode_fault() {
        let longest = "q".repeat(Statement::MAX_LEN);
        let asked = |text: &str| {
            RunRequest::AskPerson(Question::new(
                Statement::new(text).expect("a text in bounds"),
            ))
        };
        for text in ["q", &longest] {
            assert_eq!(
                read_request(&mut &question_frame(text)[..]),
                Ok(Some(asked(text))),
                "a question of {} bytes decodes",
                text.len()
            );
        }
        for text in ["", &format!("{longest}q")] {
            assert_eq!(
                read_request(&mut &question_frame(text)[..]),
                Err(Fault::Decode),
                "a question of {} bytes is a decode fault",
                text.len()
            );
        }
    }
}
