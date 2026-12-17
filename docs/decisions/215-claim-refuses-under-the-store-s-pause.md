# Claim refuses under the store's pause
Area: Kernel verbs

`claim` reads the store's own scope row first, through `load_store_scope`, the loader that `bind`, the dispatch
mark, `publish_denial` and `status` read it by, and answers the new error `KernelError::Paused` while that row
holds a pause time. The read stands ahead of every other answer: on a paused store `claim` reads no task and no
clock and commits nothing, for a pending, a done, a held, an unknown task and a task at the restart bound alike. A
failed read of the row, or a row whose fields other than `created_at` and `paused_at` differ from `Scope::store`'s,
answers `Unavailable` with nothing written. `claim` reads no scope of the task's chain, so a pause on the task's own
scope or an ancestor refuses no claim; a chain's pause holds back `bind`'s new tasks and the dispatch mark, as
`70-bind-and-the-dispatch-mark-honor-the-store-s-pause.md` has it.

A granted claim's one commit checks the store's row at the version read, or as absent where no row was stored,
beside the task's put, in the pattern of `bind`. A pause that commits between the read and the commit fails that
commit with `Conflict` on the store's key; the kernel's attempt loop reads again, and the next attempt answers
`Paused` with the task row unchanged. The commit of a refusal's note at the restart bound carries the same check,
so a pause that commits inside a refusing claim also answers `Paused` with no note; the text's blob put ahead of
that commit may stand, as it may beside a step that wins the race. Each attempt reads the row again and answers by
what it reads: where a pause and a resume both committed inside the call, the next attempt reads a row that holds
no pause and grants. A pause that conflicts the last of the kernel's attempts answers `Contended`, the kernel's
answer when a call spends its attempts, with nothing granted. That answer is an exception to acceptance line A4 of
the ticket and to its rule R8, by the decision panel's ruling of 16 December 2026: a claim that spends all its
attempts answers `Contended` whatever conflicted its last attempt, grants nothing and writes no record, and the
next claim answers by the store's row. The form weighed against the read is an answer of
`Paused` from the conflict alone: the store's row has two writers, the operator's `pause` and `resume`, and that
form's whole cost, where a pause and a resume both commit inside one claim, is one refused claim. No case plants
that pair, and this entry holds the sentence.

`renew` and `commit_step` read no pause. A lease granted before a pause renews and commits its steps under it, and
a step judges its lease by the token and the fence alone, so it also commits under an expired lease that nobody
took. The case of EK-12, `acceptance::p8::a_pause_changes_no_other_verb`, lifts the store's pause around each of
its three claims, a claim through a second handle answering `Paused` ahead of each lift, and its read table holds
one read of the store's row for each claim and none for every other verb.

**The answers of `claim`, in order.** The first that holds: the store's row (`Paused`, or `Unavailable`); an absent
task, `NotFound`; a done or cancelled task, `IllegalTransition`; half a lease, `NotLeased`; the clock read
(`Unavailable` where it fails); another worker's live lease, `LeaseHeld`; a `grants_since_step` at or above
`RESTART_BOUND`, `RestartBound`; then the two `OutOfRange` checks of the token and the expiry. `LeaseHeld` judges
another worker alone, so a holder's claim of its own live lease at the bound reads `RestartBound`.

**Where the two answers go.** Three matches of the kernel sort every `KernelError` with no wildcard arm and name
both: the error's printed text (`the store is paused`, `the task reached its restart bound`); the step's
`is_refusal`, which answers false for both; and the worker relay's `map`, where both join `LeaseHeld`, the other
answer that `claim` alone gives, in the arm that answers `RunRefusal::Invalid`. No relayed verb calls `claim`, so
that arm is unreachable today. The worker's seek moves past each to its next task, as it moves past `LeaseHeld`,
and ends a pass on `Unavailable` alone. The simulation rig's `classify` sorts both as `Class::Refused`, ahead of the
wildcard arm that would fail a simulation case as unclassified. The binary's operator module holds one match over
`KernelError` with a wildcard arm, in `cancel`; it matches the answer of `cancel_task`, which calls no `claim`, so
neither new error reaches it.

**What a claim costs.** Before this change a granted claim made one get (the task), one clock read and one commit
of one put. A granted claim now makes two gets (the store's row, then the task), one clock read and one commit of
one check and one put, the four port calls of the rig's `CLAIM_CALLS`. A claim refused under the pause makes one
get. A claim refused at the bound makes three gets (the store's row, the task, the note) and one clock read, and
the first refusal of a stand one blob put and one commit more. A seeking pass over a full page of 64 tasks at the
bound costs 64 refused claims and reads `Idle`.

**The engine's cases that pinned a claim's three calls.** Five cases of the simulation rig's engine, from ticket
28 on the default branch, rest on the claim's earlier calls, and each keeps every assertion at the new figures.
The worker of one planned task with one effect row makes 31 port calls for its bind, claim, step, dispatch and
finish, where it made 29: one more get in `claim`, the store's row, and one clock read in the `dispatch` that
stores an outcome, which ticket 205's entry on the receipt brings
(`205-the-verbs-write-a-task-s-first-trace-entry-and-an-outcome-s.md`). So
`eight_deliveries_of_one_planned_key_finish_inside_the_bound_with_its_intake_term` reads `[57, 31, 0]` and 88
calls in the liveness phase, and in `a_delivery_past_the_bound_with_its_intake_term_fails_with_liveness_bound`
five stray deliveries end at 123 calls, `PLANNED + INTAKE - 3`, while the sixth still ends with `liveness-bound`
at 126; the figures of `28-a-run-that-plans-a-task-adds-its-intake-cost-to-the-liveness.md` are the kernel's
before this change. The watch of
`row_13_counts_no_fence_behind_a_nested_put_that_grants_the_other_slot_nothing` forges its put behind
the claim's read of the task, its second get, where it read the first. Two cases hold a seed of the fault plan's
schedule: `a_lease_whose_claim_reply_was_lost_moves_the_liveness_clock_past_its_exact_expiry` takes seed 2242,
where it took 826, the first of cohort 2 among the seeds 0 to 7,999 at which the case holds on the merged tree
(the others are 255 and 6447 of cohort 7 and 3042 of cohort 2), and
`a_claim_whose_commit_a_clock_move_overtakes_is_still_a_grant` takes 146 and 186, where it took 165 and 335,
the first two of the 21 seeds below 4,000 at which the fault plan answers the claim's commit with a clock move
past the new expiry with the oracle on and off. Ticket 194's landed entries name seed 6 for the second schedule
of `a_dispatch_that_commits_nothing_inside_the_marking_dispatch_leaves_no_attempt_open`, in the sentence "At
seed 6 every port call of the second slot proceeds except its commits" of
`194-the-oracle-judges-invariant-11-by-the-rule-fact-paths.md` and the sentence "The scripted case of a nested
`dispatch` runs a second schedule at seed 6" of
`194-the-probe-s-checks-of-the-cases-of-invariant-11-and-the-limi.md`, and with this ticket's read of the store's
row in `claim` the case holds seed 17 beside seed 35, where those sentences have seed 6.

**The other half of #72's question.** #72 asked whether a pause stops a worker's claims and a run's model and tool
calls. The claims half is this entry. For the calls half: a lease taken before the pause finishes its step, and the
fixed run of this increment makes no model call and no tool call, so that half returns with the first run that
makes one.
