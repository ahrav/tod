//! The closed state enums, a scope's among them, and the one-variant trigger and cancel rule of a wait.

#[derive(serde::Serialize, serde::Deserialize)]
/// The state of a wait. `Open` is the only state that settles, once, into one of the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WaitState {
    /// Registered and not yet settled.
    Open,
    /// Settled by its completion event.
    Completed,
    /// Settled by its deadline.
    TimedOut,
    /// Settled by a cancel.
    Cancelled,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// The state of an operation on a destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperationState {
    /// Recorded and not yet sent.
    Intended,
    /// Marked for sending; the destination may hold the write.
    Dispatched,
    /// The destination holds the write.
    Confirmed,
    /// The destination refused the write.
    Failed,
    /// The outcome of a send is not established.
    Unknown,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// The state of a claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClaimState {
    /// Stated and not yet checked.
    Claimed,
    /// Checked and upheld.
    Verified,
    /// Checked and contested.
    Disputed,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// The state of a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskState {
    /// Ready to be claimed.
    Pending,
    /// A claim places the task under a lease until `lease_expires_at`; once the lease has ended the task can
    /// be claimed again.
    Running,
    /// Parked on an open wait.
    Waiting,
    /// Finished.
    Done,
    /// Cancelled.
    Cancelled,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// The state of an inbox event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventStatus {
    /// Stored and not yet handled.
    Pending,
    /// A step continued the event, or the event completed a wait.
    Handled,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// The state of a scope. A write may set either state; no rule orders the two, and neither changes what the
/// scope grants. The kernel claims, runs and sends tasks identically for `Active` and `Archived` scopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScopeState {
    /// In use.
    Active,
    /// Marked as retired; the kernel's verbs treat it as `Active`.
    Archived,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// Who stated a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// A program that extracts links from source material.
    Extractor,
    /// A model run.
    Agent,
    /// The owner.
    Owner,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// What settles a wait as completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trigger {
    /// A completion event that carries the wait's correlation id.
    CompletionEvent,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// What cancels a wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CancelRule {
    /// The wait is cancelled together with its task.
    WithTask,
}
