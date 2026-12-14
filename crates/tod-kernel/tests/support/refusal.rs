//! The refusal helper: a refused call asserted by its exact variant, with the store, the calling handle's
//! commit count and the destination's call log equal across it.

use std::fmt::Debug;
use std::sync::{Arc, Mutex};

use tod_core::ports::record_store::{InMemoryRecordStore, RecordKind, RecordStore, Versioned};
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

    pub fn take(&self) -> Option<Vec<Versioned>> {
        locked(&self.0).take()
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
