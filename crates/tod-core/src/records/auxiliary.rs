//! The two auxiliary records, `SourceCursor` and `Note`, and their constructors.
//!
//! They keep the layout of the nine day-one records: field lines alone in each struct body, the words on the
//! fields in the doc above the derive line, and at stored-form level 1 the four common fields last; a field added
//! at a later level stands after `schema_version`.

use super::{
    CompartmentId, ContentHash, IntakeFailure, Key, NoteId, Position, SchemaVersion, ScopeId,
    SourceId, SubjectId, Timestamp,
};

#[derive(serde::Serialize, serde::Deserialize)]
/// A source cursor: one for each source, which registers the source and carries the evidence of its intake
/// health.
///
/// `position` is the position the stored deliveries reach, starting at `Position::START`. `checked_at` is the
/// store's time of the last good check. `last_failure` is the failed read stored since the last good check,
/// with its time: a failed read stores it unless the cursor already holds newer evidence, or evidence as old
/// written since the read, or the storing commit fails, and the next good check, an empty one included, clears
/// it. `stale_after_ms` is the staleness bound in milliseconds: the source is stale when the store's clock is
/// more than that past the last good check, or past `created_at` before any check.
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

#[derive(serde::Serialize, serde::Deserialize)]
/// A note: a derived, rebuildable record about `subjects`, citing the records in `sources` by key, with the
/// hash of its text in `body`. A note authorizes nothing by itself. A read of it is admitted only when the
/// reader's read set holds the compartment of the note and of every record reached by following `sources`
/// through cited notes to the end of each chain. A source that cannot be resolved, or a chain of more than
/// `NOTE_CHAIN_DEPTH` citations, denies the read.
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
    /// Builds a cursor at `Position::START` with no good check and no failure.
    #[must_use]
    pub fn new(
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
    /// Builds a note with no subjects and no sources.
    #[must_use]
    pub fn new(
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
