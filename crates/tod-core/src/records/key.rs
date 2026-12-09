use super::{
    ClaimId, CorrelationId, EventId, LinkId, NoteId, OperationId, ScopeId, SourceId, SubjectId,
    TaskId, TraceId,
};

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
