//! Each record's `new` sets `schema_version` and initializes `Option` fields to `None` and `Vec` fields to empty.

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

impl Scope {
    /// Builds a root scope.
    #[must_use]
    pub fn new(
        id: ScopeId,
        authority: Authority,
        budget: Budget,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id,
            parent: None,
            goal_version: GoalVersion::INITIAL,
            authority,
            budget,
            scope: id,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }

    #[must_use]
    pub fn is_well_formed(&self) -> bool {
        self.scope == self.id
    }
}

impl Event {
    #[must_use]
    pub fn new(
        id: EventId,
        delivery_id: DeliveryId,
        kind: EventKind,
        payload_hash: ContentHash,
        scope: ScopeId,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id,
            delivery_id,
            subjects: Vec::new(),
            kind,
            payload_hash,
            status: EventStatus::Pending,
            task: None,
            correlation_id: None,
            scope,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }
}

impl Task {
    #[must_use]
    pub fn new(
        id: TaskId,
        serves: Serves,
        scope: ScopeId,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id,
            parent_task: None,
            serves,
            lease_holder: None,
            fencing_token: FencingToken::INITIAL,
            state: TaskState::Pending,
            lease_expires_at: None,
            scope,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }

    #[must_use]
    pub fn is_well_formed(&self) -> bool {
        self.lease_holder.is_some() == self.lease_expires_at.is_some()
    }
}

impl Wait {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn new(
        correlation_id: CorrelationId,
        task: TaskId,
        trigger: Trigger,
        deadline: Timestamp,
        cancel_rule: CancelRule,
        scope: ScopeId,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            correlation_id,
            task,
            trigger,
            deadline,
            cancel_rule,
            state: WaitState::Open,
            scope,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }
}

impl Operation {
    #[must_use]
    pub fn new(
        id: OperationId,
        task: TaskId,
        payload_hash: ContentHash,
        destination: DestinationId,
        scope: ScopeId,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id,
            task,
            payload_hash,
            receipt: None,
            state: OperationState::Intended,
            destination,
            scope,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }
}

impl TraceEntry {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn new(
        id: TraceId,
        task: TaskId,
        run: RunId,
        kind: TraceKind,
        payload_ref: PayloadRef,
        cost: Cost,
        scope: ScopeId,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id,
            task,
            run,
            kind,
            model_version: None,
            instruction_version: None,
            payload_ref,
            cost,
            scope,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }
}

impl Subject {
    #[must_use]
    pub fn new(
        id: SubjectId,
        kind: SubjectKind,
        scope: ScopeId,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id,
            aliases: Vec::new(),
            kind,
            scope,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }
}

impl Link {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn new(
        id: LinkId,
        from: SubjectId,
        to: SubjectId,
        kind: LinkKind,
        origin: Origin,
        scope: ScopeId,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id,
            from,
            to,
            kind,
            origin,
            evidence: Vec::new(),
            checked_commit: None,
            scope,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }
}

impl Claim {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn new(
        id: ClaimId,
        subject: SubjectId,
        statement: Statement,
        origin_run: RunId,
        untrusted_origin: bool,
        scope: ScopeId,
        compartment: CompartmentId,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id,
            subject,
            statement,
            origin_run,
            evidence: Vec::new(),
            untrusted_origin,
            state: ClaimState::Claimed,
            scope,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    }
}
