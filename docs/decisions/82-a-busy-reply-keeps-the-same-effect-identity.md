# A busy reply keeps the same effect identity
Area: Worker loop

This replaces the retry guidance in `82-the-relay-answers-contention-with-busy.md`. Decision 4 of #72 describes
`Busy` as a call that committed nothing, while the error table in #82 maps every `Contended` to `Busy`. Those
statements disagree when contention occurs after a send. The host keeps #82's wire mapping and the run must
reuse the same action identity. For a multi-step effect request the tag describes the failed step, not evidence that
the whole request made no change. The intent can be durable before dispatch starts. The dispatch mark can also
be durable and the destination can receive the send before contention prevents the outcome commit.

A run retries the same logical action. The host recovers its operation ID, looks up a dispatched effect at the
destination, and can confirm an existing receipt. Treating `Busy` as permission to start a different action
would discard that identity. A retry of the same action after a successful send with a contended outcome commit
is covered by `effect_is_replied_as_a_state_when_its_outcome_was_lost_or_raced`: the operation is confirmed
and the destination records one send across both attempts.
