//! A recorded case holds the payloads of one finished task's `Handled` events under the addresses the events
//! record. `docs/decisions/228-a-recorded-case-is-one-json-file-at-v-1.md` states the recorder's limits.
//!
//! - `record` selects the task's `Handled` events at scan time.
//! - `record` reads each event's blob from that event's compartment.
//! - The case contains the payloads of the selected `Handled` events.
//! - If the caller-selected blob store lacks an event's blob, `record` produces an input with no bytes for that
//!   event.
//! - Each call scans every event row of the store.
//! - A later scan includes events that match the task and have reached `Handled` by that scan.
//! - For events with equal `created_at`, `payload_hash` determines the input order.
//! - Matching events with the same `payload_hash` produce separate inputs at the same address.
//! - Changes between the task lookup, the event scan and the blob lookups can affect the resulting case.
//! - `record` sets the case verdict to `None`.

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Versioned};
use tod_core::records::{ContentHash, EventStatus, Key, TaskId, TaskState};

use super::case::{Case, CaseId, Label, Limits, Oversize, Refusal, Split, hex, name_holds};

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
/// # Errors
///
/// `record` requires a `Done` task with at least one matching `Handled` event. Each returned blob must hash to
/// its event's `payload_hash`.
#[allow(
    clippy::too_many_arguments,
    reason = "the caller gives the case's id, split, label and project apart, and the recording's limits"
)]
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
    if !name_holds(project) {
        return Err(RecordError::Case(Refusal::Value("project")));
    }
    let row = store.get(&Key::Task(task)).map_err(RecordError::Port)?;
    let row = match row.map(Versioned::into_record) {
        None => return Err(RecordError::NoTask),
        Some(Record::Task(row)) if row.id == task && row.is_well_formed() => row,
        Some(_) => return Err(RecordError::BadRow),
    };
    if row.state != TaskState::Done {
        return Err(RecordError::NotDone(row.state));
    }
    let mut events = Vec::new();
    for row in store.scan(RecordKind::Event).map_err(RecordError::Port)? {
        let Record::Event(event) = row.into_record() else {
            return Err(RecordError::BadRow);
        };
        if event.task == Some(task) && event.status == EventStatus::Handled {
            events.push(event);
        }
    }
    if events.is_empty() {
        return Err(RecordError::NoHandledEvent);
    }
    if events.len() > limits.inputs {
        return Err(RecordError::Oversize(Oversize::Inputs));
    }
    events.sort_unstable_by_key(|event| (event.created_at, event.payload_hash, event.compartment));
    let mut left = limits.bytes;
    let mut held = Vec::with_capacity(events.len());
    for event in events {
        let bytes = blobs.get(event.compartment, &event.payload_hash);
        let bytes = bytes.map_err(RecordError::Port)?;
        let address = hex(event.payload_hash.as_bytes());
        if let Some(bytes) = &bytes {
            if ContentHash::of(bytes) != event.payload_hash {
                return Err(RecordError::Changed(address));
            }
            let short = RecordError::Oversize(Oversize::Bytes);
            left = left.checked_sub(bytes.len()).ok_or(short)?;
        }
        held.push((event.created_at, address, bytes));
    }
    held.sort_unstable();
    let inputs = held.into_iter().map(|(_, address, bytes)| (address, bytes));
    Case::new(id, split, label, project, inputs.collect(), None).map_err(RecordError::Case)
}
