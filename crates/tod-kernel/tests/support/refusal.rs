//! The refusal helper: a refused call asserted by its exact variant, with the store, the calling handle's
//! commit count and the destination's call log equal across it.

use std::fmt::Debug;
use std::sync::{Arc, Mutex};

use tod_core::ports::record_store::{
    InMemoryRecordStore, Record, RecordKind, RecordStore, Versioned,
};
use tod_core::records::{ContentHash, Key, Outcome, PayloadRef, RunId, TaskId, Timestamp, TraceId};
use tod_kernel::KernelError;

use super::destination::Scripted;
use super::rig::locked;

/// Every record of every kind with its store version, read through `observer` in kind and key order.
pub fn snapshot(observer: &InMemoryRecordStore) -> Vec<Versioned> {
    let kinds = RecordKind::ALL.into_iter();
    kinds
        .flat_map(|kind| observer.scan(kind).unwrap())
        .collect()
}

/// `after` must hold each row of `before` at its version and one trace entry more, at version 1: an entry of `task`
/// over `inputs`, whose kind, class and code read as `what`, with no cost and no stored bytes, in the scope and the
/// compartment of its task, under the id that its decision derives. A `wake` derives from the task's token and takes
/// `None` as `asked`. Each other entry belongs to the run of `asked` and derives from that run and the number of its
/// request.
#[track_caller]
pub fn gained(
    before: &[Versioned],
    after: &[Versioned],
    task: TaskId,
    asked: Option<(RunId, u64)>,
    inputs: &[Key],
    what: &str,
) {
    let (kept, new): (Vec<_>, Vec<_>) = after.iter().partition(|row| before.contains(row));
    assert!(
        kept.into_iter().eq(before),
        "{what}: each row stands as it stood"
    );
    let [row] = new[..] else {
        panic!("{what}: one row more: {new:?}");
    };
    let (Record::TraceEntry(entry), 1) = (row.record(), row.version()) else {
        panic!("{what}: one new trace entry: {row:?}");
    };
    let Some(Outcome::Failed { class, code }) = &entry.outcome else {
        panic!("{what}: a failed outcome: {entry:?}");
    };
    let read = format!("{} {class:?} {}", entry.kind.as_str(), code.as_str());
    let found = (entry.task, &entry.inputs[..], read.as_str());
    assert_eq!(found, (task, inputs, what));
    let held = after.iter().find_map(|row| match row.record() {
        Record::Task(held) if held.id == task => Some(held),
        _ => None,
    });
    let held = held.expect("the task's row");
    let empty = PayloadRef::Stored(ContentHash::of(&[]));
    let made = (&entry.payload_ref, entry.cost.billionths());
    assert_eq!(made, (&empty, 0), "{what}: no stored bytes and no cost");
    let placed = (entry.scope, entry.compartment);
    assert_eq!(placed, (held.scope, held.compartment), "{what}: its place");
    let token = held.fencing_token.get();
    let derives = |by: &[u8]| derived(entry.kind.as_str(), task, by) == entry.id;
    let own = match (entry.kind.as_str(), asked) {
        ("wake", None) => derives(&token.to_le_bytes()),
        ("wake", Some(_)) | (_, None) => false,
        (_, Some((run, seq))) => {
            entry.run == run && derives(&[&run.to_bytes()[..], &seq.to_le_bytes()].concat())
        }
    };
    assert!(own, "{what}: the id of its decision: {entry:?}");
}

/// The run of the latest `checkpoint` entry of `task` in `rows`, which a wake stores ahead of its run's requests.
#[track_caller]
pub fn begun(rows: &[Versioned], task: TaskId) -> RunId {
    let entries = rows.iter().filter_map(|row| match row.record() {
        Record::TraceEntry(entry) if entry.task == task && entry.kind.as_str() == "checkpoint" => {
            Some((entry.created_at, entry.run))
        }
        _ => None,
    });
    let mut entries: Vec<_> = entries.collect();
    entries.sort();
    let (at, run) = entries.pop().expect("a begun run");
    let earlier = entries.iter().all(|(other, _)| *other < at);
    assert!(earlier, "one latest run of {task:?}: {entries:?}");
    run
}

/// The id of the entry of `kind` for `task`, by the framing of decision file 205 on the ids.
pub fn derived(kind: &str, task: TaskId, by: &[u8]) -> TraceId {
    let task = task.to_bytes();
    let mut frame = vec![1];
    for field in [kind.as_bytes(), &task, by] {
        frame.extend((field.len() as u64).to_le_bytes());
        frame.extend(field);
    }
    let digest = ContentHash::of(&frame);
    let digest = u128::from_be_bytes(digest.as_bytes()[..16].try_into().unwrap());
    let millis = task[..6]
        .iter()
        .fold(0, |at, byte| at << 8 | u64::from(*byte));
    TraceId::mint(Timestamp::from_millis(millis), digest).unwrap()
}

/// The snapshot a placed hook hands the helper as its last act, after the hook's own commits.
#[derive(Clone, Default)]
pub struct Handoff(Arc<Mutex<Option<Vec<Versioned>>>>);

impl Handoff {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the snapshot of the store through `observer` and keeps it for the helper.
    pub fn hand(&self, observer: &InMemoryRecordStore) {
        *locked(&self.0) = Some(snapshot(observer));
    }
}

/// Asserts that `call` returns `Err(want)` and that the store read through `observer`, the commit count of
/// `caller` (the handle the calling kernel's store runs over) and the log of `destination` are equal before
/// and after it.
#[track_caller]
pub fn assert_refused<T: Debug>(
    observer: &InMemoryRecordStore,
    caller: &InMemoryRecordStore,
    destination: &Scripted,
    want: KernelError,
    call: impl FnOnce() -> Result<T, KernelError>,
) {
    let before = snapshot(observer);
    refused_with(caller, destination, want, call);
    assert_eq!(snapshot(observer), before, "a refused call writes nothing");
}

/// `assert_refused` for a call inside which a placed hook commits: the store after the call equals the
/// snapshot the hook handed through `handoff` as its last act, and the hook must have handed one.
#[track_caller]
pub fn assert_refused_after_hook<T: Debug>(
    observer: &InMemoryRecordStore,
    caller: &InMemoryRecordStore,
    destination: &Scripted,
    handoff: &Handoff,
    want: KernelError,
    call: impl FnOnce() -> Result<T, KernelError>,
) {
    let rule = "the handoff holds no snapshot before the call";
    assert!(locked(&handoff.0).is_none(), "{rule}");
    refused_with(caller, destination, want, call);
    let handed = locked(&handoff.0).take();
    let handed = handed.expect("the placed hook handed its snapshot");
    assert_eq!(
        snapshot(observer),
        handed,
        "a refused call writes nothing after the hook's commits"
    );
}

#[track_caller]
fn refused_with<T: Debug>(
    caller: &InMemoryRecordStore,
    destination: &Scripted,
    want: KernelError,
    call: impl FnOnce() -> Result<T, KernelError>,
) {
    let (commits, log) = (caller.commits(), destination.log());
    let got = call();
    assert!(
        matches!(&got, Err(refusal) if *refusal == want),
        "the call returns Err({want:?}), got {got:?}"
    );
    assert_eq!(caller.commits(), commits, "a refused call commits nothing");
    assert_eq!(
        destination.log(),
        log,
        "a refused call reaches no destination"
    );
}
