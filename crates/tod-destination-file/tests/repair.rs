use std::fs::{self, File};
use std::path::{Path, PathBuf};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::destination::Destination;
use tod_core::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, Receipt,
    ScopeId, Serves, TaskId, Timestamp,
};
use tod_destination_file::{FileDestination, OpenError};

mod common;

fn operation(kind: &str, payload: &[u8]) -> Operation {
    let at = Timestamp::from_millis(0);
    let scope = ScopeId::mint(at, 1).expect("an id");
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, 2).expect("an id");
    let kind = EffectKind::new(kind).expect("a label");
    let to = DestinationId::new("file").expect("a destination");
    let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
    let hash = ContentHash::of(payload);
    Operation::new(id, task, hash, to, scope, compartment, at)
}

struct Scratch {
    dir: PathBuf,
    file: PathBuf,
}

impl Scratch {
    fn new(case: &str) -> Self {
        let dir = common::scratch_dir(Path::new(env!("CARGO_TARGET_TMPDIR")), case);
        let file = dir.join("destination.jsonl");
        File::create_new(&file).expect("a new file");
        Self { dir, file }
    }

    fn read(&self) -> Vec<u8> {
        fs::read(&self.file).expect("the file reads")
    }

    fn deliver(&self, kind: &str, payload: &[u8]) -> Result<Receipt, PortErrorKind> {
        let file = FileDestination::open(&self.file).expect("the file opens");
        let delivered = file.deliver(&operation(kind, payload), payload);
        delivered.map_err(|error| error.kind())
    }

    fn repaired(&self, bytes: &[u8]) -> Vec<u8> {
        fs::write(&self.file, bytes).expect("the row's bytes");
        FileDestination::repair(&self.file).expect("a repair");
        self.read()
    }

    fn finish(self) {
        fs::remove_file(&self.file).expect("the case's file goes");
        fs::remove_dir(&self.dir).expect("the case's directory goes");
    }
}

#[test]
fn a_repair_cuts_a_partial_last_line_and_leaves_every_other_file() {
    const PIECE: usize = 4096;
    let scratch = Scratch::new("repair-table");
    for (kind, payload) in [("first", b"one"), ("second", b"two")] {
        scratch.deliver(kind, payload).expect("a line");
    }
    let lines = scratch.read();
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
fn a_delivery_under_the_torn_line_s_key_appends_one_line_behind_a_repair() {
    let scratch = Scratch::new("repair-deliver");
    scratch.deliver("first", b"one").expect("a line");
    let first = scratch.read();
    let second = Receipt::new("line-2").expect("a receipt");
    assert_eq!(scratch.deliver("torn", b"two"), Ok(second.clone()));
    let whole = scratch.read();
    let torn = &whole[..whole.len() - 1];
    fs::write(&scratch.file, torn).expect("a line with no line end");
    let refused = scratch.deliver("torn", b"two");
    assert_eq!(refused, Err(PortErrorKind::Unavailable));
    assert_eq!(scratch.repaired(torn), first);
    for _ in 0..2 {
        assert_eq!(scratch.deliver("torn", b"two"), Ok(second.clone()));
        assert_eq!(scratch.read(), whole);
    }
    scratch.finish();
}

#[test]
fn a_repair_beside_another_holder_of_the_lock_fails_and_keeps_the_bytes() {
    let scratch = Scratch::new("repair-lock");
    fs::write(&scratch.file, b"{\"key\":").expect("half a line");
    let holder = File::open(&scratch.file).expect("the holder's open");
    holder.lock_shared().expect("the holder's lock");
    let refused = FileDestination::repair(&scratch.file);
    assert!(
        matches!(refused, Err(OpenError::Unrepaired(_))),
        "{refused:?}"
    );
    assert_eq!(scratch.read(), b"{\"key\":");
    holder.unlock().expect("the holder's release");
    FileDestination::repair(&scratch.file).expect("a repair");
    assert_eq!(scratch.read(), b"");
    scratch.finish();
}
