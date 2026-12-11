//! The kernel verbs take and return these types; `LEASE_TERM_MS` and `NOTE_CHAIN_DEPTH` bound a claim and a read.
//! Lease expiry and wait deadlines use the record store's clock.

use crate::records::{
    CancelRule, CorrelationId, DestinationId, EffectKind, EventId, FencingToken, IntakeFailure,
    Key, Position, Statement, TaskId, Timestamp, Trigger, WaitState,
};

/// The length of a lease, in milliseconds of the record store's clock.
pub const LEASE_TERM_MS: u64 = 30_000;

/// The most citations a `read` follows along one chain from the note it reads; `read` denies a read that meets a
/// longer chain.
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

#[derive(Debug, Clone, PartialEq, Eq)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepEnd {
    Continue,
    Park,
    Finish,
}

/// `correlation_id` identifies the awaited event. The wait can time out once `RecordStore::now` reaches
/// `deadline`.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// What `settle_wait` did with a settlement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettleOutcome {
    /// The call stored the wait's first settlement.
    Settled,
    /// An earlier settlement stood, and the call changed nothing; the variant carries the state that settlement
    /// stored, which is never `Open`.
    AlreadySettled(WaitState),
    /// No wait is registered under the correlation id, and the call changed nothing.
    NotRegistered,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRequest {
    pub input: Vec<u8>,
}

impl ToolRequest {
    #[must_use]
    pub fn new(input: Vec<u8>) -> Self {
        Self { input }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub text: Statement,
}

impl Question {
    #[must_use]
    pub fn new(text: Statement) -> Self {
        Self { text }
    }
}

/// What `intake_health` answers for a source: its `state`, the cursor's `position`, `checked_at` and
/// `last_failure`, the count of the source's `pending` events, and `oldest_pending_at`, the oldest stored
/// `created_at` among them. `checked_at`, the failure's time and `oldest_pending_at` are readings of the record
/// store's clock.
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
