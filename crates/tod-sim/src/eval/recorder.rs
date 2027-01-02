//! A recorded case holds the payloads of one finished task's `Handled` events under the addresses the events
//! record. `docs/decisions/228-a-recorded-case-is-one-json-file-at-v-1.md` states the recorder's limits.
//!
//! - `record` selects the task's `Handled` events at scan time.
//! - `record` reads each event's blob from that event's compartment.
//! - The case contains the payloads of the selected `Handled` events.
//! - If the caller-selected blob store lacks an event's blob, `record` produces an input with no bytes for that
//!   event.
//! - After the project and task checks pass, `record` requests a store-wide `RecordKind::Event` scan.
//! - A later scan includes events that match the task and have reached `Handled` by that scan.
//! - For events with equal `created_at`, `payload_hash` determines the input order.
//! - Matching events with the same `payload_hash` produce separate inputs at the same address.
//! - Changes between the task lookup, the event scan and the blob lookups can affect the resulting case.
//! - `record` sets the case verdict to `None`.

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Versioned};
use tod_core::records::{ContentHash, EventStatus, Key, TaskId, TaskState};

use super::case::{Case, CaseId, Label, Limits, Oversize, Refusal, Split, hex, project_holds};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordError {
    NoTask,
    NotDone(TaskState),
    NoHandledEvent,
    /// `record` returns `BadRow` when a read yields the wrong record kind, or a task row with another `id` or
    /// with `is_well_formed` false.
    BadRow,
    /// `Changed` holds the event's `payload_hash` in hex when the returned bytes hash to a different value.
    Changed(String),
    Oversize(Oversize),
    Port(PortError),
    Case(Refusal),
}

/// Each input's address is the event's `payload_hash` as the record holds it; a missing blob gives an input
/// whose bytes are `None`.
///
/// When the count of matching `Handled` events fits `limits.inputs`, `Limits::count` returns `limits.bytes` as
/// the initial byte budget. `store.scan` returns every `RecordKind::Event` row before `record` counts the
/// matching events, so the memory of one call grows with the count of events in the store. `blobs.get` returns
/// each blob whole before `Limits::charge` takes its length from the budget, and `record` hashes the blob
/// after that charge. If the blob exceeds the remaining budget, `blobs.get` still allocates it before
/// `Limits::charge` returns `Oversize::Bytes`.
///
/// # Errors
///
/// `record` requires a `Done` task with at least one matching `Handled` event. Each returned blob must hash to
/// its event's `payload_hash`.
#[allow(clippy::too_many_arguments, reason = "the case's fields and limits")]
pub fn record(
    store: &dyn RecordStore,
    blobs: &dyn BlobStore,
    task: TaskId,
    id: CaseId,
    split: Split,
    label: Label,
    project: &str,
    limits: &Limits,
) -> Result<Case, RecordError> {
    project_holds(project).map_err(RecordError::Case)?;
    let row = store.get(&Key::Task(task)).map_err(RecordError::Port)?;
    let row = match row.map(Versioned::into_record) {
        None => return Err(RecordError::NoTask),
        Some(Record::Task(row)) if row.id == task && row.is_well_formed() => row,
        Some(_) => return Err(RecordError::BadRow),
    };
    if row.state != TaskState::Done {
        return Err(RecordError::NotDone(row.state));
    }
    let (mut events, mut matched, mut last) = (Vec::new(), 0, None);
    for row in store.scan(RecordKind::Event).map_err(RecordError::Port)? {
        let Record::Event(event) = row.into_record() else {
            return Err(RecordError::BadRow);
        };
        if last.is_some_and(|last| event.id <= last) {
            return Err(RecordError::BadRow);
        }
        last = Some(event.id);
        if event.task == Some(task) && event.status == EventStatus::Handled {
            matched += 1;
            if matched <= limits.inputs {
                events.push(event);
            }
        }
    }
    if matched == 0 {
        return Err(RecordError::NoHandledEvent);
    }
    let mut left = limits.count(matched).map_err(RecordError::Oversize)?;
    events.sort_unstable_by_key(|event| (event.created_at, event.payload_hash, event.compartment));
    let mut held = Vec::with_capacity(events.len());
    for event in events {
        let bytes = blobs
            .get(event.compartment, &event.payload_hash)
            .map_err(RecordError::Port)?;
        let address = hex(event.payload_hash.as_bytes());
        if let Some(bytes) = &bytes {
            left = Limits::charge(left, bytes.len()).map_err(RecordError::Oversize)?;
            if ContentHash::of(bytes) != event.payload_hash {
                return Err(RecordError::Changed(address));
            }
        }
        held.push((event.created_at, address, bytes));
    }
    held.sort_unstable();
    let inputs = held.into_iter().map(|(_, address, bytes)| (address, bytes));
    Case::new(id, split, label, project, inputs.collect(), None).map_err(RecordError::Case)
}
