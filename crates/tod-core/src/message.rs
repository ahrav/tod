//! Messages to the owner: the reserved destination id, envelope format 1, and the strip of a run's bytes.
//!
//! Format 1 starts with the byte `1`, followed by the 16 bytes of `TaskId::to_bytes` and the 16 bytes of
//! `ScopeId::to_bytes`. Then come the label's length as one byte and the label's 1 to 64 bytes, and then the
//! body to the end, with no length of its own. A header is 35 to 98 bytes. The format number covers the
//! header's bytes and the values its three types accept, so a change of any of them takes the next number.

use crate::records::{DestinationId, ScopeId, ScopeName, TaskId, is_hidden};

/// An effect is owner-bound when its destination id matches `OWNER` byte for byte.
pub const OWNER: &str = "owner";

const FORMAT: u8 = 1;
const _: () = assert!(ScopeName::MAX_LEN <= u8::MAX as usize);

/// `is_owner_bound` compares `destination` with `OWNER` byte for byte. The kernel calls it at the intent and
/// at the dispatch mark. It names the destination whose bytes the kernel wraps and checks; it grants nothing,
/// and the destination adapter decides who receives the bytes.
#[must_use]
pub fn is_owner_bound(destination: &DestinationId) -> bool {
    destination.as_str() == OWNER
}

/// The parts of a format 1 envelope as `read` returns them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message<'a> {
    /// The task id the header states. For an envelope the kernel wrote, it is the task that formed the message;
    /// `read` establishes no origin, and the dispatch mark alone compares it with a leased task.
    pub task: TaskId,
    /// The scope id the header states: the id, and only the id, names the scope. For an envelope the kernel
    /// wrote, it is the task's scope at the intent, which a later host write that moves the task leaves as is.
    pub scope: ScopeId,
    /// A copy for display: the name the scope held when the intent was planned, as the header states it.
    pub label: ScopeName,
    /// The bytes behind the header, as stored. `read` returns them as found, so they may hold ill-formed UTF-8
    /// or characters of the hidden set that `envelope` names; `read` establishes nothing about their writer.
    pub body: &'a [u8],
}

/// `envelope` writes format 1. It replaces each invalid UTF-8 subsequence that `String::from_utf8_lossy`
/// finds in `body` with U+FFFD and drops every character of the hidden set but line feed and tab, which are
/// members of the set that the writer keeps. The hidden set is every control character (U+0000 to U+001F and
/// U+007F to U+009F), U+2028 and U+2029, every code point of the Default_Ignorable_Code_Point property of
/// Unicode 18.0.0, and U+FFF9 to U+FFFB. The envelope's bytes depend on the four inputs alone.
#[must_use]
pub fn envelope(task: TaskId, scope: ScopeId, label: &ScopeName, body: &[u8]) -> Vec<u8> {
    let label = label.as_str().as_bytes();
    let mut bytes = Vec::with_capacity(2 + 32 + label.len());
    bytes.push(FORMAT);
    bytes.extend(task.to_bytes());
    bytes.extend(scope.to_bytes());
    bytes.push(label.len() as u8);
    bytes.extend(label);
    let mut encoded = [0; 4];
    for kept in strip(body) {
        bytes.extend(kept.encode_utf8(&mut encoded).as_bytes());
    }
    bytes
}

/// `read` returns `None` for a truncated header, a format byte other than `1`, invalid UTF-8 in the label, or
/// a label rejected by `ScopeName::new`. The body is every byte behind the header. A `Some` establishes the
/// header's format alone: who wrote the bytes, the label's agreement with any scope's name, and the body's
/// content stand outside what `read` judges.
#[must_use]
pub fn read(bytes: &[u8]) -> Option<Message<'_>> {
    let (&format, rest) = bytes.split_first()?;
    if format != FORMAT {
        return None;
    }
    let (&task, rest) = rest.split_first_chunk::<16>()?;
    let (&scope, rest) = rest.split_first_chunk::<16>()?;
    let (&len, rest) = rest.split_first()?;
    let (label, body) = rest.split_at_checked(usize::from(len))?;
    let label = ScopeName::new(std::str::from_utf8(label).ok()?).ok()?;
    Some(Message {
        task: TaskId::from_bytes(task),
        scope: ScopeId::from_bytes(scope),
        label,
        body,
    })
}

/// The characters of `body` that the envelope keeps. Each chunk of `body` yields its valid characters and then
/// one U+FFFD for its invalid sequence, the replacement `String::from_utf8_lossy` makes.
fn strip(body: &[u8]) -> impl Iterator<Item = char> + '_ {
    let kept = |c: &char| matches!(c, '\n' | '\t') || !is_hidden(*c);
    body.utf8_chunks()
        .flat_map(|chunk| {
            let invalid = (!chunk.invalid().is_empty()).then_some(char::REPLACEMENT_CHARACTER);
            chunk.valid().chars().chain(invalid)
        })
        .filter(kept)
}

#[cfg(test)]
mod tests {
    use super::{Message, OWNER, envelope, is_owner_bound, read, strip};
    use crate::records::{DestinationId, ScopeId, ScopeName, TaskId};

    fn counting(from: u8) -> [u8; 16] {
        core::array::from_fn(|i| from + i as u8)
    }

    fn ids() -> (TaskId, ScopeId) {
        (
            TaskId::from_bytes(counting(1)),
            ScopeId::from_bytes(counting(0x11)),
        )
    }

    fn header(label: &[u8]) -> Vec<u8> {
        let mut bytes = vec![1];
        bytes.extend(counting(1));
        bytes.extend(counting(0x11));
        bytes.push(label.len() as u8);
        bytes.extend(label);
        bytes
    }

