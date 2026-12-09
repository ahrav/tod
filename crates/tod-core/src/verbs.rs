//! The kernel verbs take and return these types; `LEASE_TERM_MS` and `NOTE_CHAIN_DEPTH` bound a claim and a read.
//!
//! Each struct's `new` takes every field in field order, so a caller builds a value without a struct literal and
//! a field added later gets a default that `new` assigns.

use crate::records::{
    CancelRule, CorrelationId, DestinationId, EffectKind, EventId, FencingToken, IntakeFailure,
    Position, Statement, TaskId, Timestamp, Trigger, WaitState,
};

/// The length of a lease, in milliseconds of the record store's clock.
pub const LEASE_TERM_MS: u64 = 30_000;

/// The number of citations a read of a note follows from that note.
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
    pub const fn new(task: TaskId, token: FencingToken, expires_at: Timestamp) -> Self {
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
    pub const fn new(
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

/// A wait on the event that carries `correlation_id`; `deadline` specifies when the wait times out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitRequest {
    pub correlation_id: CorrelationId,
    pub trigger: Trigger,
    pub deadline: Timestamp,
    pub cancel_rule: CancelRule,
}

impl WaitRequest {
    #[must_use]
    pub const fn new(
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

/// `Timeout` denotes the expiry of the wait's deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settlement {
    Completion(EventId),
    Timeout,
}

/// `Settled`: this call settled the wait. `AlreadySettled`: an earlier settlement stands, and the wait holds
/// the returned state. A correlation id lookup miss yields `NotRegistered`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettleOutcome {
    Settled,
    AlreadySettled(WaitState),
    NotRegistered,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRequest {
    pub input: Vec<u8>,
}

impl ToolRequest {
    #[must_use]
    pub const fn new(input: Vec<u8>) -> Self {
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
    pub const fn new(kind: EffectKind, destination: DestinationId, payload: Vec<u8>) -> Self {
        Self {
            kind,
            destination,
            payload,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub text: Statement,
}

impl Question {
    #[must_use]
    pub const fn new(text: Statement) -> Self {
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
    pub const fn new(
        state: HealthState,
        position: Position,
        checked_at: Option<Timestamp>,
        last_failure: Option<IntakeFailure>,
        pending: usize,
        oldest_pending_at: Option<Timestamp>,
    ) -> Self {
        Self {
            state,
            position,
            checked_at,
            last_failure,
            pending,
            oldest_pending_at,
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
    pub duplicates: usize,
    pub position: Position,
}

impl IntakeOutcome {
    #[must_use]
    pub const fn new(stored: Vec<EventId>, duplicates: usize, position: Position) -> Self {
        Self {
            stored,
            duplicates,
            position,
        }
    }
}
