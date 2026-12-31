//! This module preserves the level 1 wire layouts of `Event`, `TraceEntry` and `Spend`.

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{FormError, Unmatched, whole};
use crate::ports::record_store::RecordKind;
use crate::records::{
    Cause, CompartmentId, ContentHash, CorrelationId, Cost, DeliveredBy, DeliveryId, Event,
    EventId, EventKind, EventStatus, Hold, InstructionVersion, ModelVersion, PayloadRef, RunId,
    SchemaVersion, ScopeId, Spend, SubjectId, TaskId, Timestamp, TraceEntry, TraceId, TraceKind,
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

#[derive(serde::Serialize, serde::Deserialize)]
struct HoldLevel1 {
    correlation: CorrelationId,
    amount: Cost,
    reserved_at: Timestamp,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SpendLevel1 {
    settled: Cost,
    holds: Vec<HoldLevel1>,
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
    match postcard::serialize_with_flavor(&(tag, &value), Unmatched(bytes)) {
        Ok(()) => Ok(value),
        // `Err` covers both a byte mismatch in `Unmatched` and a serialization error from `T`.
        Err(_) => Err(FormError::NotCanonical),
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

pub(super) fn spend(tag: u64, rest: &[u8], bytes: &[u8]) -> Result<Spend, FormError> {
    let SpendLevel1 {
        settled,
        holds,
        scope,
        compartment,
        created_at,
        schema_version: _,
    } = frozen(
        RecordKind::Spend,
        tag,
        rest,
        bytes,
        |value: &SpendLevel1| value.schema_version,
    )?;
    let unlinked = |hold: HoldLevel1| Hold {
        correlation: hold.correlation,
        amount: hold.amount,
        reserved_at: hold.reserved_at,
        call: None,
    };
    Ok(Spend {
        settled,
        holds: holds.into_iter().map(unlinked).collect(),
        scope,
        compartment,
        created_at,
        schema_version: RecordKind::Spend.level(),
    })
}
