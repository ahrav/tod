//! The kernel verbs take and return these types; `LEASE_TERM_MS` and `NOTE_CHAIN_DEPTH` bound a claim and a read.
//! Lease expiry and wait deadlines use the record store's clock.

use crate::ports::model_access::{ModelRecovery, StopReason};
use crate::records::{
    CancelRule, CorrelationId, Cost, DestinationId, EffectKind, EventId, FencingToken, GoalVersion,
    InstructionVersion, IntakeFailure, Key, ModelVersion, Operation, Position, ScopeId, Statement,
    Task, TaskId, Timestamp, Trigger, Wait, WaitState,
};

/// The length of a lease, in milliseconds of the record store's clock.
pub const LEASE_TERM_MS: u64 = 30_000;

/// `NOTE_CHAIN_DEPTH` limits citations per path from the requested note.
pub const NOTE_CHAIN_DEPTH: usize = 8;

/// The lease a claim grants on `task`, under fencing token `token`, until store time `expires_at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub task: TaskId,
    pub token: FencingToken,
    pub expires_at: Timestamp,
}

impl Lease {
    #[must_use]
    pub fn new(task: TaskId, token: FencingToken, expires_at: Timestamp) -> Self {
        Self {
            task,
            token,
            expires_at,
        }
    }
}

/// The host's policy for a run's model turns. `instructions` names the policy as a whole, so a changed
/// `instruction_text` or `max_output` is a changed version. The instruction text is the request's part before
/// its first breakpoint, and a run supplies none of these values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPolicy {
    pub model: ModelVersion,
    pub instructions: InstructionVersion,
    pub instruction_text: Vec<u8>,
    /// The output limit in the model adapter's unit.
    pub max_output: u32,
}

impl ModelPolicy {
    #[must_use]
    pub fn new(
        model: ModelVersion,
        instructions: InstructionVersion,
        instruction_text: Vec<u8>,
        max_output: u32,
    ) -> Self {
        Self {
            model,
            instructions,
            instruction_text,
            max_output,
        }
    }
}

/// What one model turn of `Kernel::model_call` came to. `charge` is what the turn settled against its hold, or
/// the hold's amount where the settle failed. `OverLimit` is a quote above the caller's limit, with nothing
/// written and nothing sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelOutcome {
    Answered {
        output: Vec<u8>,
        stop: StopReason,
        charge: Cost,
    },
    Faulted {
        recovery: ModelRecovery,
        charge: Cost,
    },
    OverLimit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    pub claimable: Vec<TaskId>,
    pub due: Vec<DueWait>,
}

