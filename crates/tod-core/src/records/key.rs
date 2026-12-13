//! The record identity enum.

use super::{
    ClaimId, CorrelationId, EventId, LinkId, NoteId, OperationId, ScopeId, SourceId, SubjectId,
    TaskId, TraceId,
};

#[derive(serde::Serialize, serde::Deserialize)]
/// Each of the twelve record types has one `Key` variant.
///
/// The derived order compares the record kind first, in the order of the variants, and then the identity. A new
/// record kind takes a new variant at the end, so the order of the existing kinds stays as it is.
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
    Spend(ScopeId),
}
