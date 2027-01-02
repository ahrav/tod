//! The nine day-one records and their constructors.
//!
//! Each struct body holds field lines alone, in the plain form that `docs/decisions/` records under "The nine
//! records keep one plain form, frozen at the seal": the words on a struct's fields stand in the doc above its
//! derive line, and the field names and type texts freeze at the seal. At stored-form level 1 every record ends
//! with the four common fields: `scope` and `compartment` place it, `created_at` is the store's time of its first
//! write, and `schema_version` is the version of its form. `Task` stores `exposed`, `read_private`, `woken`
//! and `grants_since_step` before the common fields, which "The rules that keep stored bytes stable" in
//! `docs/decisions/` allows until the first store that outlives a test run. Discard stores whose
//! `Task` layout predates those fields: the decoder reads the first `scope` bytes as the missing fields and
//! shifts the remaining fields, so an older body reads back as another task or fails to decode. A field added
//! at a later level stands after `schema_version`, as "The rules that keep stored bytes stable" in
//! `docs/decisions/` has it; the four fields of `Scope` behind `budget` joined its level 1 shape before the
//! first deployment, as "`Scope` gains four fields in its level 1 shape" there has it. `Scope`'s `paused_at`
//! stands behind those four at level 1 by the same rule, so a store whose `Scope` layout predates it is
//! discarded too. Each `new` follows the rule under "What a record's constructor takes" in `docs/decisions/`.

use super::{
    Alias, AliasSet, Authority, Budget, CancelRule, Cause, ClaimId, ClaimState, CommitId,
    CompartmentId, Component, ContentHash, CorrelationId, Cost, DeliveredBy, DeliveryId,
    DestinationId, EventId, EventKind, EventStatus, EvidenceRef, FencingToken, GoalVersion,
    InstructionVersion, Key, LinkId, LinkKind, ModelVersion, OperationId, OperationState, Origin,
    Outcome, PayloadRef, Purpose, Receipt, RunId, SchemaVersion, ScopeId, ScopeName, ScopeState,
    Serves, Statement, SubjectId, SubjectKind, TaskId, TaskState, Timestamp, TraceId, TraceKind,
    Trigger, WaitState, WorkerId,
};
use crate::ports::record_store::RecordKind;

#[derive(serde::Serialize, serde::Deserialize)]
/// A scope: the bound of a goal, the authority it grants and the budget it may spend, with what it is called
/// and what it is for.
///
/// `parent` is the delegator's scope and is `None` for a root scope. `authority` is what this scope grants; a
/// task's effective authority is the intersection of the grants from its scope to the root. `budget` holds the
/// spend cap. `paused_at` is the store's time of the pause this scope holds, `None` while it holds none: a
/// scope chain is paused while the store's scope ([`ScopeId::STORE`]) holds a time, or while the walk resolves
/// the whole chain and a scope of it holds one. On a chain the walk cannot resolve, the store's pause alone
/// counts. A scope's own `scope` field equals its `id` (see [`Scope::is_well_formed`]).
///
/// `name` is what the scope is called, `aliases` its other names, `purpose` one line on what it is for, and
/// `state` whether it is `Active` or `Archived`. The four fields describe the scope. The gate reads the scope's
/// `parent`, `authority` and `paused_at`, and the kernel's verbs run an `Archived` scope's tasks as they run an
/// `Active` scope's. Scopes may share names and aliases. A host changes one of them by a store commit
/// that puts the scope as read, with that field changed, under the version read; it never builds the scope anew
/// with [`Scope::new`], which would drop its parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub id: ScopeId,
    pub parent: Option<ScopeId>,
    pub goal_version: GoalVersion,
    pub authority: Authority,
    pub budget: Budget,
    pub name: ScopeName,
    pub aliases: AliasSet,
    pub purpose: Option<Purpose>,
    pub state: ScopeState,
    pub paused_at: Option<Timestamp>,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// An event: one delivery of a source.
///
/// `delivery_id` is the source and the source's own key, by which a redelivery is recognized. `subjects` are
/// the subjects the event concerns. `payload_hash` is the hash of the delivered bytes. `task` is the task the
/// event is bound to, and `correlation_id` the wait correlation the event completes, where it carries one.
///
/// `delivered_by` records the event's delivery origin. `DeliveredBy::Unrecorded` leaves open whether a
/// connection delivered the event. The level 1 body reader and [`Event::new`] set `delivered_by` to
/// `DeliveredBy::Unrecorded`. `DeliveredBy::Internal` records an internal origin.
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
    pub delivered_by: DeliveredBy,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// A task: work that one worker at a time holds under a lease.
