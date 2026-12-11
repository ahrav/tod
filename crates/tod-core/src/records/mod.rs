//! The records and the values their fields hold.
//!
//! The nine day-one records, the two auxiliary records and `Key` have public fields; each record's `new` checks
//! nothing, and `Scope::is_well_formed` and `Task::is_well_formed` state the two cross-field rules. Every record
//! ends with the four common fields: `scope` and `compartment` place it, `created_at` is the store's time of its
//! first write, and `schema_version` is the version of its form.
//!
//! The supporting types keep their inner values private. A constructor checks its value where the type has a
//! rule: an id's time range, a label's length and bytes, a bounded text's length, a counter's first value, a
//! position's zero. The other constructors take every value of their parameter types, and the enums have public
//! variants.

mod authority;
mod auxiliary;
mod day_one;
mod form;
mod hash;
mod ids;
mod key;
mod operation;
#[cfg(test)]
mod record_tests;
mod refs;
mod states;
mod text;
mod values;

pub use authority::Authority;
pub use auxiliary::{Note, SourceCursor};
pub use day_one::{Claim, Event, Link, Operation, Scope, Subject, Task, TraceEntry, Wait};
pub(crate) use form::Bounded;
pub use form::{FormError, MAX_BODY_LEN, decode, encode};
pub use hash::ContentHash;
pub use ids::{
    ClaimId, CompartmentId, CorrelationId, EventId, LinkId, NoteId, RunId, ScopeId, SubjectId,
    TaskId, TraceId, WorkerId,
};
pub use key::Key;
pub use operation::OperationId;
pub use refs::{EvidenceRef, IntakeFailure, PayloadRef, Serves};
pub use states::{
    CancelRule, ClaimState, EventStatus, OperationState, Origin, TaskState, Trigger, WaitState,
};
pub use text::{
    Alias, CommitId, DeliveryId, DeliveryKey, DestinationId, EffectKind, EventKind,
    InstructionVersion, LinkKind, Locator, ModelVersion, Receipt, SourceId, Statement, SubjectKind,
    TextError, TraceKind,
};
pub use values::{
    Budget, Cost, CounterError, FencingToken, GoalVersion, Position, SchemaVersion, Timestamp,
};
