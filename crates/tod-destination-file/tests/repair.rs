use std::error::Error;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::Path;

use fixture::{Scratch, operation};
use tod_core::ports::destination::Destination;
use tod_core::records::Receipt;
use tod_destination_file::{FileDestination, OpenError};

mod common;
#[path = "common/fixture.rs"]
mod fixture;

impl Scratch {
    fn new(case: &str) -> Self {
        Self::under(Path::new(env!("CARGO_TARGET_TMPDIR")), case)
    }

    fn read(&self) -> Vec<u8> {
        fs::read(&self.file).expect("the file reads")
    }

    fn deliver(&self, kind: &str, payload: &[u8]) -> Receipt {
        let file = FileDestination::open(&self.file).expect("the file opens");
        let delivered = file.deliver(&operation(kind, payload), payload);
        delivered.expect("a line")
    }

    fn repaired(&self, bytes: &[u8]) -> Vec<u8> {
        fs::write(&self.file, bytes).expect("the row's bytes");
        FileDestination::repair(&self.file).expect("a repair");
        self.read()
    }
}

#[test]
fn a_repair_cuts_a_partial_last_line_and_leaves_every_other_file() {
    const PIECE: usize = 4096;
    let scratch = Scratch::new("repair-table");
    for (kind, payload) in [
        ("long", &[b'p'; PIECE][..]),
        ("first", b"one"),
        ("second", b"two"),
    ] {
        scratch.deliver(kind, payload);
    }
    let lines = scratch.read();
    assert!(lines.len() > PIECE, "the last line end stands past a piece");
    let behind = |tail: &[u8]| [&lines[..], tail].concat();
    let (piece, pieces) = ([b'x'; PIECE], [b'x'; 2 * PIECE + 1]);
    let rows = [
        ("a partial line", behind(b"{\"key\":\"0"), &lines[..]),
        ("a partial line of one piece", behind(&piece), &lines),
        ("a partial line of three pieces", behind(&pieces), &lines),
        ("complete lines", lines.clone(), &lines),
        ("an empty file", Vec::new(), b""),
        ("one partial line", b"{\"key\":\"0".to_vec(), b""),
    ];
    for (row, bytes, kept) in rows {
        assert_eq!(scratch.repaired(&bytes), kept, "{row}");
    }
    scratch.finish();
}

#[test]
fn a_repair_judges_each_byte_of_a_file_around_the_length_of_a_piece() {
    const PIECE: usize = 4096;
    let scratch = Scratch::new("repair-pieces");
    let lines = b"{\"a\":1}\n{\"b\":2}\n";
    for length in [PIECE - 1, PIECE, PIECE + 1, 2 * PIECE, 2 * PIECE + 1] {
        let mut whole = lines.to_vec();
        whole.resize(length - 1, b'x');
        whole.push(b'\n');
        let kept = scratch.repaired(&whole) == whole;
        assert!(kept, "complete lines of {length} bytes");
        let torn = [&lines[..], &vec![b'x'; length]].concat();
        let cut = scratch.repaired(&torn) == lines;
        assert!(cut, "two lines and a partial line of {length} bytes");
        let emptied = scratch.repaired(&vec![b'x'; length]).is_empty();
        assert!(emptied, "one partial line of {length} bytes");
    }
    scratch.finish();
}

#[test]
fn a_delivery_under_the_torn_line_s_key_appends_one_line_behind_a_repair() {
    let scratch = Scratch::new("repair-deliver");
    scratch.deliver("first", b"one");
    let first = scratch.read();
    let second = Receipt::new("line-2").expect("a receipt");
    assert_eq!(scratch.deliver("torn", b"two"), second);
    let whole = scratch.read();
    let torn = &whole[..whole.len() - 1];
    assert_eq!(scratch.repaired(torn), first);
    assert_eq!(scratch.deliver("torn", b"two"), second);
    assert_eq!(scratch.read(), whole);
    scratch.finish();
}

#[test]
fn a_repair_beside_another_holder_of_the_lock_fails_and_keeps_the_bytes() {
    let scratch = Scratch::new("repair-lock");
    let holder = File::open(&scratch.file).expect("the holder's open");
    holder.lock_shared().expect("the holder's lock");
    for (row, bytes) in [
        ("half a line", &b"{\"key\":"[..]),
        ("complete lines", b"{}\n{}\n"),
        ("an empty file", b""),
    ] {
        fs::write(&scratch.file, bytes).expect(row);
        let refused = FileDestination::repair(&scratch.file).expect_err(row);
        let text = "the destination file could not be repaired";
        assert_eq!(refused.to_string(), text, "{row}");
        let cause = refused.source().map(ToString::to_string);
        let held = "another open of the file holds its lock";
        assert_eq!(cause.as_deref(), Some(held), "{row}");
        let OpenError::Unrepaired(cause) = refused else {
            panic!("{row}: {refused:?}");
        };
        assert_eq!(cause.kind(), ErrorKind::WouldBlock, "{row}");
        assert_eq!(scratch.read(), bytes, "{row}");
    }
    scratch.finish();
}
