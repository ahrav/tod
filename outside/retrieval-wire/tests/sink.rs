//! Two callers deliver one operation id to the file destination at once. The file keeps one line for the id,
//! and both callers get that line's receipt.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

use tod_core::ports::destination::Destination;
use tod_core::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, OperationState,
    Receipt, ScopeId, Serves, TaskId, Timestamp,
};
use tod_destination_file::FileDestination;

const ROUNDS: u64 = 200;
const PAYLOAD: &[u8] = b"a report";

fn sink() -> DestinationId {
    DestinationId::new("file").expect("a valid destination")
}

/// One operation of a fixed scope under a task of its own for each `round`, so each round has one id.
fn operation(round: u64) -> Operation {
    let at = Timestamp::from_millis(0);
    let mint = "time 0 lies inside the id range";
    let scope = ScopeId::mint(at, 1).expect(mint);
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, 2 + u128::from(round)).expect(mint);
    let kind = EffectKind::new("comment").expect("a valid label");
    let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &sink());
    let hash = ContentHash::of(PAYLOAD);
    let mut operation = Operation::new(id, task, hash, sink(), scope, compartment, at);
    operation.state = OperationState::Dispatched;
    operation
}

fn new_file(case: &str) -> PathBuf {
    let name = format!("sink-{case}-{}", std::process::id());
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&dir).expect("the case's directory is made");
    let file = dir.join("destination.jsonl");
    File::create(&file).expect("the destination's file is made empty");
    file
}

/// `at_once` delivers each round's operation from two threads that a barrier releases together, one through
/// `first` and one through `second`, and returns each round's two receipts.
fn at_once(first: &Arc<FileDestination>, second: &Arc<FileDestination>) -> Vec<(Receipt, Receipt)> {
    let round = |round: u64| {
        let gate = Arc::new(Barrier::new(2));
        let deliver = |sink: &Arc<FileDestination>| {
            let (sink, gate) = (Arc::clone(sink), Arc::clone(&gate));
            let operation = operation(round);
            std::thread::spawn(move || {
                gate.wait();
                sink.deliver(&operation, PAYLOAD)
            })
        };
        let (one, other) = (deliver(first), deliver(second));
        let one = one.join().expect("the first caller's thread ends");
        let other = other.join().expect("the second caller's thread ends");
        let one = one.expect("the first caller's delivery answers a receipt");
        let other = other.expect("the second caller's delivery answers a receipt");
        (one, other)
    };
    (0..ROUNDS).map(round).collect()
}

/// The file holds one line for each round, each key on one line, and each round's two receipts are equal.
fn judge(file: &Path, receipts: &[(Receipt, Receipt)]) {
    let held = fs::read_to_string(file).expect("the destination's file reads");
    let mut keys: Vec<&str> = held
        .lines()
        .map(|line| line.split('"').nth(3).unwrap_or(""))
        .collect();
    assert_eq!(keys.len() as u64, ROUNDS, "one line for each operation id");
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len() as u64, ROUNDS, "each key stands on one line");
    for (round, (one, other)) in receipts.iter().enumerate() {
        assert_eq!(one, other, "round {round}: both callers hold one receipt");
    }
}

#[test]
fn two_handles_that_deliver_one_operation_at_once_leave_one_line() {
    let file = new_file("two-handles");
    let open = || Arc::new(FileDestination::open(&file).expect("the file opens"));
    let receipts = at_once(&open(), &open());
    judge(&file, &receipts);
}

#[test]
fn two_threads_of_one_handle_that_deliver_one_operation_at_once_leave_one_line() {
    let file = new_file("one-handle");
    let sink = Arc::new(FileDestination::open(&file).expect("the file opens"));
    let receipts = at_once(&sink, &sink);
    judge(&file, &receipts);
}