///
/// `parent_task` is the delegating task. `serves` names the goal or the finding the task works for.
/// `lease_holder` is the worker that holds the lease and `lease_expires_at` the store's time after which
/// another worker may claim; the two are set together (see [`Task::is_well_formed`]). `fencing_token` rises
/// with each grant of the lease, so a commit under an older token applies nothing. `exposed` is true once the
/// task received untrusted content or committed a tool call that may return untrusted content: `bind` created
/// the task from an event, `gather` of `Retriever` was about to return a provider's content, `run_tool` committed
/// its call, or the closure of a `read` held an event or a claim with `untrusted_origin` set. The closure is the row
/// that `read` serves and each row that a served note's citations reach. `read_private` is true once a closure held a
/// row whose compartment differs from the task's own. Where a closure holds the row of another task, or a wait, an
/// operation or a trace entry whose `task` names it, `read` also sets each of the two facts that the other task holds.
/// Both start false, and no kernel commit lowers either. `woken` is true while a wait of the task
/// settled as the task ran and no park has answered it: `settle_wait` sets it on a `Running` task, and so does a
/// continuing step that stores a new wait `Completed` beside a completion it does not list. The next park that
/// commits stores the task `Pending` and clears it. It starts false, every other commit keeps it as read, and it
/// names no wait.
/// `grants_since_step` counts lease grants since the task's last committed step: a granted claim stores the
/// count it read plus one, a committed step stores 0, and every other commit keeps the count it read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: TaskId,
    pub parent_task: Option<TaskId>,
    pub serves: Serves,
    pub lease_holder: Option<WorkerId>,
    pub fencing_token: FencingToken,
    pub state: TaskState,
    pub lease_expires_at: Option<Timestamp>,
    pub exposed: bool,
    pub read_private: bool,
    pub woken: bool,
    pub grants_since_step: u32,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// A wait: a task's registered expectation of a completion event.
///
/// `correlation_id` identifies the wait and is the value a completion event carries. `task` is the waiting
/// task. `deadline` is the earliest store time at which a timeout may settle the wait while it is still open; a
/// wait that completed before the deadline stays completed. `cancel_rule` says when the wait is cancelled.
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

#[derive(serde::Serialize, serde::Deserialize)]
/// An operation: the record of an effect from its intent to its receipt.
///
/// `id` is derived from the logical action, so every attempt of one action shares it. `payload_hash` is the
/// hash of the bytes to send, `destination` the destination that receives them, and `receipt` the
/// destination's own reference for the accepted write.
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

#[derive(serde::Serialize, serde::Deserialize)]
/// A trace entry: one step of a run, such as a model call or a tool call.
///
/// `run` is the run that took the step and `kind` the step's label. `model_version` and
/// `instruction_version` name the model and the instructions where the step used them. `payload_ref` points to
/// the step's bytes and `cost` is what the step spent.
///
/// `trace` is the id of the first entry of the logical trace this step belongs to; the entry's own `id` stays its
/// identity. `cause` is the step's primary cause: `Cause::By` holds the key of the trace entry that caused this
/// one, or of the stored record the entry's path starts at. `inputs` holds the keys of additional records the
/// step joined or acted on. `started_at` and `ended_at` use milliseconds. A `None` in `trace`, `started_at`,
/// `ended_at`, `component` or `outcome`, and an empty `inputs`, each mean that this entry leaves that value
/// unrecorded.
///
/// `Cause::Legacy` marks an entry read from a level 1 body, and only that reader assigns it.
/// [`TraceEntry::new`] sets `cause` to `Cause::Unrecorded`, the level 2 marker for an unspecified cause. A writer
/// that records the causal path follows these rules:
///
/// - W1. `Cause::Legacy` belongs to the level 1 fill.
/// - W2. Every entry a verb writes names its primary cause in `cause`: the key of an earlier trace entry, or the
///   key of the stored record the path starts at.
/// - W3. Every key in `cause` and `inputs` names a record that is stored when the entry commits, and each
///   `cause` path visits each entry on that path once.
/// - W4. A path starts at a stored `Event`.
/// - W5. For each receipt stored on an operation, an entry has the kind label `receipt` and an `outcome` of
///   `None` or `Some(Outcome::Completed)`, names that operation in `inputs`, and has the operation's task as its
///   `task`.
/// - W6. For each operation that enters `Failed` or `Unknown`, and for each operation that a call left
///   `Dispatched` and a later call settles, an entry has an `outcome` of `Failed`, names that operation in
///   `inputs`, and has the operation's task as its `task`. The call that stores the operation's outcome writes
///   the trace entry; for an attempt left open, the call that settles the attempt writes the trace entry.
/// - W7. Following `cause` from an entry that stands for a receipt or an error ends at the stored event that
///   started the operation's task. The terminal event's id matches the id of the event `bind` used to create
///   the task.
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
    pub trace: Option<TraceId>,
    pub cause: Cause,
    pub inputs: Vec<Key>,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    pub component: Option<Component>,
    pub outcome: Option<Outcome>,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// A subject: a thing the agent tracks, such as a failing test, under its `kind` label and its `aliases`.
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