    const LITERAL: [u8; 39] = [
        0x01, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e,
        0x0f, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d,
        0x1e, 0x1f, 0x20, 0x03, 0x6f, 0x70, 0x73, 0x68, 0x69,
    ];

    #[test]
    fn the_writer_gives_the_bytes_of_format_1() {
        let (task, scope) = ids();
        let written = envelope(task, scope, &ScopeName::new("ops").unwrap(), b"hi");
        assert_eq!(written, LITERAL, "format 1 of the fixed message");
        let longest = "a".repeat(ScopeName::MAX_LEN);
        let written = envelope(task, scope, &ScopeName::new(&longest).unwrap(), b"");
        let rule = "format 1 under a label of 64 bytes, no body";
        assert_eq!(written, header(longest.as_bytes()), "{rule}");
    }

    #[test]
    fn the_reader_returns_the_four_parts_of_a_header_and_its_body() {
        let longest = "a".repeat(ScopeName::MAX_LEN);
        let at_bound = header(longest.as_bytes());
        assert_eq!(at_bound.len(), 98, "the longest header");
        let shortest = header(b"a");
        assert_eq!(shortest.len(), 35, "the shortest header");
        let rows: [(&str, &[u8], &str, &[u8]); 3] = [
            ("the fixed message", &LITERAL, "ops", b"hi"),
            ("a 64-byte label, no body", &at_bound, &longest, b""),
            ("a 1-byte label, no body", &shortest, "a", b""),
        ];
        for (row, bytes, label, body) in rows {
            let want = Message {
                task: ids().0,
                scope: ids().1,
                label: ScopeName::new(label).unwrap(),
                body,
            };
            assert_eq!(read(bytes), Some(want), "{row}");
        }
    }

    #[test]
    fn the_strip_drops_the_hidden_set_but_line_feed_and_tab() {
        let (task, scope) = ids();
        let each_range = "x\u{1b}x\u{7f}x\u{9b}x\u{ad}x\u{34f}x\u{61c}x\u{115f}x\u{17b4}x\u{180b}x\u{200d}x\u{2028}x\u{2029}x\u{202e}x\u{2066}x\u{3164}x\u{fe0f}x\u{feff}x\u{ffa0}x\u{fff0}x\u{fffa}x\u{1bca0}x\u{1d173}x\u{e0041}x";
        let rows: [(&str, &[u8], &str); 10] = [
            ("tab and line feed kept", b"a\tb\nc", "a\tb\nc"),
            (
                "U+0008, U+000B, CR and form feed dropped",
                b"a\x08b\x0bc\rd\x0ce",
                "abcde",
            ),
            (
                "one of each other range dropped",
                each_range.as_bytes(),
                &"x".repeat(24),
            ),
            (
                "a right-to-left letter kept",
                "\u{5e9}".as_bytes(),
                "\u{5e9}",
            ),
            ("ff", &[0xff], "\u{fffd}"),
            ("f1 80 61", &[0xf1, 0x80, 0x61], "\u{fffd}a"),
            ("c0 80", &[0xc0, 0x80], "\u{fffd}\u{fffd}"),
            ("text around ff", b"ab\xffcd", "ab\u{fffd}cd"),
            (
                "a four-byte character kept",
                "a\u{1f600}b".as_bytes(),
                "a\u{1f600}b",
            ),
            ("empty", b"", ""),
        ];
        for (row, given, kept) in rows {
            let stripped: String = strip(given).collect();
            assert_eq!(stripped, kept, "the strip of {row}");
            let again: String = strip(stripped.as_bytes()).collect();
            assert_eq!(again, kept, "a second pass over {row}");
            let written = envelope(task, scope, &ScopeName::new("ops").unwrap(), given);
            let body = written
                .strip_prefix(&header(b"ops")[..])
                .expect("the header leads");
            assert_eq!(body, kept.as_bytes(), "the writer's body of {row}");
        }
    }

    #[test]
    fn bytes_outside_format_1_read_as_nothing() {
        let full = header(b"ops");
        let mut uppercase = header(b"oPs");
        uppercase.extend(b"hi");
        let rows: [(&str, Vec<u8>); 12] = [
            ("empty", vec![]),
            ("format 0", [&[0][..], &full[1..]].concat()),
            ("format 2", [&[2][..], &full[1..]].concat()),
            ("a first byte of 80", [&[0x80][..], &full[1..]].concat()),
            ("cut inside the task id", full[..9].to_vec()),
            ("cut inside the scope id", full[..25].to_vec()),
            ("cut at the label's length byte", full[..33].to_vec()),
            ("cut inside the label", full[..35].to_vec()),
            ("a label length of 0", [&full[..33], &[0], b"hi"].concat()),
            ("a label of 65 bytes", header("a".repeat(65).as_bytes())),
            ("a label with an uppercase byte", uppercase),
            ("a label of the byte ff", header(&[0xff])),
        ];
        for (row, bytes) in rows {
            assert_eq!(read(&bytes), None, "{row} reads as nothing");
        }
        let ill_formed = [&full[..], &[0xff]].concat();
        let read = read(&ill_formed).expect("a right header before ff reads");
        assert_eq!(read.body, [0xff], "the body stands unjudged");
    }

    #[test]
    fn owner_bound_is_byte_equality_with_owner() {
        assert_eq!(OWNER, "owner");
        let owner = DestinationId::new(OWNER).expect("a destination id");
        assert!(is_owner_bound(&owner), "owner is owner-bound");
        for other in ["Owner", "owner ", "owners"] {
            let other = DestinationId::new(other).unwrap();
            assert!(!is_owner_bound(&other), "{other:?} is another destination");
        }
    }
}
