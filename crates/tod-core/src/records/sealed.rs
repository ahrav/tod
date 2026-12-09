//! The records.

use super::{
    Alias, Authority, Budget, CancelRule, ClaimId, ClaimState, CommitId, CompartmentId,
    ContentHash, CorrelationId, Cost, DeliveryId, DestinationId, EventId, EventKind, EventStatus,
    EvidenceRef, FencingToken, GoalVersion, InstructionVersion, LinkId, LinkKind, ModelVersion,
    OperationId, OperationState, Origin, PayloadRef, Receipt, RunId, SchemaVersion, ScopeId,
    Serves, Statement, SubjectId, SubjectKind, TaskId, TaskState, Timestamp, TraceId, TraceKind,
    Trigger, WaitState, WorkerId,
};

/// A scope: the bound of a goal, the authority it grants and the budget it may spend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub id: ScopeId,
    pub parent: Option<ScopeId>,
    pub goal_version: GoalVersion,
    pub authority: Authority,
    pub budget: Budget,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

/// An event: one delivery of a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: EventId,
    pub delivery_id: DeliveryId,
    pub subjects: Vec<SubjectId>,
    pub kind: EventKind,
    pub payload_hash: ContentHash,
    pub status: EventStatus,
    pub task: Option<TaskId>,
    pub correlation_id: Option<CorrelationId>,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

/// A task: work that one worker at a time holds under a lease.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: TaskId,
    pub parent_task: Option<TaskId>,
    pub serves: Serves,
    pub lease_holder: Option<WorkerId>,
    pub fencing_token: FencingToken,
    pub state: TaskState,
    pub lease_expires_at: Option<Timestamp>,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

/// A wait: a task's registered expectation of a completion event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub correlation_id: CorrelationId,
    pub task: TaskId,
    pub trigger: Trigger,
    pub deadline: Timestamp,
    pub cancel_rule: CancelRule,
    pub state: WaitState,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

/// An operation: the record of an effect from its intent to its receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    pub id: OperationId,
    pub task: TaskId,
    pub payload_hash: ContentHash,
    pub receipt: Option<Receipt>,
    pub state: OperationState,
    pub destination: DestinationId,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceEntry {
    pub id: TraceId,
    pub task: TaskId,
    pub run: RunId,
    pub kind: TraceKind,
    pub model_version: Option<ModelVersion>,
    pub instruction_version: Option<InstructionVersion>,
    pub payload_ref: PayloadRef,
    pub cost: Cost,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    pub id: SubjectId,
    pub aliases: Vec<Alias>,
    pub kind: SubjectKind,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub id: LinkId,
    pub from: SubjectId,
    pub to: SubjectId,
    pub kind: LinkKind,
    pub origin: Origin,
    pub evidence: Vec<EvidenceRef>,
    pub checked_commit: Option<CommitId>,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

/// `untrusted_origin` marks claims derived from untrusted input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub id: ClaimId,
    pub subject: SubjectId,
    pub statement: Statement,
    pub origin_run: RunId,
    pub evidence: Vec<EvidenceRef>,
    pub untrusted_origin: bool,
    pub state: ClaimState,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}