#[derive(serde::Serialize, serde::Deserialize)]
/// A link between two subjects. It reads "`from` `kind` `to`": a `caused_by` link from a failure to a change
/// says the failure was caused by the change.
///
/// `origin` says who drew the link. `evidence` holds the references it rests on, and `checked_commit` the
/// commit at which it was last checked.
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

#[derive(serde::Serialize, serde::Deserialize)]
/// A claim: a statement about a subject, made by the run `origin_run`.
///
/// `evidence` holds the references the claim rests on. `untrusted_origin` is `true` for a claim drawn from
/// untrusted input. `state` starts at `Claimed`; a claim certifies nothing until it is verified.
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
    /// Builds a root scope: `parent` is `None`, `paused_at` is `None` and `scope` is `id`. A delegated scope is
    /// built the same way and then given its `parent`. The scope is `Active`, named [`ScopeName::of`] its `id`,
    /// with no alias and no purpose; a scope built from another scope's fields under a new id carries that
    /// scope's name until its builder sets one.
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
            name: ScopeName::of(id),
            aliases: AliasSet::empty(),
            purpose: None,
            state: ScopeState::Active,
            paused_at: None,
            scope: id,
            compartment,
            created_at,
            schema_version: RecordKind::Scope.level(),
        }
    }

    /// The store's own scope record at `created_at`: the id [`ScopeId::STORE`], no parent, the empty
    /// authority, a budget of zero, no pause time and the compartment of its own id. The kernel's chain walk
    /// stops at its id as an unresolved chain before it loads the row. Its writers reserve the key: the operator's
    /// `pause` and `resume` of U8, a later unit, are to be its only writers, and neither `ScopeId::mint` nor the
    /// record's validation enforces it.
    ///
    /// The record's `state` is `Active`, its `name` is [`ScopeName::of`] its id, its `aliases` set is empty and
    /// its `purpose` is `None`.
    #[must_use]
    pub fn store(created_at: Timestamp) -> Self {
        let id = ScopeId::STORE;
        let budget = Budget::capped_at(Cost::from_billionths(0));
        Self::new(
            id,
            Authority::empty(),
            budget,
            CompartmentId::of(id),
            created_at,
        )
    }

    /// `true` when `scope` equals `id`. It reads no other field.
    #[must_use]
    pub fn is_well_formed(&self) -> bool {
        self.scope == self.id
    }
}

impl Event {
    /// Builds a `Pending` event at `RecordKind::Event.level()` with an empty subject list, `None` for the task
    /// and the correlation id, and `delivered_by` set to `DeliveredBy::Unrecorded`.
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
            schema_version: RecordKind::Event.level(),
            delivered_by: DeliveredBy::Unrecorded,
        }
    }
}

impl Task {
    /// Builds a `Pending` task with no parent, no lease and the initial fencing token.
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
            exposed: false,
            read_private: false,
            woken: false,
            grants_since_step: 0,
            scope,
            compartment,
            created_at,
            schema_version: RecordKind::Task.level(),
        }
    }

    /// `true` when `lease_holder` and `lease_expires_at` are both set or both empty. It reads no other field.
    #[must_use]
    pub fn is_well_formed(&self) -> bool {
        self.lease_holder.is_some() == self.lease_expires_at.is_some()
    }
}

impl Wait {
    /// Builds an `Open` wait.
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
            schema_version: RecordKind::Wait.level(),
        }
    }
}

impl Operation {
    /// Builds an `Intended` operation with no receipt.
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
            schema_version: RecordKind::Operation.level(),
        }
    }
}

impl TraceEntry {
    /// Builds a trace entry at `RecordKind::TraceEntry.level()` with `None` for the model version and the
    /// instruction version, `cause` set to `Cause::Unrecorded`, `inputs` empty, and `None` for `trace`,
    /// `started_at`, `ended_at`, `component` and `outcome`.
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
            schema_version: RecordKind::TraceEntry.level(),
            trace: None,
            cause: Cause::Unrecorded,
            inputs: Vec::new(),
            started_at: None,
            ended_at: None,
            component: None,
            outcome: None,
        }
    }
}

impl Subject {
    /// Builds a subject with no aliases.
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
            schema_version: RecordKind::Subject.level(),
        }
    }
}

impl Link {
    /// Builds a link from `from` to `to` with no evidence and no checked commit.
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
            schema_version: RecordKind::Link.level(),
        }
    }
}

impl Claim {
    /// Builds a `Claimed` claim with no evidence.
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
            schema_version: RecordKind::Claim.level(),
        }
    }
}
