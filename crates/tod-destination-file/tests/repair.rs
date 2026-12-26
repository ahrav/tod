use std::fs::{self, File};
use std::path::{Path, PathBuf};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::destination::Destination;
use tod_core::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, Receipt,
    ScopeId, Serves, TaskId, Timestamp,
};
use tod_destination_file::FileDestination;

mod common;

const WINDOW: usize = 4096;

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
    let scratch = Scratch::new("repair-table");
    for (kind, payload) in [("first", b"one"), ("second", b"two")] {
        scratch.deliver(kind, payload).expect("a line");
    }
    let lines = scratch.read();
    let behind = |tail: &[u8]| [&lines[..], tail].concat();
    let rows = [
        ("a partial line", behind(b"{\"key\":\"0"), &lines[..]),
        ("a partial line of one byte", behind(b"{"), &lines),
        (
            "a partial line that fills one read",
            behind(&[b'x'; WINDOW]),
            &lines,
        ),
        (
            "a partial line over three reads",
            behind(&[b'x'; 2 * WINDOW + 1]),
            &lines,
        ),
        ("complete lines", lines.clone(), &lines),
        ("an empty file", Vec::new(), b""),
        ("one partial line", b"{\"key\":\"0".to_vec(), b""),
        (
            "one partial line over three reads",
            vec![b'x'; 2 * WINDOW + 1],
            b"",
        ),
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
    for cut in [first.len() + 1, first.len() + 40, whole.len() - 1] {
        fs::write(&scratch.file, &whole[..cut]).expect("a torn line");
        let refused = scratch.deliver("torn", b"two");
        assert_eq!(refused, Err(PortErrorKind::Unavailable), "cut at {cut}");
        assert_eq!(scratch.repaired(&whole[..cut]), first, "cut at {cut}");
        for _ in 0..2 {
            let delivered = scratch.deliver("torn", b"two");
            assert_eq!(delivered, Ok(second.clone()), "cut at {cut}");
            assert_eq!(scratch.read(), whole, "cut at {cut}");
        }
    }
    scratch.finish();
}

#[cfg(target_os = "linux")]
#[test]
fn a_repair_waits_for_a_writer_that_holds_the_lock_and_keeps_its_line() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;

    let scratch = Scratch::new("repair-lock");
    let mut writer = File::options()
        .append(true)
        .open(&scratch.file)
        .expect("the writer's open");
    writer.lock().expect("the writer's lock");
    writer.write_all(b"{\"key\":").expect("half a line");
    let inode = format!(":{} ", writer.metadata().expect("the file").ino());
    let waits = || {
        let locks = fs::read_to_string("/proc/locks").expect("the table of locks");
        let mut waiting = locks.lines().filter(|line| line.contains(" -> FLOCK "));
        waiting.any(|line| line.contains(&inode))
    };
    let path = scratch.file.clone();
    let repair = std::thread::spawn(move || FileDestination::repair(&path));
    while !waits() {
        assert!(!repair.is_finished(), "a repair beside the writer's lock");
        std::thread::yield_now();
    }
    writer.write_all(b"1}\n").expect("the line's rest");
    writer.unlock().expect("the writer's release");
    repair.join().expect("no panic").expect("a repair");
    assert_eq!(scratch.read(), b"{\"key\":1}\n");
    scratch.finish();
}
