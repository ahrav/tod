# A step judges its effects and its size before it stores a payload
Area: Tasks, ledger and gate

This narrows two sentences of "The order of `commit_step`" in
`58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md`: "Within one plan, every refusal the kernel
judges stands before the first blob put", and the case that entry leaves, a payload blob that no record names "where
`TooLarge` comes from the store's answer to the commit, which comes last". The decision panel did not confirm the
decline of review findings C53 of round 1 and C28 of round 2 on pull request 151, and the lead took the change.

A step that continues or parks plans its effects in two passes (`plan_leased` in
`crates/tod-kernel/src/tasks/mod.rs`). The first pass loads the stored operation of every action the step names, in the
order of the operation ids, each judged by the compartment rule of `stored_operation`, and then judges each loaded row
as `plan_effect` does ahead of its blob put: an operation past `Intended` takes no put, and a replacement whose put
would leave a send fewer than three store versions is refused with `OutOfRange`. Every load stands ahead of the first
version judgment, so a load's refusal, `Unavailable` for a failed read or `WrongTask` for a stored operation of another
compartment than the task's, answers ahead of `OutOfRange` for any row, ahead of the count and ahead of every payload.
The case `a_step_refuses_a_row_of_another_compartment_behind_a_replacement_out_of_range` of
`crates/tod-kernel/tests/verbs.rs` names a replacement out of its version range at the lower operation id and a row of
another compartment at the higher one: a continuing step and a parking step answer `WrongTask` and put no payload, and
with the second row moved into the task's compartment the same steps answer `OutOfRange`. Then the plan counts the
entries of its commit: the fence, the put of each new wait, a park's witness check, one put for each intent, one for
each handled event and the task's put. A count above `TRANSACTION_BOUND` is refused with `TooLarge` only where every
row the commit would check or put stands and each lookup repeats, as ticket 172's rule has it; otherwise the step plans
again. The `TooLarge` answer stands after the fence accepts the lease once more, as decision 58 has it. The entry
`82-a-step-over-the-bound-is-judged-by-the-size-rule-before-it-s.md` gives the join with that rule. The second pass
then calls `plan_effect`, which stores each payload and plans the put of its operation.

So a step that names an effect whose replacement is refused stores no payload of the effects before it, and a step
whose commit the store would refuse for its count of entries stores no payload. Before this change a relayed step of
63 new effects stored 63 payloads and was refused with no operation recorded. The relay answers such a step as the
refusal invalid and keeps the run, so a run could ask it again at every turn up to its turn cap.

What stays as decision 58 states it: a plan whose commit meets a conflict, a fence or a port failure after its
payloads were stored leaves them with no record that names them, and a replacement of an `Intended` operation drops
the last reference to the payload it replaces. The clock read of a new operation in `plan_effect` follows that
operation's blob put, so a failed read there ends the step with `Unavailable` after the puts before it. A finishing
step plans no effect and stores no payload. `request_effect` plans one effect and keeps the order of `plan_effect`.

Behind its loads the first pass states the version rule of `plan_effect` a second time, as `REPLACEMENT_VERSIONS` in
`tasks/mod.rs`: four, the replacement's own put and the three versions of a send ("A send mark takes three store
versions of its operation"). The step that made this change was bound to leave `ledger/mod.rs` as it was; one function
there that both callers share is named to the lead as a follow-up. Two cases of `crates/tod-kernel/tests/verbs.rs` hold
the figure from both sides: `a_payload_replacement_that_leaves_a_send_three_versions_is_sent` commits a step's
replacement at four below the largest version, and
`a_step_whose_later_effect_is_refused_stores_no_payload_of_an_earlier_one` refuses a step at three below with the
earlier effect's payload unstored.

The case `step_past_the_transaction_bound_stores_no_payload` of `crates/tod-kernel/tests/acceptance_p5_loop.rs` relays
a continuing step of 62 new effects, which commits 64 entries, and one of 63. The second is answered as the refusal
invalid with `TooLarge` in `Turn::refused`: no record changes, the worker's blob store takes no `put` call and holds
none of the step's payloads. Three further legs hold the count's other terms: a step of 61 new effects that marks an
event fills the bound and commits, one of 62 that marks an event is refused with no payload stored, and one of 62
beside a reworded effect that was sent commits, since an operation past `Intended` adds no entry. The legs answer two
mutants of the count that a mutation run over this change's lines left alive: one counted an operation past
`Intended`, and one subtracted the marked events.
