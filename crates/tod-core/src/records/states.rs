//! The closed state enums and the one-variant trigger and cancel rule of a wait.

/// The state of a wait. `Open` is the only state that settles, once, into one of the others.
#[derive(serde::Serialize, serde::Deserialize)]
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

/// The state of an operation on a destination.
#[derive(serde::Serialize, serde::Deserialize)]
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

/// The state of a claim.
#[derive(serde::Serialize, serde::Deserialize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClaimState {
    /// Stated and not yet checked.
    Claimed,
    /// Checked and upheld.
    Verified,
    /// Checked and contested.
    Disputed,
}

/// The state of a task.
#[derive(serde::Serialize, serde::Deserialize)]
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

/// The state of an inbox event.
#[derive(serde::Serialize, serde::Deserialize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventStatus {
    /// Stored and not yet handled.
    Pending,
    /// A step continued the event, or the event completed a wait.
    Handled,
}

/// Who stated a link.
#[derive(serde::Serialize, serde::Deserialize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// A program that extracts links from source material.
    Extractor,
    /// A model run.
    Agent,
    /// The owner.
    Owner,
}

/// What settles a wait as completed.
#[derive(serde::Serialize, serde::Deserialize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trigger {
    /// A completion event that carries the wait's correlation id.
    CompletionEvent,
}

/// What cancels a wait.
#[derive(serde::Serialize, serde::Deserialize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CancelRule {
    /// The wait is cancelled together with its task.
    WithTask,
}