impl Work {
    #[must_use]
    pub fn new(claimable: Vec<TaskId>, due: Vec<DueWait>) -> Self {
        Self { claimable, due }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueWait {
    pub correlation_id: CorrelationId,
    pub offer: Settlement,
}

impl DueWait {
    #[must_use]
    pub fn new(correlation_id: CorrelationId, offer: Settlement) -> Self {
        Self {
            correlation_id,
            offer,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct WakeContext {
    pub task: Task,
    pub goal_versions: Vec<GoalVersion>,
    pub operations: Vec<Operation>,
    pub waits: Vec<Wait>,
    pub pending_events: Vec<EventId>,
}

impl WakeContext {
    #[must_use]
    pub fn new(
        task: Task,
        goal_versions: Vec<GoalVersion>,
        operations: Vec<Operation>,
        waits: Vec<Wait>,
        pending_events: Vec<EventId>,
    ) -> Self {
        Self {
            task,
            goal_versions,
            operations,
            waits,
            pending_events,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub handled: Vec<EventId>,
    pub waits: Vec<WaitRequest>,
    pub effects: Vec<EffectRequest>,
    pub then: StepEnd,
}

impl Step {
    #[must_use]
    pub fn new(
        handled: Vec<EventId>,
        waits: Vec<WaitRequest>,
        effects: Vec<EffectRequest>,
        then: StepEnd,
    ) -> Self {
        Self {
            handled,
            waits,
            effects,
            then,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepEnd {
    Continue,
    Park,
    Finish,
}

/// `correlation_id` identifies the awaited event. The wait can time out once `RecordStore::now` reaches
/// `deadline`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct WaitRequest {
    pub correlation_id: CorrelationId,
    pub trigger: Trigger,
    pub deadline: Timestamp,
    pub cancel_rule: CancelRule,
}

impl WaitRequest {
    #[must_use]
    pub fn new(
        correlation_id: CorrelationId,
        trigger: Trigger,
        deadline: Timestamp,
        cancel_rule: CancelRule,
    ) -> Self {
        Self {
            correlation_id,
            trigger,
            deadline,
            cancel_rule,
        }
    }
}

/// `Timeout` can settle a wait when `RecordStore::now` reaches the wait's deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settlement {
    Completion(EventId),
    Timeout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettleOutcome {
    Settled,
    AlreadySettled(WaitState),
    NotRegistered,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ToolRequest {
    pub input: Vec<u8>,
}

impl ToolRequest {
    #[must_use]
    pub fn new(input: Vec<u8>) -> Self {
        Self { input }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct EffectRequest {
    pub kind: EffectKind,
    pub destination: DestinationId,
    pub payload: Vec<u8>,
}

impl EffectRequest {
    #[must_use]
    pub fn new(kind: EffectKind, destination: DestinationId, payload: Vec<u8>) -> Self {
        Self {
            kind,
            destination,
            payload,
        }
    }
}

/// A run's request to change the record at `target`, a scope or a judge record, with the change as opaque
/// `payload` bytes. `Kernel::propose_change` takes it, and the host judges it from stored records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRequest {
    pub target: Key,
    pub payload: Vec<u8>,
}

impl ChangeRequest {
    #[must_use]
    pub fn new(target: Key, payload: Vec<u8>) -> Self {
        Self { target, payload }
    }
}

/// The gate rule that denies a task's send to a destination. `Kernel::publish_denial` derives it from the
/// stored rows on demand.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Denial {
    /// `Hold` reports that the task row holds both `exposed` and `read_private`.
    Hold,
    /// `scope` is the first scope, walking from the task's own scope toward the root, whose publish set lacks
    /// the destination. `allowed` is the intersection of the publish sets of the whole chain, in strictly
    /// ascending order. `allowed` is empty when the scopes share no publish destination.
    Publish {
        scope: ScopeId,
        allowed: Vec<DestinationId>,
    },
    /// The read returns `Chain` if the walk encounters a missing or malformed scope, revisits a scope, or
    /// reaches [`ScopeId::STORE`]. A hold or a pause of the store's scope takes precedence over `Chain`.
    Chain,
    /// If the store's scope row has the store's record shape and a `paused_at` time, `scope` is
    /// [`ScopeId::STORE`]. Otherwise `scope` is the first scope of the task's resolved chain, from the task's own
    /// scope toward the root, with a `paused_at` time.
    Paused { scope: ScopeId },
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub text: Statement,
}

impl Question {
    #[must_use]
    pub fn new(text: Statement) -> Self {
        Self { text }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntakeHealth {
    pub state: HealthState,
    pub position: Position,
    pub checked_at: Option<Timestamp>,
    pub last_failure: Option<IntakeFailure>,
    pub pending: usize,
    pub oldest_pending_at: Option<Timestamp>,
}

impl IntakeHealth {
    #[must_use]
    pub fn new(state: HealthState, position: Position, pending: usize) -> Self {
        Self {
            state,
            position,
            checked_at: None,
            last_failure: None,
            pending,
            oldest_pending_at: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HealthState {
    Stale,
    Unreadable,
    Busy,
    Quiet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntakeOutcome {
    pub stored: Vec<EventId>,
    /// For each `intake` call, the events it stored plus `duplicates` equal the deliveries the call consumed: a
    /// repeat of a key inside one read counts as a duplicate, as a repeat of a stored key does.
    pub duplicates: usize,
    pub position: Position,
}

impl IntakeOutcome {
    #[must_use]
    pub fn new(stored: Vec<EventId>, duplicates: usize, position: Position) -> Self {
        Self {
            stored,
            duplicates,
            position,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HealthState, IntakeHealth, LEASE_TERM_MS, NOTE_CHAIN_DEPTH};
    use crate::records::Position;

    #[test]
    fn the_bounds_hold_the_specified_values() {
        assert_eq!(
            LEASE_TERM_MS, 30_000,
            "30 seconds in store-clock milliseconds"
        );
        assert_eq!(NOTE_CHAIN_DEPTH, 8, "8 citations along one chain");
    }

    #[test]
    fn intake_health_starts_without_optional_evidence() {
        let health = IntakeHealth::new(HealthState::Busy, Position::START, 2);
        assert_eq!(
            (health.state, health.position, health.pending),
            (HealthState::Busy, Position::START, 2)
        );
        assert_eq!(
            (
                health.checked_at,
                health.last_failure,
                health.oldest_pending_at
            ),
            (None, None, None)
        );
    }
}
