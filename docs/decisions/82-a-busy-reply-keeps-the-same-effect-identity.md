# A busy reply keeps the same effect identity
Area: Worker loop

This replaces the retry guidance in `82-the-relay-answers-contention-with-busy.md` and that entry's mapping of a
`Contended` that `dispatch` returns. Decision 4 of #72 describes `Busy` as a call that committed nothing, while the
error table in #82 maps every `Contended` to `Busy`. Those statements disagree once `dispatch` has begun. The intent
is durable before dispatch starts. The dispatch mark can also be durable, and the destination can receive the send
before contention prevents the outcome commit.

The lead's ruling between #72 and #82, on finding C2 of the third review round on pull request 151: decision 4 of
#72 stands whole, so a busy reply committed nothing. A `Contended` of `dispatch`, in a turn whose relay called
`dispatch`, is answered as the refusal outcome unknown. Every other `Contended` maps to busy, as #82's table has it:
for an effect request that is a `Contended` of `request_effect`, before its intent commits. The relay passes
`Turn::dispatched` to its map. `Turn::refused` records `Contended` in both cases, and the rustdoc of
`RunRefusal::Busy` keeps unit U1's words, "Contention stopped the call before it committed."

A run retries the same logical action after either refusal. The host recovers its operation ID, looks up a
dispatched effect at the destination, and can confirm an existing receipt. Starting a different action would discard
that identity. The case `effect_is_replied_as_a_state_when_its_outcome_was_lost_or_raced` of
`crates/tod-kernel/tests/acceptance_p5_loop.rs` holds a successful send with a contended outcome commit: the reply
is the refusal outcome unknown beside a `Dispatched` row and one delivered send, the retry of the same action
confirms the operation, and the destination records one send across both attempts.
`effect_contended_after_its_intent_answers_outcome_unknown` holds a contended mark behind the stored intent, with no
send, and `effect_contended_before_its_intent_answers_busy` holds the busy side: the intent's own commits conflict,
`Turn::dispatched` is false and no operation is stored.
