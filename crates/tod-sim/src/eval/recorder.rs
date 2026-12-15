//! A recorded case holds the payloads of one finished task's `Handled` events under the addresses the events
//! record. `docs/decisions/228-a-recorded-case-is-one-json-file-at-v-1.md` states the recorder's limits.
//!
//! - `record` selects the task's `Handled` events at scan time.
//! - A later scan includes events that match the task and have reached `Handled` by that scan.
//! - For events with equal `created_at`, `payload_hash` determines the input order.
//! - Matching events with the same `payload_hash` produce separate inputs at the same address.
//! - Changes between the task lookup, the event scan and the blob lookups can affect the resulting case.
//! - `record` sets the case verdict to `None`.

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Versioned};
use tod_core::records::{ContentHash, Event, EventStatus, Key, TaskId, TaskState};

use super::case::{Case, CaseId, Label, Refusal, Split, hex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordError {
    NoTask,
    NotDone(TaskState),
    NoHandledEvent,
    /// `Changed` holds the event's `payload_hash` in hex when the returned bytes hash to a different value.
    Changed(String),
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
pub fn record(
    store: &dyn RecordStore,
    blobs: &dyn BlobStore,
    task: TaskId,
    id: CaseId,
    split: Split,
    label: Label,
    project: &str,
) -> Result<Case, RecordError> {
    let row = store.get(&Key::Task(task)).map_err(RecordError::Port)?;
    let Some(Record::Task(row)) = row.map(Versioned::into_record) else {
        return Err(RecordError::NoTask);
    };
    if row.state != TaskState::Done {
        return Err(RecordError::NotDone(row.state));
    }
    let scanned = store.scan(RecordKind::Event).map_err(RecordError::Port)?;
    let events: Vec<Event> = scanned
        .into_iter()
        .filter_map(|row| match row.into_record() {
            Record::Event(event)
                if event.task == Some(task) && event.status == EventStatus::Handled =>
            {
                Some(event)
            }
            _ => None,
        })
        .collect();
    if events.is_empty() {
        return Err(RecordError::NoHandledEvent);
    }
    let mut held = Vec::with_capacity(events.len());
    for event in events {
        let bytes = blobs.get(event.compartment, &event.payload_hash);
        held.push((
            event.created_at,
            event.payload_hash,
            bytes.map_err(RecordError::Port)?,
        ));
    }
    held.sort_unstable();
    let mut inputs = Vec::with_capacity(held.len());
    for (_, hash, bytes) in held {
        let address = hex(hash.as_bytes());
        if bytes
            .as_ref()
            .is_some_and(|bytes| ContentHash::of(bytes) != hash)
        {
            return Err(RecordError::Changed(address));
        }
        inputs.push((address, bytes));
    }
    Case::new(id, split, label, project, inputs, None).map_err(RecordError::Case)
}
