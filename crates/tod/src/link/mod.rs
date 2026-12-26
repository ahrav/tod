//! `acp::turn` exchanges lines with the wrapped agent program for one prompt and returns the outcome as `TurnEnd`.

pub mod acp;

/// How a turn ended: `Failed`, or one of the Agent Client Protocol's five stop reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum TurnEnd {
    Failed,
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Cancelled,
}
