# Version room is judged by the store's bound
Area: Tasks, ledger and gate

This replaces the measure of the version budgets in `11-a-send-mark-takes-three-store-versions-of-its-operation.md`
and keeps that entry's budgets, its exemptions and its order of `dispatch`'s refusals. That entry counts each budget
against "the largest version", the range of a `u64`, and the code followed it: each judgment asked only whether the
row's version plus its budget overflows. Three more landed entries speak of that measure and keep their bytes:
`11-the-reference-kernel-s-verb-bodies.md`, whose bullet on `dispatch` and whose line on `OutOfRange` cite that
budget; `71-the-command-line-its-exit-statuses-and-its-lines.md`, which counts a pause's two versions "against the
largest version as the ledger counts the three of a send"; and `71-pause-reserves-versions-within-the-store-limit.md`,
which gave the record store port `RecordStore::max_version` and moved the pause to it. This entry moves the ledger and
the step to the same bound. Of this ticket's own entries, `82-a-step-judges-its-effects-and-its-size-before-it-stores-a-pa.md`
states the step's copy of the replacement's budget "at four below the largest version"; read "the store's bound" there.

The reason is finding C3 of the sixth short review round on pull request 151, whose decline the decision panel held
with this change named. A store states the largest version it guarantees: the in-memory store states `u64::MAX`,
SQLite states `i64::MAX`, and a wrapper may state less. Under a bound below `u64::MAX` the overflow test admits a
write whose receipt has no version. On a store whose bound is 4, a replacement takes an `Intended` row from 1 to 2,
the mark takes 3 and an `Unknown` outcome takes 4; the receipt's put then conflicts on every attempt, and the
operation of a write the destination accepted stays `Unknown`, against invariant 2's sentence that a late receipt
settles the operation.

The rule: version room is judged by the store's bound at every place that plans a write of an operation's row. One
function of the kernel, `has_version_room` in `crates/tod-kernel/src/ledger/mod.rs`, answers whether a row at
`version` has `needed` versions left under `max`: the sum of `version` and `needed` exists in a `u64` and is at most
`max`. Each place passes the record store's `max_version()` as `max` and answers `OutOfRange` where the room is short,
at the point of its order where it answered before. There are four places and three budgets:

- `puts_intent` in `crates/tod-kernel/src/tasks/mod.rs`, where a continuing or parking step judges each replacement
  of an `Intended` operation ahead of the step's first payload put: four versions, the replacement's own put and the
  three of a send. It takes the bound as a parameter.
- `plan_effect` in `ledger/mod.rs`, the replacement that `request_effect` and the step's second pass plan: the same
  four, ahead of the payload put.
- The mark of `dispatch` on a `Dispatched` row whose lookup finds a held write: one version, for the confirmation.
- The mark's send check, for a first send and a send again: three versions, for the mark, the outcome, and the
  receipt or the lookup that settles an `Unknown` outcome.

An answer that only reports a stored state keeps no budget: `Confirmed` and `Failed` return the state and `Unknown`
returns `OutcomeUnknown` at every version, the bound included. On the in-memory store every answer stands as it did,
since its bound is `u64::MAX`.

What the rule covers and what it leaves. A budget reserves the versions of the call's own commits, as the entry of
ticket 11 says; a writer outside the kernel's verbs that moves the row between the judgment and the settlement can
still take one. A new intent is judged as a row at version 0 with the replacement's four, by
`82-an-absent-row-is-judged-as-version-0-and-an-unchanged-retry.md`: on a store whose bound is below 4
`request_effect` and a continuing or parking step answer `OutOfRange` and store nothing; the same entry exempts a
request that would store an `Intended` row's own bytes again. The outcome
put, `record_receipt` and `reconcile` judge no room: they write under the version they read, inside the room the mark
reserved. Each send attempt still takes one version, so a row near the bound can end `Dispatched` with fewer than
three left and need a cancel of its task. The two statements of the replacement's four, `REPLACEMENT_VERSIONS` in
`tasks/mod.rs` and `1 + SEND_VERSIONS` in `ledger/mod.rs`, stay two constants behind the one function.

The cases stand in `crates/tod-kernel/tests/verbs.rs`, over `NoScan::capped` of the test support, a wrapper that
states a bound and answers `Conflict` to a commit with a put past it. The first four run at the bounds 8,
`i64::MAX` and `u64::MAX - 1`, with the operation's row planted by the store's fixture route; the fifth runs on one
store capped at 4, with its row at the version 1 of the intent's own put.
`a_replacement_judges_its_version_room_by_the_bound_the_store_states` replaces through `request_effect`, a continuing
step and a parking step: at four below the bound the replacement is stored and sent, and an `Unknown` outcome's
receipt lands on the bound; at three below it is refused with nothing written, no payload put and no destination
call. `a_send_judges_its_version_room_by_the_bound_the_store_states` does the same for a first send and a send again
at three and at two below the bound, where the refused send again makes its lookup and no delivery.
`a_held_write_s_confirmation_judges_its_version_room_by_the_bound_the_store_states` confirms a held write at one below
the bound and refuses it on the bound, behind the lookup and with no delivery.
`a_state_only_answer_takes_no_version_at_the_bound_the_store_states` answers from the state on the bound.
`on_a_store_capped_at_four_no_write_is_sent_whose_receipt_has_no_version` runs every commit of the finding's schedule
through a store whose bound is 4: both replacements are refused, the send of the bytes the row holds takes versions
2 and 3, and its receipt takes 4. The cases of the `u64` bound in that file keep their expectations.
