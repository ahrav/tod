# A step over the bound is judged by the size rule before it stores a payload
Area: Tasks, ledger and gate

Two entries meet in `plan_leased` of `crates/tod-kernel/src/tasks/mod.rs` once ticket 82's branch holds ticket 172's:
"A step judges its effects and its size before it stores a payload"
(`82-a-step-judges-its-effects-and-its-size-before-it-stores-a-pa.md`) and "A step is refused TooLarge only where every
row its commit names stands" (`172-a-step-is-refused-toolarge-only-where-every-row-its-commit-n.md`). The first counts
the entries of a continuing or parking step's commit ahead of the first blob put and answered `TooLarge` from the count
alone. The second lets `TooLarge` stand only where each new wait's lookup repeats and every row the commit would check
or put stands, and made that check behind the task's put, after the payload puts. Joined by git with no conflict, the
count answered ahead of the size rule, and 13 cases of ticket 172 in
`crates/tod-kernel/tests/acceptance_p3_finish.rs` failed. This entry is the join of the two for a step that continues
or parks. Each ticket keeps what it owns: ticket 172 the rule of a size refusal (R9 and R10), ticket 82 that a step
whose commit would pass the bound stores no payload.

**The rule.** A continuing or parking step whose count passes `TRANSACTION_BOUND` stores no payload and falls under
the size rule at that point. The plan repeats the lookup of each new wait (`finds_again`), reads again each row of
the entries planned so far (`stands`: the checks, then the puts of the new waits), and then reads the row of each put
that would follow, in the commit's order: each intent's operation under the expectation its load read, absence or the
stored version, each handled event under the version the plan read, and the task's row under the version read with
the lease. Where every lookup and row stands the step answers `TooLarge`, which stands after the fence accepts the
lease once more. Where one differs the step plans again, within the call's one budget of plans. The keys read and
their order equal those of the size check on the complete transaction, since behind the count a continuing or parking
step adds those puts and no check, and the count equals that transaction's length.

**The two entries.** Ticket 82's entry is corrected in place, since it has not landed: "A count above
`TRANSACTION_BOUND` is refused with `TooLarge`" gains the condition of the rule above. Ticket 172's landed entry keeps
its bytes. Its sentence "the size rule's `TooLarge` follows the payload puts" and its paragraph "What a refusal
leaves" hold for a finish and for no step that continues or parks, since such a step over the bound stores no payload,
in a plan that answers `TooLarge` or in one that plans again. Its sentence "The step's plan makes the check once its
transaction is complete" holds for a finish; a continuing or parking step makes the check at its count. The size
check behind the task's put stays in the code and is the finish's.

**What holds it.** No expectation of either ticket's cases changes. With the count answering `TooLarge` at once, as
ticket 82 had it, the 13 cases of ticket 172 that drive a park or a continuing step over the bound fail; with the
join they pass, among them `a_step_over_the_bound_with_nothing_moved_answers_before_its_commit`, which counts the
reads of the task row, and `a_step_over_the_bound_finds_a_completion_past_a_page_again`, which counts the pages of the
repeated lookups. With the count removed, ticket 82's `step_past_the_transaction_bound_stores_no_payload` fails.
Four cases count the blob store's puts in a step over the bound whose row moved: the stepping handle's blob log
holds none in `a_step_over_the_bound_whose_row_moves_in_each_plan_is_contended`,
`a_park_over_the_bound_whose_witness_settled_plans_again` and
`a_step_over_the_bound_with_a_rebound_event_plans_again`, and in
`a_step_over_the_bound_beside_a_dispatched_operation_plans_again` it holds the 62 payloads of the plan that fits
alone; the code returns ahead of `plan_effect` on both paths.
