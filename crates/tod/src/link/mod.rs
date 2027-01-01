//! `acp::turn` exchanges lines with the wrapped agent program for one prompt and returns the outcome as `TurnEnd`.

pub mod acp;
mod frame;
#[cfg(all(
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]
pub mod http;
mod members;
pub mod names;
#[cfg(all(
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]
pub mod run;
pub mod shape;
pub mod stream;

pub use frame::{
    BODY_MAX, DOCUMENT_MAX, FrameFault, LinkFrame, WORDS_MAX, read_answer, read_link, read_names,
    write_answer, write_call, write_end, write_failed, write_names,
};

/// How a turn ended: `Failed`, or one of the Agent Client Protocol's five stop reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum TurnEnd {
    Failed = 0,
    EndTurn = 1,
    MaxTokens = 2,
    MaxTurnRequests = 3,
    Refusal = 4,
    Cancelled = 5,
}

/// How the program of a failed turn ended. `Killed` is signal 9 where the link had seen no end ahead of its own kill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramEnd {
    Exit(i32),
    Signal(i32),
    Killed,
}
