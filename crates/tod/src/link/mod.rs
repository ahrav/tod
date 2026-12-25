pub mod acp;

/// How a turn ended: `Failed`, or one of the Agent Client Protocol's five stop reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnd {
    Failed,
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Cancelled,
}
