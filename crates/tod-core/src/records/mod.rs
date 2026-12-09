//! The supporting types that the records name in their fields. Each keeps its inner value private and is built
//! through a constructor that checks it, so a rule on a field lives in the field's type.

mod hash;
mod ids;
mod values;

pub use hash::ContentHash;
pub use ids::{
    ClaimId, CompartmentId, CorrelationId, EventId, LinkId, NoteId, RunId, ScopeId, SubjectId,
    TaskId, TraceId, WorkerId,
};
pub use values::{Budget, Cost, FencingToken, GoalVersion, Position, SchemaVersion, Timestamp};
