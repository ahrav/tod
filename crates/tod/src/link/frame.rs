use std::io::{self, Read, Write};
use std::ops::RangeInclusive;

use super::TurnEnd;

pub const BODY_MAX: usize = tod_core::run::MAX_FRAME_BODY_LEN - 4;
pub const DOCUMENT_MAX: usize = 65_536;
pub const NAMES_MAX: usize = 256;

const CALL: u8 = 1;
const END: u8 = 2;
const ANSWER: u8 = 3;
const NAMES: u8 = 4;

const ENDS: [TurnEnd; 6] = [
    TurnEnd::Failed,
    TurnEnd::EndTurn,
    TurnEnd::MaxTokens,
    TurnEnd::MaxTurnRequests,
    TurnEnd::Refusal,
    TurnEnd::Cancelled,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkFrame {
    Call(Vec<u8>),
    End(TurnEnd, Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameFault {
    Kind,
    Bound,
    Cut,
    End,
}

pub fn write_call(output: &mut impl Write, body: &[u8]) -> io::Result<()> {
    write(output, CALL, body)
}

pub fn write_end(output: &mut impl Write, end: TurnEnd, document: &[u8]) -> io::Result<()> {
    output.write_all(&end_header(end, document)?)?;
    output.write_all(document)?;
    output.flush()
}

fn end_header(end: TurnEnd, document: &[u8]) -> io::Result<[u8; 6]> {
    let length = u32::try_from(document.len())
        .ok()
        .and_then(|n| n.checked_add(1))
        .ok_or(io::ErrorKind::InvalidInput)?;
    let [kind, a, b, c, d] = header(END, length);
    Ok([kind, a, b, c, d, end as u8])
}

#[cfg(all(
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]
pub(super) fn write_end_prefix(
    output: &mut impl Write,
    end: TurnEnd,
    document: &[u8],
) -> io::Result<u8> {
    let head = end_header(end, document)?;
    if let Some((&last, prefix)) = document.split_last() {
        output.write_all(&head)?;
        output.write_all(prefix)?;
        Ok(last)
    } else {
        output.write_all(&head[..5])?;
        Ok(end as u8)
    }
}

pub fn write_answer(output: &mut impl Write, body: &[u8]) -> io::Result<()> {
    write(output, ANSWER, body)
}

pub fn write_names(output: &mut impl Write, names: &[u8]) -> io::Result<()> {
    write(output, NAMES, names)
}

pub fn read_names(input: &mut impl Read) -> Result<Vec<u8>, FrameFault> {
    let bounds = |kind| (kind == NAMES).then_some(1..=NAMES_MAX);
    read(input, bounds).map(|(_, names)| names)
}

pub fn read_link(input: &mut impl Read) -> Result<LinkFrame, FrameFault> {
    let (kind, body) = read(input, |kind| match kind {
        CALL => Some(1..=BODY_MAX),
        END => Some(1..=DOCUMENT_MAX + 1),
        _ => None,
    })?;
    if kind == CALL {
        return Ok(LinkFrame::Call(body));
    }
    let (first, document) = body.split_first().ok_or(FrameFault::Bound)?;
    let end = ENDS.into_iter().find(|end| *end as u8 == *first);
    Ok(LinkFrame::End(
        end.ok_or(FrameFault::End)?,
        document.to_vec(),
    ))
}

pub fn read_answer(input: &mut impl Read) -> Result<Vec<u8>, FrameFault> {
    let bounds = |kind| (kind == ANSWER).then_some(0..=BODY_MAX);
    read(input, bounds).map(|(_, body)| body)
}

fn header(kind: u8, length: u32) -> [u8; 5] {
    let [a, b, c, d] = length.to_le_bytes();
    [kind, a, b, c, d]
}

fn write(output: &mut impl Write, kind: u8, body: &[u8]) -> io::Result<()> {
    let length = u32::try_from(body.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    output.write_all(&header(kind, length))?;
    output.write_all(body)?;
    output.flush()
}

fn read(
    input: &mut impl Read,
    bounds: impl Fn(u8) -> Option<RangeInclusive<usize>>,
) -> Result<(u8, Vec<u8>), FrameFault> {
    let mut header = [0; 5];
    input.read_exact(&mut header).map_err(|_| FrameFault::Cut)?;
    let [kind, length @ ..] = header;
    let bounds = bounds(kind).ok_or(FrameFault::Kind)?;
    let length = usize::try_from(u32::from_le_bytes(length)).ok();
    let length = length.filter(|length| bounds.contains(length));
    let mut body = vec![0; length.ok_or(FrameFault::Bound)?];
    input.read_exact(&mut body).map_err(|_| FrameFault::Cut)?;
    Ok((kind, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_is_read_inside_its_bound_and_refused_from_its_header_outside() {
        let link = |bytes: &[u8]| read_link(&mut &*bytes);
        for length in [1, BODY_MAX] {
            let (body, mut frame) = (vec![7; length], Vec::new());
            write_call(&mut frame, &body).expect("a call frame");
            assert!(link(&frame) == Ok(LinkFrame::Call(body)), "call {length}");
        }
        for length in [0, DOCUMENT_MAX] {
            let (document, mut frame) = (vec![7; length], Vec::new());
            write_end(&mut frame, TurnEnd::EndTurn, &document).expect("an end frame");
            let expected = LinkFrame::End(TurnEnd::EndTurn, document);
            assert!(link(&frame) == Ok(expected), "end {length} + 1");
        }
        for length in [0, BODY_MAX] {
            let (body, mut frame) = (vec![7; length], Vec::new());
            write_answer(&mut frame, &body).expect("an answer frame");
            assert!(read_answer(&mut &*frame) == Ok(body), "answer {length}");
        }
        let literal = |write: fn(&mut Vec<u8>, &[u8]) -> io::Result<()>| {
            let mut frame = Vec::new();
            write(&mut frame, b"ab").expect("a frame");
            frame
        };
        assert_eq!(literal(write_call), b"\x01\x02\x00\x00\x00ab");
        assert_eq!(literal(write_answer), b"\x03\x02\x00\x00\x00ab");
        let alone = |kind: u8, length: usize| {
            let length = u32::try_from(length).expect("a length of 32 bits");
            header(kind, length)
        };
        for (kind, length) in [
            (CALL, 0),
            (CALL, BODY_MAX + 1),
            (END, 0),
            (END, DOCUMENT_MAX + 2),
        ] {
            let read = link(&alone(kind, length));
            assert_eq!(read, Err(FrameFault::Bound), "kind {kind}, {length}");
        }
        let read = read_answer(&mut &alone(ANSWER, BODY_MAX + 1)[..]);
        assert_eq!(read, Err(FrameFault::Bound), "answer past the bound");
        for kind in [4, ANSWER] {
            let frame = [&alone(kind, 1)[..], b"x"].concat();
            assert_eq!(link(&frame), Err(FrameFault::Kind), "kind {kind}");
        }
        for kind in [CALL, END, 4] {
            let frame = [&alone(kind, 1)[..], &[1]].concat();
            let read = read_answer(&mut &*frame);
            assert_eq!(read, Err(FrameFault::Kind), "an answer of kind {kind}");
        }
        assert_eq!(link(&alone(CALL, 1)[..4]), Err(FrameFault::Cut), "header");
        let cut = [&alone(CALL, 2)[..], b"x"].concat();
        assert_eq!(link(&cut), Err(FrameFault::Cut), "body");
    }

    #[test]
    fn each_of_the_six_ends_reads_as_itself_and_a_seventh_byte_is_refused() {
        for (byte, end) in [
            (0, TurnEnd::Failed),
            (1, TurnEnd::EndTurn),
            (2, TurnEnd::MaxTokens),
            (3, TurnEnd::MaxTurnRequests),
            (4, TurnEnd::Refusal),
            (5, TurnEnd::Cancelled),
        ] {
            let mut frame = Vec::new();
            write_end(&mut frame, end, b"{}").expect("an end frame");
            assert_eq!(frame, [2, 3, 0, 0, 0, byte, b'{', b'}'], "{end:?}");
            let expected = LinkFrame::End(end, b"{}".to_vec());
            assert_eq!(read_link(&mut &*frame), Ok(expected));
        }
        let seventh = [&header(END, 1)[..], &[6]].concat();
        assert_eq!(read_link(&mut &*seventh), Err(FrameFault::End));
    }
}
