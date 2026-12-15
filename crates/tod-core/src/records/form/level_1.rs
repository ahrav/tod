//! This module preserves the level 1 wire layouts of `Event` and `TraceEntry`.

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{Bounded, FormError, MAX_BODY_LEN, whole};
use crate::ports::record_store::RecordKind;
use crate::records::{
    Cause, CompartmentId, ContentHash, CorrelationId, Cost, DeliveredBy, DeliveryId, Event,
    EventId, EventKind, EventStatus, InstructionVersion, ModelVersion, PayloadRef, RunId,
    SchemaVersion, ScopeId, SubjectId, TaskId, Timestamp, TraceEntry, TraceId, TraceKind,
};

#[derive(serde::Serialize, serde::Deserialize)]
struct EventLevel1 {
    id: EventId,
    delivery_id: DeliveryId,
    subjects: Vec<SubjectId>,
    kind: EventKind,
    payload_hash: ContentHash,
    status: EventStatus,
    task: Option<TaskId>,
    correlation_id: Option<CorrelationId>,
    scope: ScopeId,
    compartment: CompartmentId,
    created_at: Timestamp,
    schema_version: SchemaVersion,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct TraceEntryLevel1 {
    id: TraceId,
    task: TaskId,
    run: RunId,
    kind: TraceKind,
    model_version: Option<ModelVersion>,
    instruction_version: Option<InstructionVersion>,
    payload_ref: PayloadRef,
    cost: Cost,
    scope: ScopeId,
    compartment: CompartmentId,
    created_at: Timestamp,
    schema_version: SchemaVersion,
}

fn frozen<T: Serialize + DeserializeOwned>(
    kind: RecordKind,
    tag: u64,
    rest: &[u8],
    bytes: &[u8],
    version: fn(&T) -> SchemaVersion,
) -> Result<T, FormError> {
    let value: T = whole(rest)?;
    let body = version(&value).get();
    if body != tag {
        return Err(FormError::TagMismatch { kind, tag, body });
    }
    match postcard::serialize_with_flavor(&(tag, &value), Bounded::new(MAX_BODY_LEN)) {
        Ok(again) if again == bytes => Ok(value),
        _ => Err(FormError::NotCanonical),
    }
}

pub(super) fn event(tag: u64, rest: &[u8], bytes: &[u8]) -> Result<Event, FormError> {
    let EventLevel1 {
        id,
        delivery_id,
        subjects,
        kind,
        payload_hash,
        status,
        task,
        correlation_id,
        scope,
        compartment,
        created_at,
        schema_version: _,
    } = frozen(
        RecordKind::Event,
        tag,
        rest,
        bytes,
        |value: &EventLevel1| value.schema_version,
    )?;
    Ok(Event {
        id,
        delivery_id,
        subjects,
        kind,
        payload_hash,
        status,
        task,
        correlation_id,
        scope,
        compartment,
        created_at,
        schema_version: RecordKind::Event.level(),
        delivered_by: DeliveredBy::Unrecorded,
    })
}

pub(super) fn trace_entry(tag: u64, rest: &[u8], bytes: &[u8]) -> Result<TraceEntry, FormError> {
    let TraceEntryLevel1 {
        id,
        task,
        run,
        kind,
        model_version,
        instruction_version,
        payload_ref,
        cost,
        scope,
        compartment,
        created_at,
        schema_version: _,
    } = frozen(
        RecordKind::TraceEntry,
        tag,
        rest,
        bytes,
        |value: &TraceEntryLevel1| value.schema_version,
    )?;
    Ok(TraceEntry {
        id,
        task,
        run,
        kind,
        model_version,
        instruction_version,
        payload_ref,
        cost,
        scope,
        compartment,
        created_at,
        schema_version: RecordKind::TraceEntry.level(),
        trace: None,
        cause: Cause::Legacy,
        inputs: Vec::new(),
        started_at: None,
        ended_at: None,
        component: None,
        outcome: None,
    })
}
