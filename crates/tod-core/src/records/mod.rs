//! The records and the values their fields hold.
//!
//! The nine day-one records, the two auxiliary records and `Key` have public fields; each record's `new` checks
//! nothing, and `Scope::is_well_formed` and `Task::is_well_formed` state the two cross-field rules. The
//! supporting types keep their inner values private and are built through constructors that check them.

mod alert;
mod authority;
mod auxiliary;
mod causal;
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

pub use alert::{Alert, AlertKind};
pub use authority::Authority;
pub use auxiliary::{Note, PENDING_AFTER_MS, SourceCursor};
pub use causal::{Cause, Component, DeliveredBy, Deliverer, FaultClass, Outcome, deliverer};
pub use day_one::{Claim, Event, Link, Operation, Scope, Subject, Task, TraceEntry, Wait};
pub(crate) use form::Bounded;
pub use form::{FORM_LEVEL, FormError, MAX_BODY_LEN, decode, encode};
pub use hash::ContentHash;
pub use ids::{
    ClaimId, CompartmentId, CorrelationId, EventId, IdTextError, LinkId, NoteId, RunId, ScopeId,
    SubjectId, TaskId, TraceId, WorkerId,
};
pub use key::Key;
pub use operation::OperationId;
pub use refs::{EvidenceRef, IntakeFailure, PayloadRef, Serves};
pub use states::{
    CancelRule, ClaimState, EventStatus, OperationState, Origin, ScopeState, TaskState, Trigger,
    WaitState,
};
pub(crate) use text::is_hidden;
pub use text::{
    Alias, AliasSet, AliasSetError, CommitId, ComponentName, ComponentVersion, ConnectionId,
    DeliveryId, DeliveryKey, DestinationId, EffectKind, EventKind, FaultCode, InstructionVersion,
    LinkKind, Locator, ModelVersion, Purpose, Receipt, ScopeName, SourceId, Statement, SubjectKind,
    TextError, TraceKind, id_text,
};
pub use values::{
    Budget, Cost, CounterError, FencingToken, GoalVersion, Position, SchemaVersion, Timestamp,
};
