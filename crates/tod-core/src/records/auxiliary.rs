//! The two auxiliary records, `SourceCursor` and `Note`, and their constructors.
//!
//! They keep the layout of the nine day-one records: field lines alone in each struct body, the words on the
//! fields in the doc above the derive line, and at stored-form level 1 the four common fields last; a field added
//! at a later level stands after `schema_version`. `SourceCursor`'s `pending_after_ms` and `pending_alert_at`
//! stand after `stale_after_ms` at level 1, ahead of the common fields.

use super::{
    CompartmentId, ContentHash, IntakeFailure, Key, NoteId, Position, SchemaVersion, ScopeId,
    SourceId, SubjectId, Timestamp,
};

#[derive(serde::Serialize, serde::Deserialize)]
/// A source cursor: one for each source, which registers the source and carries the evidence of its intake
/// health.
///
/// `position` is the position the stored deliveries reach, starting at `Position::START`. `checked_at` is the
/// store's time of the last good check and `last_failure` the last failed read. `stale_after_ms` is the staleness
/// bound in milliseconds: the stale-intake alert holds while the store's clock is more than that past the last
/// good check, or past `created_at` before any check, and `intake_health` reads `Stale` while it is more than
/// that past the newer of the last good check and the last failure's time, or past `created_at` before any
/// attempt. For both readers a clock exactly at the bound is not stale. `pending_after_ms` is the old-work threshold in
/// milliseconds: the old-work alert holds while a pending event of the source is more than that old.
/// `pending_alert_at` is the onset of the old-work episode that stands, `None` while none stands. Every commit of
/// `intake` loads the cursor and puts it back, so the two fields ride through it unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCursor {
    pub source: SourceId,
    pub position: Position,
    pub checked_at: Option<Timestamp>,
    pub last_failure: Option<IntakeFailure>,
    pub stale_after_ms: u64,
    pub pending_after_ms: u64,
    pub pending_alert_at: Option<Timestamp>,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// A note: a record about `subjects`, citing the records in `sources` by key, with the hash of its text in
/// `body`. A derived note is rebuildable from what it cites. An alert note (see [`crate::records::Alert`]) is
/// told from any other note by its body's hash, and records an onset that its cursor stops showing once it
/// moves on, so it cannot be rebuilt. A note authorizes nothing by itself; a read of it is checked against the
/// records it cites.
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

/// The old-work threshold a new cursor takes, in milliseconds: a working figure taken from the budget of the
/// measure `oldest_pending_age`, which the first deployment's readings replace.
pub const PENDING_AFTER_MS: u64 = 60_000;

impl SourceCursor {
    /// Builds a cursor at `Position::START` with no good check, no failure, the threshold
    /// [`PENDING_AFTER_MS`] and no old-work onset.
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
            pending_after_ms: PENDING_AFTER_MS,
            pending_alert_at: None,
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
