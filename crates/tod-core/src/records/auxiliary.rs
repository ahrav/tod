use super::{
    CompartmentId, ContentHash, IntakeFailure, Key, NoteId, Position, SchemaVersion, ScopeId,
    SourceId, SubjectId, Timestamp,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCursor {
    pub source: SourceId,
    pub position: Position,
    pub checked_at: Option<Timestamp>,
    pub last_failure: Option<IntakeFailure>,
    pub stale_after_ms: u64,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: NoteId,
    pub subjects: Vec<SubjectId>,
    pub sources: Vec<Key>,
    pub body: ContentHash,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

impl SourceCursor {
    #[must_use]
    pub const fn new(
        source: SourceId,
        stale_after_ms: u64,
        scope: ScopeId,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            source,
            position: Position::START,
            checked_at: None,
            last_failure: None,
            stale_after_ms,
            scope,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }
}

impl Note {
    #[must_use]
    pub const fn new(
        id: NoteId,
        body: ContentHash,
        scope: ScopeId,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id,
            subjects: Vec::new(),
            sources: Vec::new(),
            body,
            scope,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }
}
