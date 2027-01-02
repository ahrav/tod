use std::io::{self, Read, Write};
use std::ops::RangeInclusive;

use super::{ProgramEnd, TurnEnd};

pub const BODY_MAX: usize = tod_core::run::MAX_FRAME_BODY_LEN - 4;
pub const DOCUMENT_MAX: usize = 65_536;
/// The most bytes of the program's error stream that a failed turn's frame holds.
pub const WORDS_MAX: usize = 2_048;
const NAMES_MAX: usize = 256;

const CALL: u8 = 1;
const END: u8 = 2;
const ANSWER: u8 = 3;
const NAMES: u8 = 4;
const FAILED: u8 = 5;

/// The bytes of a failed turn's body ahead of its words: the kind of end, then the status or the signal.
const ENDED: usize = 5;

/// The highest signal that ends a process: Linux numbers 127 of them on MIPS, where a wait tells no end by the last.
const SIGNAL_MAX: i32 = if cfg!(any(
    target_arch = "mips",
    target_arch = "mips32r6",
    target_arch = "mips64",
    target_arch = "mips64r6"
)) {
    126
} else {
    64
};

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
    Failed { ended: ProgramEnd, words: Vec<u8> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameFault {
    Kind,
    Bound,
    Cut,
    /// An end byte that is none of the six, or a kind and number of a program's end that no child can have.
    End,
    /// A frame of kind `FAILED` whose length or body ends early or does not read.
    FailedCut,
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

pub fn write_failed(output: &mut impl Write, ended: ProgramEnd, words: &[u8]) -> io::Result<()> {
    let (kind, number) = match ended {
        ProgramEnd::Exit(status) => (0, status),
        ProgramEnd::Signal(signal) => (1, signal),
        ProgramEnd::Killed => (2, 0),
    };
    if words.len() > WORDS_MAX {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    output.write_all(&header(FAILED, (ENDED + words.len()) as u32))?;
    output.write_all(&[kind])?;
    output.write_all(&number.to_le_bytes())?;
    output.write_all(words)?;
    output.flush()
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
        FAILED => Some(ENDED..=ENDED + WORDS_MAX),
        _ => None,
    })?;
    if kind == CALL {
        return Ok(LinkFrame::Call(body));
    }
    if kind == FAILED {
        return failed(&body);
    }
    let (first, document) = body.split_first().ok_or(FrameFault::Bound)?;
    let end = ENDS.into_iter().find(|end| *end as u8 == *first);
    Ok(LinkFrame::End(
        end.ok_or(FrameFault::End)?,
        document.to_vec(),
    ))
}

fn failed(body: &[u8]) -> Result<LinkFrame, FrameFault> {
    let (&[kind, ref number @ ..], words) =
        body.split_first_chunk::<ENDED>().ok_or(FrameFault::Bound)?;
    let ended = match (kind, i32::from_le_bytes(*number)) {
        (0, status @ 0..=255) => ProgramEnd::Exit(status),
        (1, signal @ 1..=SIGNAL_MAX) => ProgramEnd::Signal(signal),
        (2, 0) => ProgramEnd::Killed,
        _ => return Err(FrameFault::End),
    };
    let words = words.to_vec();
    Ok(LinkFrame::Failed { ended, words })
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
    let (mut kind, mut length) = ([0], [0; 4]);
    input.read_exact(&mut kind).map_err(|_| FrameFault::Cut)?;
    let [kind] = kind;
    let cut = |_| match kind {
        FAILED => FrameFault::FailedCut,
        _ => FrameFault::Cut,
    };
    input.read_exact(&mut length).map_err(cut)?;
    let bounds = bounds(kind).ok_or(FrameFault::Kind)?;
    let length = usize::try_from(u32::from_le_bytes(length)).ok();
    let length = length.filter(|length| bounds.contains(length));
    let mut body = vec![0; length.ok_or(FrameFault::Bound)?];
    input.read_exact(&mut body).map_err(cut)?;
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
            (FAILED, ENDED - 1),
            (FAILED, ENDED + WORDS_MAX + 1),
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

    #[test]
    fn each_of_the_three_ends_of_a_program_reads_as_itself_and_a_fourth_is_refused() {
        for (body, ended) in [
            ([0, 0, 0, 0, 0], ProgramEnd::Exit(0)),
            ([0, 255, 0, 0, 0], ProgramEnd::Exit(255)),
            ([1, 1, 0, 0, 0], ProgramEnd::Signal(1)),
            (
                [1, SIGNAL_MAX as u8, 0, 0, 0],
                ProgramEnd::Signal(SIGNAL_MAX),
            ),
            ([2, 0, 0, 0, 0], ProgramEnd::Killed),
        ] {
            let mut frame = Vec::new();
            write_failed(&mut frame, ended, b"\xff").expect("a failed frame");
            assert_eq!(frame, [&[5, 6, 0, 0, 0][..], &body, b"\xff"].concat());
            let words = b"\xff".to_vec();
            let expected = LinkFrame::Failed { ended, words };
            assert_eq!(read_link(&mut &*frame), Ok(expected));
        }
        let mut most = Vec::new();
        write_failed(&mut most, ProgramEnd::Killed, &[7; WORDS_MAX]).expect("a failed frame");
        assert!(read_link(&mut &*most).is_ok(), "words at the bound");
        let mut past = Vec::new();
        let written = write_failed(&mut past, ProgramEnd::Killed, &[7; WORDS_MAX + 1]);
        assert!(written.is_err() && past.is_empty(), "words past the bound");
        for length in 1..12 {
            let read = read_link(&mut &most[..length]);
            assert_eq!(read, Err(FrameFault::FailedCut), "{length} bytes");
        }
        for (kind, number) in [
            (3, 0),
            (2, 1),
            (0, -1),
            (0, 256),
            (1, 0),
            (1, SIGNAL_MAX + 1),
        ] {
            let frame = [&header(FAILED, 5)[..], &[kind], &i32::to_le_bytes(number)].concat();
            let read = read_link(&mut &*frame);
            assert_eq!(read, Err(FrameFault::End), "{kind} {number}");
        }
    }
}
