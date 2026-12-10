//! The record identity enum.

use super::{
    ClaimId, CorrelationId, EventId, LinkId, NoteId, OperationId, ScopeId, SourceId, SubjectId,
    TaskId, TraceId,
};

/// The identity of one record: one variant for each of the eleven records, holding the record's id, a
/// `Wait`'s correlation id or a `SourceCursor`'s source.
///
/// The derived order compares the record kind first, in the order of the variants, and then the identity. A new
/// record kind takes a new variant at the end, so the order of the existing kinds stays as it is.
#[derive(serde::Serialize, serde::Deserialize)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Scope(ScopeId),
    Event(EventId),
    Task(TaskId),
    Wait(CorrelationId),
    Operation(OperationId),
    TraceEntry(TraceId),
    Subject(SubjectId),
    Link(LinkId),
    Claim(ClaimId),
    SourceCursor(SourceId),
    Note(NoteId),
}
