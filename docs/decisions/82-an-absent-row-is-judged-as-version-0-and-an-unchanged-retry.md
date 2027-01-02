# An absent row is judged as version 0, and an unchanged retry keeps its way to the send
Area: Tasks, ledger and gate

This adds to and narrows the replacement's budget of `11-a-send-mark-takes-three-store-versions-of-its-operation.md`,
which keeps its bytes. That entry gives every request over an `Intended` row a budget of four store versions, the
replacement's own put and the three of its send, and answers `OutOfRange` where the four do not fit. This entry keeps
the budget. It extends the judgment to an absent row, and it exempts the request that would store the row's own bytes
again. It stands beside `82-version-room-is-judged-by-the-store-s-bound.md`, which measures every budget by the record
store's `max_version`; that entry's sentence on a new intent is corrected in place with this change.

The reason is findings C5 and C4 of the seventh short review round on pull request 151, both confirmed at high on the
edge of a store's bound. The decision panel held both declines, each with one change, by its rulings
`ask:decline.20261215-000520-ahrav_tod_151.C5` and `ask:decline.20261215-000520-ahrav_tod_151.C4`.

**An absent row is judged as version 0.** A new intent is put under `Absent` and stored at version 1, and its send
takes versions 2 to 4. It took no room judgment, so on a store whose bound is below 4 the intent was stored and its
send was refused `OutOfRange`: a request was admitted that could never be sent, and a step could mark its event
handled beside it. `puts_intent` in `crates/tod-kernel/src/tasks/mod.rs` and `plan_effect` in
`crates/tod-kernel/src/ledger/mod.rs` now count an absent row as version 0 and ask the same four,
`has_version_room(0, 4, max)`. With fewer, a continuing or parking step answers `OutOfRange` ahead of its size
judgment and of every payload put, and `request_effect` answers it ahead of its payload put: no record is written, no
commit is tried and no blob is put. A stored row past `Intended` stays exempt and takes no put. The in-memory store
states `u64::MAX` and SQLite `i64::MAX`, so on both every answer stands as it did.

**An unchanged retry keeps its way to the send.** A request over an `Intended` row is planned as a replacement. Where
the intent's commit applied and its answer was lost, the run asks the same bytes again; on a row within four versions
of the bound that retry was refused `OutOfRange`, the worker's relay mapped the refusal to `Invalid` ahead of
`dispatch`, and a write whose three send versions fit was never sent. In `plan_effect`, where the room for four is
short and the stored `Intended` row already names the leased task, its scope, the request's destination and the hash
of the bytes the put would store, the plan is now `None`. Nothing is put, `request_effect` answers the stored id once
the task's version stands across its two reads, as it answers for a row past `Intended`, and `dispatch` judges its
three versions. For `owner` the bytes are the envelope, so the comparison reads the scope row of the task's scope and
hashes the envelope of the task's id, that scope's id, the row's name and the request's bytes. A request that changes
the task, the scope, the destination or the bytes keeps `OutOfRange`, at the point of the order where it stood:
ahead of the owner side's `Unavailable` and of the scope's `NotFound`. A request to `owner` whose scope row is absent
or of another compartment than the task's is not shown unchanged and keeps `OutOfRange`; a failed read of that row
answers `Unavailable`. With room for four every request is planned as it was, an unchanged one included: the row
takes a version, and the commit puts the task.

**A refusal over a stored row stands on the versions read.** By the ruling
`ask:decline.20261215-035624-ahrav_tod_151.C3` on finding C3 of the eighth short round, `request_effect` keeps the
operation's read version and, where the plan answers `OutOfRange` over a stored row, checks the task's and the
operation's versions again: where either moved it plans again, so the next plan reads the settled row and answers its
id, and `OutOfRange` stands only where both hold. The window was a peer under the same lease, a step that parks the
task and rewords the intent behind the request's read of the task, or a dispatch and a renamed scope row ahead of the
scope read; `a_retry_that_read_its_task_before_a_park_reworded_the_row_answers_the_operation` and
`a_retry_over_a_row_dispatched_and_a_scope_renamed_under_it_answers_the_operation` in
`crates/tod-kernel/tests/verbs.rs` hold both, on stores capped at 5 and at 4. The limit below stays: the step's
preflight keeps `OutOfRange` for an unchanged effect over a tight `Intended` row.

What the two rules leave. The step's first pass keeps the four for every effect over an `Intended` row: on a row
within four versions of the bound, a continuing or parking step that names an unchanged effect answers `OutOfRange`,
where `request_effect` with the same bytes answers the stored id. The envelope of an effect to `owner` holds the name
of the task's scope row, and the first pass reads no scope row: by
`82-a-step-judges-its-effects-and-its-size-before-it-stores-a-pa.md` every load of a step stands ahead of its first
version judgment. That entry says the first pass judges each loaded row as `plan_effect` does; read it with both
changes, a new intent refused there as in `plan_effect`, and an unchanged effect judged by its row's version alone.
The way to the send is not touched, since the relay reaches `dispatch` from an effect request alone and a step's
effect is an intent. The exemption answers an id and reserves nothing: a row closer than three versions to the bound
still answers `OutOfRange` at `dispatch`, and the gate judges the send there as for any other. The comparison is by
`ContentHash::of`, the hash the blob store port's `put` returns. A stored row under the request's id that names
another destination is one no verb writes, and the comparison refuses it.

The cases. In `crates/tod-kernel/tests/verbs.rs`, over `NoScan::capped` of the test support:
`a_new_intent_judges_its_version_room_by_the_bound_the_store_states` asks a new effect through `request_effect`, a
continuing step and a parking step on stores capped at 3 and at 4. At 3 each answers `OutOfRange` with no record, no
commit attempt and no blob put, and a step's event stays `Pending`; at 4 each stores its intent, the send's `Unknown`
outcome takes version 3 and its receipt version 4, and a further request on the bound leaves the settled row as
stored. `a_step_judges_a_new_intent_s_version_room_ahead_of_its_size` parks with a new effect and as many new waits as
the transaction bound: `OutOfRange` at 3, `TooLarge` at 4.
`an_unchanged_request_three_below_the_bound_answers_its_operation_and_is_sent` plants the row at 5 under a bound of 8:
a row that names another task, scope, destination or payload hash, one changed byte, and the same bytes through a
continuing and a parking step each answer `OutOfRange` with nothing written; the same bytes through `request_effect`
answer the operation with no commit attempt and no blob put, and the send settles with its receipt at 8. A parked
task answers `IllegalTransition`, and at two below the bound the request answers the id and `dispatch` answers
`OutOfRange`. `an_unchanged_request_to_owner_is_judged_by_the_envelope_of_its_scope_row` does the same for `owner`:
one changed byte, a renamed scope row, an absent scope row and a scope row of another compartment keep `OutOfRange`,
and the unchanged request is sent as its envelope. `an_unchanged_request_answers_under_the_task_version_it_read` moves
the task's row behind the operation's read, and the answer comes from a second plan. In
`crates/tod-kernel/tests/acceptance_p5_loop.rs`, `unchanged_effect_asked_again_at_the_stores_bound_is_sent` runs the
worker's relay over a fixture store that states 4: the intent's commit applies and answers `Unavailable`, the reply is
the refusal `OutcomeUnknown` and nothing is sent; one changed byte is answered `Invalid` with `OutOfRange`, no payload
put and no commit attempt; the same bytes reach `dispatch`, one send goes out, the reply names the stored operation,
and the receipt takes version 4. Each case runs over a wrapper of the in-memory store; no case runs the kernel over
SQLite at its bound.
