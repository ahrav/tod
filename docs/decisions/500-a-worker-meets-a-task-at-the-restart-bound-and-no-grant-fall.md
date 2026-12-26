# A worker meets a task at the restart bound, and no grant falls inside its rest
Area: Simulation rig

The kernel rests a task that took eight grants with no committed step between them, by
`337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md`, and a seeking worker passes by a listed row that it
knows to rest, by `472-a-seeking-worker-passes-by-the-tasks-it-knows-to-rest-at-the.md`. No listed case that steps a
worker brought a task there by design, so no line of the seed run judged either. No line of the kernel, the core or a
store changes, and the entry adds no record to the catalog of issue 17.

**The step behind a lost lease.** `roles::worker::Stepper::step` answers `Did::Acted` behind a pass that ended by a
lost lease, `PassKind::Ended(EndCause::LeaseLost)`, whether or not the pass moved the stamp. A slot that died inside
the pass still answers `Did::Idle` ahead of that. The next step makes its pass unless `held_back` answers idle ahead of
it. Such a pass commits nothing where its renewal is refused, so before this change the role rested behind it: at once
where `World::sweeps` read 0, and else once that count of slack passes was spent. The seeking pass that would claim the
planned task again then waited for the stamp to move. A second claimant beside the worker makes such passes, and a rest
behind one in the liveness phase leaves planned work open. A pass that ended with no put by another cause keeps its
rest.

The unit row is `a_pass_that_ends_by_a_lost_lease_is_followed_by_the_next_pass_on_an_unmoved_stamp`, in the test module
of `roles/worker.rs`. The worker claims its task, another worker's kernel claims it past that expiry, and the clock
passes the second expiry too. The next step answers `Did::Acted` on an unmoved stamp and counts one `pass.ended` and no
`pass.swept`, and the step behind it claims the task again. The row is red on the stepper of before this change, which
answers `Did::Idle`.

The row `a_slot_that_dies_in_a_pass_that_ends_by_a_lost_lease_answers_idle`, in the same test module, holds the dead
slot's answer. It brings the worker to the same step and crashes the slot at each port call of that step in turn. Each
crash ends in `Did::Idle` and a dead slot, with no `pass.ended` for a crash at the first call and one for a crash at any
later call. With no crash the step answers `Did::Acted`. The row is red where the stepper tests the lost lease ahead of
the dead slot.

*Its control is equality.* No pass of a case that the base lists ends by a lost lease. That is a reading: the worker
alone claims in the two worker cases and their plan cancels no task, so no token of a held task rises, and a held task
stays `Running` up to the worker's own park or finish. On the code of the commit that brings this step, with the oracle
on, each of the 14 cases gives the base's line in every field at each of the seeds 0 to 9,215, 129,024 lines. Each of
the two worker cases, `scenarios::waits::I6_WORKER` and `I6_PAGED`, does so at each of the seeds 0 to 65,535, 131,072
lines.

**The clause.** `slot::rests(before, after)` reads the two snapshots around a judged change. A grant is an applied
commit after which a task's `grants_since_step` and `fencing_token` are both higher than in the snapshot ahead of it;
`Kernel::claim` alone writes one. Each grant of a task whose earlier row stands at `slot::REST_BOUND` grants or above
counts one premise under `rests`. The count is stored at zero too, so each judged line names it in `premises=`. Clause
`rest.early` fails at the task's key where the earlier row holds no `lease_expires_at`, or where the later snapshot's
time is at or before that expiry plus ten lease terms, 300,000 ms. `Run::judge` joins it where it joins `woke`: for
every judged change with an earlier snapshot, with the oracle on alone. The count is a premise and no witness, since a
witness counts with the oracle on and off alike.

*Its figures are the rig's own*, three constants beside the function, and it reads no item of `tod_core::verbs` and no
function of the kernel, since a wrong kernel can change those. `rests` and `roles::restarts` both read them. They equal
`RESTART_BOUND`, `LEASE_TERM_MS` and `REST_TERMS` of the core. The unit row
`the_rig_s_figures_of_a_rest_equal_the_core_s_at_the_bound` compares each with its constant and their product with
`rest_ms` at the bound, so a kernel ticket that moves one turns it red. The landed entries state each figure:

- The bound, 8: `215-claim-refuses-a-task-at-the-restart-bound.md`, "A task takes at most `RESTART_BOUND`, 8, grants with
  no committed step between them."
- The lease term, 30,000 ms: `7-the-verbs-types-are-plain-values-in-tod-core-verbs.md`, which names `LEASE_TERM_MS`
  "(30,000, the lease term in milliseconds of the store's clock)".
- Ten terms of rest: `337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md`, whose table gives 10 at the counts
  8 and 9 and more above, and which says "The base is 300,000 ms and the ceiling 9,600,000 ms (2 h 40 min) of the
  store's clock."

So the clause fails no grant that the kernel's rule allows. A kernel ticket that shortens the base rest or moves the
bound moves these constants.

*The refused form* reads a grant from the token alone. A cancel raises the token of a task at the bound and grants
nothing, so that form fails the unchanged kernel. In a scratch copy of this ticket's first two commits it fails by
`rest.early` at seed 9,002 of
`sim::i6::a_step_over_the_bound_is_refused_under_its_lease` and at seed 29,346 of
`sim::i2::one_action_one_write_across_workers`, one line each over the seeds 0 to 40,959. Each failing line shows a task
that the change left `Cancelled` at a count of 8.

The unit rows stand in `rests_fails_a_grant_at_the_bound_up_to_ten_lease_terms_past_the_earlier_expiry`, in the module
`rules` of the tests of `slot.rs`, over two snapshots of two times, with a new expiry in the later row. Each row reads
the failures and the count of `rests` by index, so a build that stores no zero is red.

| The earlier count | The change | Past the earlier expiry | It ends in | Premises | It is red |
|---|---|---|---|---|---|
| 8 | a grant | 300,000 ms | `rest.early` | 1 | under a bound of 9, and where the comparison is strict |
| 8 | a grant | 300,001 ms | no failure | 1 | where the later row's expiry or the earlier snapshot's time is read |
| 9 | a grant | 300,000 ms, then 300,001 ms | the same two ends | 1 | where a premise counts at the bound alone |
| 7 | a grant | 1 ms | no failure | 0 | under a bound of 7 |
| 8 | the token alone rose | 1 ms | no failure | 0 | under the refused form |
| 8 | the count alone rose | 1 ms | no failure | 0 | where the count alone makes a grant |
| 8, with no expiry | a grant | the snapshot stands past 300,000 ms | `rest.early` | 1 | where no expiry passes, and where it is read as zero |
| 8, with an expiry 100,000 ms under the largest time | a grant | 99,999 ms | `rest.early` | 1 | where the sum of the expiry and the rest wraps |

`rests` walks the earlier tasks once and reads each later row once. It joins the failures of `rest.count` last, so an
early grant names the failure ahead of a miscounted one also where the miscounted task has the lower key. The row
`rests_judges_each_task_and_names_an_early_grant_ahead_of_a_miscounted_one` holds both over three tasks, one of them
unmoved.

The row `a_grant_inside_the_rest_or_off_the_count_fails_the_run_outside_a_pass`, in `engine/tests/passes.rs`, holds the
join in `Run::judge`. A slot commits a task that stands at eight grants again, with the oracle on and outside a pass. A
grant at 300,000 ms past the earlier expiry ends the run by `rest.early` with one premise, and 1 ms later it passes with
one. A raised token that leaves the count ends the run by `rest.count` with none. The row is red where `Run::judge` drops
the violations of `rests`, and where it judges `rests` for a pass's commits alone.

**The count clause.** `rests` holds a second clause, `rest.count`: a grant raises its task's count by one. It reads each
task of the earlier snapshot. Where the task's later row holds a higher `fencing_token`, is `Running` and holds a
`lease_expires_at`, the later `grants_since_step` must be the earlier one plus one, by a saturating add as
`Kernel::claim` adds; else the clause fails at the task's key. It judges a task at every count, and it counts no premise,
so the count under `rests` stays the count of grants at the bound. A grant that leaves the count, raises it by two or
sets it to 0 fails. Three changes are not judged: a cancel, which raises the token and leaves the task `Cancelled`; a
renewal, which leaves the token; and a raised token on a row with no expiry. `Run::judge` joins `rests` as before.

`rest.early` reads the count that the kernel stored. A kernel whose claim stops counting below the bound therefore
grants a task without end and never meets it, and `rest.count` fails that kernel at its first miscounted grant. Measured
outside this lane, a kernel whose claim stops counting at 7 passes every natural line under `rest.early` alone. With
this clause it and two variants of it fail by `rest.count`, in about 6,550 of 138,240 natural lines and in 63 or 64 of
the case's 95 lines of the seed run. The six planted kernels of "The rows" fail by the same rules, in the same counts, on
this ticket's first three commits and on the code with the clause, the term and the guard.

The unit rows stand in `rests_fails_a_grant_that_does_not_raise_the_count_by_one`, beside the rows above. Each later
snapshot stands 1 ms behind the rest of an earlier expiry, and the row is red without the clause.

| The earlier row | The later row | It ends in | Premises |
|---|---|---|---|
| `Pending` at a count of 3, token 4, no expiry | `Running` under token 5 and a live expiry, at 4; then at 3, at 5 and at 0 | no failure; then `rest.count` three times | 0 |
| `Running` at 3, token 4 | `Cancelled` at 3, token 5 | no failure | 0 |
| `Running` at 3, token 4 | the same row with a later expiry | no failure | 0 |
| `Running` at 3, token 4 | `Running` at 3, token 5, no expiry | no failure | 0 |
| `Running` at 3, token 4 | `Running` under token 5 and a live expiry, at 4; then at 3 | no failure; then `rest.count` | 0 |
| `Running` at 8, token 4 | `Running` under token 5 behind the rest, at 9; at 8; at 10 | no failure; `rest.count`; `rest.count` | 1; 0; 1 |
| `Running` at 7, token 4 | `Running` at 7, token 5 | `rest.count` | 0 |
| `Running` at `u32::MAX`, token 4 | `Running` at `u32::MAX`, token 5 | no failure, since the add saturates | 0 |

Two landed unit rows write a grant by hand and left the count, so the clause failed them. One added line behind each
raised token now raises the count too: in `taken_over` of `engine/tests/defining_commit.rs`, read by
`row_13_counts_no_fence_behind_a_nested_put_that_grants_the_other_slot_nothing`, and in `nested` and `kept_first_holder`
of `engine/tests/witness_table.rs`, both read by
`a_forged_commit_earns_nothing_and_the_kernel_s_own_commit_counts_once`. No assertion of either row changes.

**The role.** `roles::restarts::Restarts` is a second claimant beside the worker. It holds the plan and a count of
claims for each planned task. Its step is idle where the slot is dead or the phase is not `Phase::Fault`. Else it makes
one claim for the first planned task, in plan order, that is open, through `SlotContext::call` under `Verb::Claim` with
no lease value, and answers `Did::Acted`; with none open it is idle. `first_task` of `roles/worker.rs` finds a planned
task. A task is open where three things hold: its count of claims is under 16, twice the bound; its
`grants_since_step` is under `slot::REST_BOUND`; and either it is `Pending` and no other worker holds it under a live
lease, or the slot's worker holds it and it is `Pending` or `Running`. A lease is live while the store's time is at or
before its expiry. The role keeps no lease, renews none and commits no step. An answered lease counts
`restart.granted`, and `restart.bound` too where the row it read stood one grant under the bound. An error goes through
`roles::claim_class`: an unclassified one fails the run, and every other counts `restart.refused`.

The role reads the rig's figure of the bound. Under a kernel whose `RESTART_BOUND` is 9 the grant inside the rest is
then the kernel's; with the core's constant the role itself would make it.

*It keeps off a run.* A `Running` task under another worker's id is never open, its lease live or run out. The refused
form claims such a task once its lease ran out. In a scratch copy of this ticket's first three commits, with the stepper
of before this change, it fails the
unchanged kernel at seed 8,367 by `arrival-held`, one line of the 9,216 at the seeds 0 to 9,215. With this change's
stepper it passes each of them, so the role's own unit row is what holds the form out here.

**The case.** `scenarios::waits::I6_RESTED`, `sim::i6::a_worker_runs_a_task_at_the_restart_bound_behind_its_rest`, is
evidence for invariant 6 and stands behind `I6_PAGED`. It draws the plan of `I6_CRASH_SHAPE` under its own name and sets
`worker`. One slot more holds a `Stepper` at the page of 4, and the role stands behind the plan's role in the first
slot. The role brings a task to eight grants in the fault phase, the clock passes the rest, and the worker claims the
task and runs its rows. Episode 3 fires in no run of this case either, since the role's claims hold no lease.

**What the claims send.** A claim of the role that is granted makes four port calls: two gets, a reading of the store's
clock and a commit. A claim that the kernel refuses for the rest makes four too, three gets and the clock's reading, and
the first of a stand makes two more, a blob put and the commit of the stand's note. The role's calls all fall in the
fault phase and count toward the run's cap alone. A refused claim of the worker in the liveness phase counts toward the
liveness bound, and no term of `liveness.rs` is for it: the slack of the planned terms carries it. No margin is added.
One kind of pass has terms of its own, and the next paragraph states them.

**The term of the liveness bound.** A listed case cannot fail the unchanged kernel at any seed, and by the landed terms
this case could. While one task rests at the bound with an open row, the stepper does not rest. The worker then claims a
task whose rows are all passed again at each end of its lease, starts its run and ends it with no step. For one
`Unknown` operation the claiming pass sends 20 port calls, the start 28 and the end 1: 49, where the landed terms credit
42. With two such operations the start sends 30 and the claim 51. The decision panel ruled that such passes are credited
what they send, and that this credit stands outside the ceiling of 1,200.

Three constants of `liveness.rs` hold what was missing:

- `PER_GRANT`, 4: what a granted claim sends behind the 16 of its seeking round, two gets, one reading of the store's
  clock and one commit.
- `PER_UNKNOWN`, 2: one get and one destination lookup, which the pass that starts the run sends for each `Unknown`
  operation of the task beside its 26.
- `PER_END`, 1: the one reading of the clock in the pass that ends the run as a gone peer.

*Which task is passed.* `roles::passed_unknowns` finds the planned task by its first row's one stored event, as
`first_task` does, and reads it by the role's own test, `live_progress`: no row is open and one at least is passed. It
then answers the count of the task's `Unknown` operations. A task with an open row and a task that no planned row names
answer none and gain nothing new.

*Which task a pass claimed.* A worker that a slot hires mints an id of its own. A claim writes one task. After any
nested step and before the commit reaches the store, `witness::Ahead` reads that task's token. If the commit applies and
leaves the task `Running` under a higher token and a holder other than the slot's own worker, the engine records the
task for the committing slot's pass. It makes both reads ahead of its lock, as the module's doc asks. An overlapping
pass earns no credit for that grant. The slot keeps the claimed
task up to the end mark that holds `ended`, its worker's next claim or the hire of its next worker, whichever comes
first. The two reads around the commit and the end mark's read of the task's rows go to the live store, so one schedule
earns one credit with the oracle on and off. `passed_unknowns` uses
`first_task` to find the claim in the plan.

*The test on the holder* is true for every claim of a listed case on the unchanged kernel, since the hired worker claims
under its own id. What keeps another slot's grant out is that each slot reads its own commit. Scripted rows alone claim
under the slot's own id: such a claim keeps the 16 of its intake read and takes no place in the guard.

*Two readers of one commit.* `minted` finds the lease that `pass_fence` judges a pass by, and it takes any `Running` task
with a holder and a changed token. It compares the oracle's two snapshots, with the oracle on alone, and reads no
worker's id, by `497-a-pass-s-commit-is-judged-against-the-lease-that-its-slot-s.md`. The credit is owed with the oracle
off too, and to a hired worker's claim alone. So a claim under the slot's own id sets the held lease and earns no credit
of a passed task.

*What each pass gains.* Where the slot's claimed task is passed at the end mark, the pass that claimed it gains
`PER_GRANT`, the first pass of that claim whose mark holds `started` gains `PER_UNKNOWN` for each `Unknown` operation,
and one whose mark holds `ended` gains `PER_END`. A mark with both flags counts as a start. A later start of one claim
keeps its 26 in the landed sum. Every other pass gains nothing new.

*Outside the ceiling.* The engine keeps two sums for each phase. The landed sum holds each 16 and each 26 and has no
stop. The passed sum holds every credit of a pass on a passed task: the new terms, and with them the 16 of the claiming
pass, where that pass was credited it, and the 26 of the start, which leave the landed sum. The phase's credit is the
landed sum stopped at 1,200, plus the passed sum. A bound's text names the ceiling where the landed sum stands above
1,200 at that failure, so a 16 or a 26 that passed it and then moved out leaves no clause. A pass moves only what it was
credited itself, and a debit past the landed sum fails the run in both build profiles. A phase with no pass on a passed
task has the sum it had.

One set-up line of a landed test file changed with the two sums. The helper `judged` of `engine/tests/passes.rs` wrote a
phase's credit by hand, as `run.core().credit[1] = PASS_CREDIT`, and the engine now derives that field from the sums at
the next credit. The helper calls `run.core().credited(PASS_CREDIT)`, so its rows keep the room they had under the
liveness bound. None of their expected results changed.

*No pass is credited less than its landed term.* A pass on a passed task keeps its 16 or 26 in the landed sum or moves
it outside, inside the count of claims and past it, in both phases. Moving a credit out of the landed sum only makes
room under the ceiling, so a phase's credit is never less than the landed terms alone would give.

**The guard.** Under the term alone, two wrong kernels that never rest a passed task ended in a pass, measured outside
this lane: their claims paid for themselves without end. So the credit outside the ceiling stops at the count of claims
that the restart rule itself grants. For each phase the engine counts, for each passed task by its id, the claims that
it credits. A claim is counted once, at the first end mark that reads its task as passed, whether the task was passed or
open at the claim. Where a claim's count is at most `engine::most_claims()`, its three passes are credited as above. A
claim past it gains none of the new terms, and its 16 and 26 stay in the landed sum, inside the ceiling. With one
`Unknown` operation such a claim keeps 42 of its 49 port calls and loses 7. *The price:* a slot that claims one passed
task without end is stopped at the liveness bound once its claims past the count have spent the planned terms, 7 port
calls a claim.

*The phase of a claim* is that of the mark that counts it. Where the fault phase ends between two passes of one claim, the
later passes are credited in the liveness phase by the verdict of the fault phase. The start and the end of an admitted
claim then put 28 and 1 outside the ceiling with no place in the liveness count. Those of a refused claim keep 26 inside
it and lose 3, and the text of the liveness bound names no guard for them. A slot keeps one claim at a time, so one claim
a hired worker at the most crosses the switch. The row
`a_claim_of_the_fault_phase_keeps_its_verdict_and_its_place_there_in_the_liveness_phase` holds both ends.

The row `a_claim_of_an_open_task_takes_its_place_in_the_count_at_the_first_mark_that_reads_it_passed` holds the place of
a claim whose task was open. It is red under the build that credits such a claim outside the ceiling with no count.

*The limit past the count* is the ruled one. A claim past it keeps its landed credit under a ceiling that the term has
emptied, so a kernel whose extra claims end by themselves passes: in the measured lines with 7 to 26 claims past the
count. A slot that claims without end is stopped, at 7 port calls a claim. In the lines that the landed terms alone
would fail and the ruled form passes, the ruled form is weaker than the landed bound. How many lines the wrong kernel of
"The wrong kernels behind the guard" fails under the landed bound alone is not measured yet.

*The figure is 13, and no line of the engine names it.* `most_claims` walks a task that makes no step from a count of 0
at time 0. Each grant raises the count by one under a lease of `LEASE_TERM_MS`. The next grant stands at that lease's
end, and from `RESTART_BOUND` on at that end plus `rest_ms` of the count. The walk counts the grants inside
`(REST_CEILING_TERMS + 1) * LEASE_TERM_MS`: the longest rest of another task and the lease term ahead of it. The grants
stand at the terms 0 to 7, 18, 29, 50, 91 and 172. The next stands at 333, past 321.

The figure is derived for the liveness phase. There the store's clock moves only past an instant that holds work back,
and one rest of another task with the lease term ahead of it bounds the window. For the fault phase it is measured and
not derived. The plan's clock draw moves the store's clock past the nearest instant, the end of a rest among them, so a
passed task's claims there are not held to one rest. No line of the control holds `guard.over`, and past the count the
landed credit applies as it did before the term. A claim whose task was open until its start or its end takes one place
of the 13 as well, so a task that is passed only then has 12 places left in that phase.

*A correct kernel can meet the guard*, by arithmetic. Where such a claim's run committed a step, the kernel's count of the
task is back at 0, and the restart rule grants up to 13 further claims inside one rest. The last of them is the 14th that
the guard counts. It counts `guard.over` and loses 7 port calls of credit, which the planned terms then carry, and a
bound's text would call it a claim past the rule. No walked line holds such a claim. The ruled form of the guard keeps
its count of 13.

The guard reads the core's constants, so a kernel ticket that moves the figure turns red the row that asserts 13 and the
six rows whose bounds are literals at 13. *Under a wrong core* the figure moves too, measured outside this lane:
`most_claims` returns 22 where the core divides the rest by ten and 14 where its restart bound is 9. The row that
asserts 13 is red on both, every failing line of either kernel fails by `rest.early`, and no verdict differs from that
of a guard at a fixed 13. The price of the derived count: a kernel that holds both faults passes 455 of 110,592 edited
lines that a fixed count fails. So the guard prices claims and is no detector of each wrong run.

*Its mark, witness and sentence.* Each claim past the count counts one witness `guard.over`, with the oracle on and off
alike. It is stored at no count of zero, so no line of the unchanged kernel gains a name. The engine keeps for each phase
the task of the first such claim, whose number is `most_claims()` plus one, and a bound's failure text names both with
the phase, behind the ceiling's clause:

> ; the credit outside the ceiling of the liveness phase stopped at claim 14 of the passed task TaskId(...), where the
> restart rule grants a task that makes no step 13 claims inside one rest

The text of the liveness bound names no guard of the fault phase, as it names no ceiling of it. Every landed text of a
bound's failure keeps its bytes.

**The unit rows of the term and the guard** stand in `engine/tests/passed_tasks.rs`, with the oracle off. One scripted
slot commits a task, `Running` under an id that no slot holds, its event and its operation. A claim is then three marked
passes of 20, 28 and 1 port calls, a split that the script sets by hand. The plan of one task is 56 port calls. Eleven of
the 34 rows read `most_claims`, two of them through the helper `stop`. Six of the eleven also state a bound that holds at
a count of 13 alone: 877, 793, 735, 1,428, 693 and the cap of 2,558. The other 23 rows do not read `most_claims`. The first ten rows
are these:

| The unit row | What the slot does | It ends in |
|---|---|---|
| `a_slot_that_claims_one_passed_task_without_end_ends_at_the_liveness_bound_by_the_guard` | claims without end, each with four readings of the worker's clock | the 18th claim, at a bound of 877: 56 planned and 821; the guard's sentence for claim 14 and no ceiling |
| `a_claim_of_a_passed_task_that_sends_a_call_more_than_its_credit_ends_at_the_liveness_bound` | claims without end, each with one uncredited port call | a bound of 793: 56 and 737; the guard's sentence for claim 14 |
| `claims_of_a_task_with_an_open_row_gain_the_landed_credit_alone` | four claims over an operation that is `Intended` | 168 of credit for 196 port calls and the one ahead of them, and a bound of 224 |
| `a_slot_whose_every_pass_is_credited_behind_two_claims_of_a_passed_task_ends_by_the_ceiling` | two claims, then passes of one intake read each | a bound of 1,354: 56 and 1,298, and the ceiling's clause |
| `the_restart_rule_s_constants_grant_a_task_that_makes_no_step_thirteen_claims_inside_one_rest` | reads `most_claims` | 13 |
| `as_many_claims_of_one_passed_task_as_the_restart_rule_grants_keep_every_credit` | 13 claims | 637 of credit, no mark and no `guard.over` |
| `one_claim_more_than_the_restart_rule_grants_keeps_its_landed_credit_and_meets_the_guard` | 14 claims | 679 of credit, one `guard.over`, and the guard's sentence with no ceiling |
| `each_passed_task_has_a_count_of_claims_of_its_own` | 13 claims of each of two tasks in turn, then one more of the second | 1,274 of credit with no mark, then 1,316 and a mark of the second task at claim 14 |
| `each_phase_has_a_count_of_claims_of_its_own` | 14 claims in the fault phase, then 13 in the liveness phase | 679 and 637 of credit, one `guard.over`, and a liveness bound whose text names no guard |
| `a_claim_gains_two_calls_an_unknown_operation_and_the_landed_credit_alone_under_a_slot_s_id` | one claim with one operation, with two, with one beside a `Confirmed` one, and with one under the slot's own id | 49, 51, 49 and 42 of credit |

The following thirteen hold the branches of the credit that these leave open. The overlap test is described under "Limits".

| The unit row | What the slot does | It ends in |
|---|---|---|
| `a_second_start_of_one_claim_keeps_its_landed_credit_inside_the_ceiling` | one claim and its start, then starts without end, of 28 port calls each and of 26 each | 48 outside in both; a bound of 468 with no ceiling, and one of 1,304 with the ceiling's clause |
| `a_hire_alone_drops_the_claim_that_a_quiet_pass_keeps` | one claim, then a quiet pass or a hire, then a start and an end | 49 outside behind the quiet pass; behind the hire 20 outside and 26 in the landed sum; a count of 1 in both |
| `a_claim_with_no_intake_read_moves_no_landed_credit` | a claiming pass with no read of the intake | 4 outside |
| `a_run_behind_an_ended_one_gains_nothing_from_its_claim` | a claim, then one of a second task under the slot's own id | 49 outside, and 42 in the landed sum |
| `a_claim_of_an_open_task_takes_its_place_in_the_count_at_the_first_mark_that_reads_it_passed` | a claim whose operation is lost behind the start, then 13 claims | 1 outside at that end; the guard at the 13th claim behind it |
| `a_start_behind_the_claim_of_an_open_task_is_credited_outside_where_the_task_is_passed` | a claim whose operation is lost ahead of the start | 16 in the landed sum, 28 and then 29 outside, a count of 1 |
| `an_end_mark_that_holds_both_flags_credits_a_passed_task_s_start_and_drops_its_claim` | an end mark with `started` and `ended` | 48 outside, and nothing at a later end |
| `a_token_raised_on_a_task_that_does_not_run_is_no_claim` | a pass that leaves the task `Cancelled` under a higher token | 16 in the landed sum and no count |
| `a_passed_task_behind_an_open_one_in_the_plan_is_credited_by_its_own_rows` | a claim of the passed second task, then one of the open first | 49 outside, then 42 in the landed sum |
| `a_credit_that_returns_the_landed_sum_to_the_ceiling_leaves_no_clause_in_the_bound_s_text` | a landed sum of 1,200, then a claim's 16 or a start's 26 that moves out | a bound with no clause of the ceiling |
| `the_text_of_the_run_s_cap_names_the_guard_of_each_phase` | 14 claims in each phase, of one task or of two | the cap of 2,558, with one sentence of the guard for each phase |
| `a_credit_moved_outside_saturates_and_one_that_no_pass_earned_fails_the_run` | a term of `u32::MAX`; a debit of 16 from a landed sum of 0 | a credit of `u32::MAX`; a run that fails by its panic |
| `a_claim_of_the_kernel_s_worker_earns_its_run_s_calls_and_one_under_the_slot_s_id_its_seek` | `Stepper` steps the kernel's worker through three claims of a passed task that a real intake, bind, step and lost delivery left, each past the last lease's end; then `Kernel::claim` under the slot's own id in a marked pass | 49 of credit for 49 port calls at each claim and a count of 1, 2 and 3; then 16 more and the same count |

The next five hold wrong builds that every row above passed. A session that built none of this change planted those builds:

| The unit row | What the slot does | It ends in | It is red |
|---|---|---|---|
| `a_commit_that_leaves_a_running_task_s_token_is_no_claim` | a claiming pass that puts the passed task again with a new expiry under the token it holds | 16 in the landed sum and no count | where a commit that leaves the task's token is recorded as a claim |
| `a_commit_of_two_tasks_behind_a_refused_put_of_one_is_no_claim` | a claiming pass whose put of the first task is refused at a stale version, then one commit of the first task under a higher token and of the second unchanged | 16 in the landed sum and no count | where the token read ahead of the refused put stays for a later call of the pass, and where the first of several task puts is read |
| `a_claim_of_a_task_that_no_planned_row_names_gains_the_landed_credit_alone` | one claim of a stored task that the plan does not name | 42 in the landed sum and no count | where `passed_unknowns` answers a count for such a task |
| `a_worker_s_next_claim_takes_the_place_of_a_claim_that_did_not_end` | a claiming pass of an open task, then one of a passed task, then one start and one end | 16 in the landed sum and 49 outside, a count of 1 for the passed task and none for the open one | where a slot keeps its first claim behind its worker's next one |
| `the_guard_keeps_the_task_of_the_first_claim_past_the_count` | 14 claims of one passed task, then 14 of another | a mark of the first task, a count of 14 for each and two `guard.over` | where the guard keeps the task of its last claim past the count |

The last five came with the last review round:

| The unit row | What the slot does | It ends in | It is red |
|---|---|---|---|
| `a_claim_of_the_fault_phase_keeps_its_verdict_and_its_place_there_in_the_liveness_phase` | a claim in the fault phase, as the first of its task and as the 14th, with its start and its end in the liveness phase; then 14 claims there | 29 outside for the first and 26 inside for the 14th, with no place in the liveness count; then the liveness guard at the 14th of the later claims | where the liveness phase counts the claim again, credits a refused one or drops it |
| `a_claim_behind_a_read_that_earned_no_credit_moves_no_landed_credit` | a quiet pass, then a claiming pass whose intake read is that of a rested slot | 4 outside and a count of 1 | where any intake read of the pass moves 16 |
| `a_later_commit_of_the_claiming_pass_leaves_the_claim_with_it` | a claiming pass that puts the task once more under its new token | 4 outside and a count of 1 | where a later commit of the pass drops the claim |
| `a_start_ahead_of_the_loss_leaves_the_next_start_of_its_claim_to_move_outside` | a claim and a start of an open task, then its operation is lost, then two starts | 42 in the landed sum; then 28 outside; then 26 more in the landed sum | where a start of an open task spends the claim's one start outside |
| `a_claim_of_a_task_whose_rows_are_all_closed_gains_the_landed_credit_alone` | one claim of a task whose one operation is `Confirmed` and whose event is handled | 42 in the landed sum and no count | where `passed_unknowns` answers for every task with no open row |

Each of the wrong builds that a row is there for was planted alone in a scratch copy and turned it red.

One row reads the kernel's own worker, in the test module of `roles/worker.rs`:
`a_claim_a_start_and_an_end_of_a_passed_task_s_run_make_the_port_calls_of_its_terms`. Over a passed task with one
`Unknown` operation and with two, at each of three claims of one hired worker, the claiming step sends 20 port calls, the
last four of them the claim's, the starting
step 28 and 30 with one lookup an operation, and the ending step one reading of the clock.

**The wrong kernels behind the guard.** The figures of this paragraph were measured outside this lane. With the count
clause no built wrong kernel that miscounts reaches the guard. Under the guard alone, 19,717 of the 19,725 wrong runs of
the kernel that stops counting at 7 and its two variants, on rows with an edited count, failed with the guard's sentence
inside 3,642 port calls of the liveness phase, and eight passed. With both, none passed. A kernel that counts rightly
and does not rest fails by `rest.early`.

The guard has a wrong kernel of its own: one that counts each grant by one, rests by the rule and sets the count back at
the start of every run. It passes both clauses on all 55,296 lines of six rows with an edited count. 6,503 of those lines
fail by the liveness bound with the guard's witness inside 3,612 port calls, and 12 lines of this case at a count of 12
pass with claims past the guard's count. Under a stricter form, in which a claim past the count loses its 16 and 26 as
well, those 12 fail and no other verdict moves. No natural line fails it under any form, and the kernel's and the core's
own cases fail that kernel in 10 of 1,467. The decision panel ruled on 25 December 2026 that the guard stays in its
softer form, as this change builds it.

**The second run.** Each row that this entry gives as measured outside this lane ran once, on one host. Those on the
limit past the count, the stricter form, the guard under a wrong core, the five natural seeds, the four walks, two hired
workers and the forced plans under the oracle ran on trees of the default branch with this draft laid, and the others on
the tree of `7ca134c7` with this ticket's first three commits laid. The lane's own build with its control and its review
round are the second run. The lane ran these itself, on the code of this change with the oracle on, and each line passes.
The code that the review round changed gives the same lines, compared again with those of the code ahead of the round. In
that second comparison the lines at pages of 2 and of 8 are equal too. The last review round, behind the merge of the
default branch at `f5f8abcf`, changed where the engine reads a claimed task. Its code gives the lines of the merged tree
ahead of it in every field, over the same rows and with the pages of 2 and of 8:

| The lines | Seeds | Against the code ahead of the count clause |
|---|---|---|
| the seed run, 95 lines a case | `sim/seeds.txt` | 1,425 of 1,425 lines are equal in every field |
| each of the 15 listed cases | 0 to 9,215 | 138,240 of 138,240 are equal in every field |
| `I6_RESTED`, `I6_WORKER` and `I6_PAGED` | 0 to 65,535 | 65,536 of 65,536 each are equal in every field |
| `I6_RESTED` at pages of 2 and of 8, in scratch copies | 0 to 9,215 | 9,216 of 9,216 each pass |

No line holds `guard.over`. Over the 65,536 lines of `I6_RESTED`, 229 runs have a counted claim of a passed task in the
liveness phase, at most 9 of one task. The least room of those lines under the liveness bound is 87, where it was 38 ahead
of the term. The least room of the case stays 30, at a seed with no such claim. These figures, the last column of "The
control", the rooms and the table of "The rows" were read on the code of the last review round by one run each.

**The control.** The unchanged kernel is the control: a rig rule cannot fail a correct kernel, and a listed case cannot
fail the unchanged kernel at any seed. On the code of this change, with the oracle on, each line passes. This ticket's
first three commits, ahead of the count clause and the term, gave the same last column:

| The case and its page | Seeds | Lines that pass | Runs with a grant that reaches the bound |
|---|---|---|---|
| `I6_RESTED` at the listed page of 4 | 0 to 65,535 | 65,536 of 65,536 | 46,322 |
| `I6_RESTED` at a page of 2 | 0 to 9,215 | 9,216 of 9,216 | 6,400 |
| `I6_RESTED` at a page of 8 | 0 to 9,215 | 9,216 of 9,216 | 6,525 |
| `I6_WORKER` at its page of 4 | 0 to 65,535 | 65,536 of 65,536 | not counted |
| `I6_PAGED` at its page of 2 | 0 to 65,535 | 65,536 of 65,536 | not counted |

The runs at pages of 2 and 8 are scratch copies whose one changed line gives the case's stepper that page. Each of the 14
cases that the base lists gives the line of the default branch at `f5f8abcf` at each of the seeds 0 to 1,023, 14,336
lines, in every field but
`premises=`, which gains the count of `rests`. At a page of 1, over the seeds 0 to 9,215, each of the 9,216 lines passes
too, with a grant to the bound in 3,983 runs. That row is a report and no control: four refusals at the bound in one walk
keep the walk's cursor there, and the stepper can rest behind the pass that then claims nothing.

*The rooms are sampled*, by one run on the last review round's code. The least room of a run of
the case under its cap is 552 port calls, at seed 35,371, and under the liveness bound 30, at seed 56,546, over the seeds
0 to 65,535. Under the liveness bound it is 34 at a page of 2, 34 at a page of 8 and 28 at a page of 1, where the first
three commits had 14 at a page of 1 and the same other figures. No line stands at
its cap or its bound.

**The rows.** Each kernel was planted alone in a scratch copy of the last review round's code and entered no commit. This
ticket's first three commits, ahead of the count clause, the term and the guard, gave the same table. The gate's
column counts failing lines of the case in the seed run over `sim/seeds.txt`, 95 lines a case, and the last counts those
of the seeds 0 to 1,023 with the first failing seed. In the seed run no line of another case fails under any of the six.
At the seeds 0 to 1,023 one line of `I6_PAGED` does, at seed 906: by `end_work(I6.i)` under r2, and by `rest.early` under
r5 and r6. Under the unchanged kernel that run holds a grant of a task at the bound.

| Row | The planted kernel | It fails by | The gate's 95 lines | Seeds 0 to 1,023, and the first |
|---|---|---|---|---|
| r1 | `Worker::claim` passes by a known task with no reading of its rest | `arrival-held` and `end_work(I6.i)` | 33 | 327, seed 5 |
| r2 | `resting` reads the rest's end backwards | `rest.early`, `arrival-held` and `end_work(I6.i)` | 64: 32, 21 and 11 | 697, seed 2: 321, 241 and 135 |
| r3 | `resting` answers `false` | `rest.early` | 33 | 329, seed 5 |
| r4 | `resting` rests a task from nine grants on | `rest.early` | 32 | 324, seed 5 |
| r5 | `rest_ms` returns a tenth of its value | `rest.early` | 61 | 687, seed 3 |
| r6 | `RESTART_BOUND` is 9 | `rest.early` | 60 | 679, seed 3 |

r1 fails the same lines in a scratch copy without the clause. r2 fails by `rest.early` where a grant falls inside the
rest and by the case's own rules where the worker's claim behind the rest is refused. Under r3 to r6 each failing line
fails by `rest.early`, so the clause alone holds them. Under r6 the role still stops at eight grants, so the grant inside
the rest is the kernel's.

**The test target.** `mod i6` of `tests/tasks.rs` gains the case's graded line. `WITNESSES` gains `restart.bound` under
`I6_RESTED`, so `dev_seeds_reach_every_witness` fails a build whose case holds no role or whose role brings no task to
the bound within the seeds 0 to 63. `JUDGED` gains a tuple for the case: `pass_fence`, `i6_c` and `end_work` count at
every seed of 0 to 63, and `rests` at one at least. A clause that counts no premise turns
`each_wait_case_judges_the_functions_of_its_invariant` red. In `scenarios/waits.rs` the row
`the_rested_case_draws_its_plan_under_its_own_name_and_leaves_it_to_a_worker_at_a_page_of_4` compares the listed case
over the seeds 0 to 7 with the same case at a page of 4 and at a page of 2, and its recorded plan with the plans drawn
under its own name and under `I6_WORKER`. It also reads that no slot of the plan pumps, binds, settles or runs a row.

**The unit rows of the role** stand in the test module of `roles/restarts.rs`, over a rig whose planned tasks hold one
effect row each, stored and bound. One row plans two tasks and every other row one.

| The task | It ends in | It is red |
|---|---|---|
| `Pending`: one step in the liveness phase, then steps in the fault phase | no claim; then `restart.granted` 8, `restart.bound` 1, `restart.refused` 0, a row at 8 grants, and an idle step | without the test of the phase, and without the test of the bound |
| `Running` under another worker, at that lease's expiry and 1 ms past it | no claim | under the refused form |
| the same row read as `Pending`, at the same two times | closed, then open | where a live lease of another worker leaves the task open |
| `Pending`, where one port call of each claim fails | `restart.refused` 16, no grant, and an idle step | without the count of claims |
| two `Pending` tasks, one granted claim and 15 that fail on each | 16 claims of the first, then 16 of the second, then an idle step | under one count for the plan, and where the last open task goes first |
| one task at eight grants, its stored count set back to 0, twice | `restart.granted` 16 and an idle step at a count of 0 | where a refused claim alone is counted |
| the slot's own task read as `Pending`, `Running`, `Waiting`, `Done` and `Cancelled`, on both sides of its lease's end | open for the first two, and closed | where the slot's own live lease closes a `Pending` task, where its own `Running` task closes behind the lease, and where a `Waiting`, `Done` or `Cancelled` one is open |
| a row that names a holder and no expiry, written behind the role's read | the step fails by `NotLeased` and counts nothing | where the role drops the class of the error |
| `Pending`, and the slot dies in the claim | an idle step | without the test of a dead slot |

**The raced road.** A step of the worker's slot and a clock move can run inside one claim of the role, behind the
role's read of the row and ahead of the claim's own. The worker then claims the task and runs it, its lease runs out,
and the kernel grants the role a task that the worker runs. The worker's pass ends by a lost lease, and the stepper of
before this change could rest behind it. An outside measurement of 24 December 2026 on a scratch form of this change,
over the default branch with issues 492 and 497 in it, met a failing line of the unchanged kernel by this road at
another page than the listed one and none at the listed page, and the first commit's step turns that line to pass.
This change's own control reaches the road at every page. Over the seeds 0 to 65,535 at the listed page, on the last
review round's code as on the first three commits, 59 grants of
the role stand over a row that another worker ran, 32 passes end by a lost lease, and 13 of those leave the stamp
unmoved. No line of these runs needs the step: with the stepper of before this change under the rest of the first three
commits, the case passes each of the seeds 0 to 65,535 at pages of 1, 2, 4 and 8. The unit row is what holds the step
here.

**The sentences this entry changes.** Each file named here keeps its bytes. In
`473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`, under "The case", "The rest" and "The hold":

> `pass.swept` also counts the step behind a run's end that moved no part of the stamp, so it needs no fault.

> Behind a pass that was slack or moved no part of the stamp the role rests at the stamp behind the pass.

> The role keys its count by the stamp, counts a pass that moved no part of the stamp too, and rests at once where its
> worker's next pass does not seek.

Each holds for every pass but one that ended by a lost lease. Behind that one the role neither rests nor counts, and
its next step makes a pass. Under "Limits" of the same entry:

> So the role can rest beside work that a pass would find: where a pass bound the last arrival and its claimable page
> then failed; where a run ended on an unmoved stamp beside another `Pending` task and `World::sweeps` is 0; and where a
> fault cut a waking or running worker ahead of its first commit, in a pass of kind `Relayed` or of kind `Quiet` behind
> one that does not seek.

The second of the three now holds for a run that ended by another cause than a lost lease. Under "Limits" too:

> The role drops the reply to a run's request, a turn's refusal, the cause of a run's end and `WorkerPass.renewed`, and
> the peer chooses its next request from the stored rows. A wrong one of these fails a line only where it leaves the
> plan's work undone or breaks a clause on the stored state.

`481-what-a-worker-owes-between-the-two-marks-of-a-pass-is-judged.md` amended that one:

> The role now reads whether the cause of a run's end is `Parked`.

The role reads `Parked` and `LeaseLost` now and drops every other cause. Behind `LeaseLost` its step answers
`Did::Acted`, and the next step still answers `Did::Idle` where `held_back` holds.

The clause joins the rules of a judged change. In
`473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`, under "The mark":

> Between its marks the engine grants or faults each port call by the fault plan and judges each applied commit by the
> state clauses, the step clauses and `woke`, under no verb's call rule, as it does for any slot with no verb in flight.

`497-a-pass-s-commit-is-judged-against-the-lease-that-its-slot-s.md` added `pass_fence`, which judges an applied commit
inside a pass's marks with no verb of the slot in flight, beside a held lease that still stands. `rests` now judges each
such commit beside `woke`. Both judge the changes of every other slot as well, where an earlier snapshot stands and with
the oracle on. In
`28-the-oracle-after-each-change.md`:

> All judging goes through one public entry, `engine::evaluate(report, ordinal, point)`, which the loop calls after a
> change and at a judged probe, the verdict calls at the end, and which a case of the edited values calls with values of
> its own.

`Run::judge` joins `rests` to the tally of the change, as it joins `woke`, so the case of the edited values judges no
`rests`. In `337-the-rig-s-clock-moves-past-the-rest-of-a-task-at-the-bound.md`:

> The four lines witness the rule by their schedule and by no design: nothing in a verdict line says that its run reached
> the bound, and the rig's unit case carries the design.

A judged line now names the count of `rests`, and a count above zero says that its run granted a task at the bound. In
the same entry:

> Weighed and not taken: an acceptance of a task at the bound as blocked in the rig's end rule, which would read open
> work as done; a raised liveness bound, which the four lines do not need; and a designed row with a role of its own,
> which the trial built at 72 production lines and an allowance of the liveness bound for what case 21 of
> `337-the-cases-of-a-stand-that-ends-by-time.md` and the four lines hold.

A designed case with a role of its own stands now, `I6_RESTED` with `Restarts`, and the term is an allowance of the
liveness bound for passes on a passed task. The other two are still not taken. In
`337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md`:

> A sweep on the branch `tod/tod-1/outside/explore-rig-seed-search/bet-8` at `877f2d0f`, measured on `a2ecd7f8`,
> found that the rig's listed cases reach 8 grants between two committed steps at four seeds of 65,536; with the
> bound lifted in a scratch copy all 524,288 lines pass, 44 runs reach eight grants or more between two committed
> steps, 20 reach nine, and the greatest run is 12.

and in `337-the-sentences-that-a-stand-ending-by-time-ends-or-narrows.md`:

> "The bound stands above the greatest run of grants without a committed step in the workspace's tests. That run
> was 5 in the workspace's tests and 2 in the sealed files when it was measured at commit `74ab22e`" ends for the
> rig's listed cases, which reach 8 at four seeds of 65,536; the figure stays a working figure beside the rest.

Both figures are of the cases listed then. `I6_RESTED` brings a task to 8 grants in 46,322 of its 65,536 runs.

**The sentences that the second claimant changes.** Each file named here keeps its bytes too. In
`473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`, under "The role", "Limits" and "What waits":

> One worker a case: an idle pass commits the source's cursor, so two would wake each other.

The new case steps one worker too. Its second claimant is a role that takes nothing in, so no idle pass wakes another.

> One claimant steps, so the worker's filter of its kept list has no holder in the rig.

Two claimants step in the new case, and the role can take a task that the worker parked once its lease has run out. No
row of this entry plants a wrong filter, so whether a line there fails under one is not known.

> The next ticket of the round, on this one, brings the role's four rows, a second case at a page of 2, a case of rows
> released in turn, a second claimant and the kind of a requested effect in `found`.

The second claimant stands here. The case of rows released in turn and the kind of a requested effect wait still. In
`481-what-a-worker-owes-between-the-two-marks-of-a-pass-is-judged.md`, under "Limits" and "What waits":

> The cases bring a task to the restart bound in 2 of their runs over the seeds 0 to 9,215 at the four pages, both of the
> first case at a page of 1, so they are no evidence for a kernel's walk behind tasks at that bound.

It was read on another worker. On the merged tree and on the last review round's code `I6_PAGED` grants a task at the
bound at seeds 906, 2,191 and
5,631, and `I6_WORKER` at none of the seeds 0 to 9,215. The new case brings a task to the bound in 6,526 of its runs at those
seeds and the listed page, so it is evidence for the walk of a worker beside a task at that bound.

> Each has no line here and no ticket: the witness of the due wait's loss and a rule on when a due wait is settled, with
> the kernel round's ticket on the due wait; the owner-bound arm of the settled judge read at the watch's cut, with the
> first listed case that sends to the owner; a second claimant beside the worker; the open-call walk and the due page's
> choice in a rig case; the twin of record stores as a feature of the rig; a case whose rows are released in turn, which
> comes back where a kernel whose `seek` starts no later round fails a line or an assertion there and in neither other
> case; a rule excused under a pause, with a case that holds an operator's slot; and a case whose plan holds tasks at the
> restart bound.

The second claimant stands here, and a case whose planned tasks reach the bound by that claimant's grants. The plan holds
no task at the bound from its start. The others wait still. In
`497-a-pass-s-commit-is-judged-against-the-lease-that-its-slot-s.md`, under "Limits":

> One claimant steps in the listed cases, so a pass under a lease that another worker took is not exercised.

The new case reaches such a pass on the raced road. `pass_fence` judges nothing there, since the held lease no longer
stands. In `472-a-seeking-worker-passes-by-the-tasks-it-knows-to-rest-at-the.md`, under "What waits":

> The simulation rig steps no worker's seeking pass, so its seed set judges nothing of this form.

The seed set now judges one thing of it: a worker that still passes by a known task behind its rest fails lines of the
new case, by row r1. In `27-the-role-steps-share-one-set-of-rules-and-the-pump-is-the-fi.md`, under "Claims":

> A task that its own worker holds on the record is claimed only after the stored expiry has passed. A `Waiting` task is
> never chosen as a candidate, and neither is a task whose rows that are not closed are all passed.

Both hold for `roles::claim`. `Restarts` claims by its own rule: a task of its own worker under a live lease too, which is
how eight grants follow each other, and with no reading of the task's rows. In
`164-the-probe-s-checks-of-the-wait-cases-and-the-limits-of-their.md`:

> At every seed `sim::i3::` counts a premise of `i3_c`, `end_waits`, the `commit_step` rule and `end_work`, and each
> `sim::i6::` case counts one of `i6_c`, the `commit_step` rule and `end_work`.

The new case stands under `sim::i6::` and counts none of the `commit_step` rule, as the two worker cases do. In
`489-the-pending-scan-lists-its-pages-with-no-body-and-reads-on-p.md`:

> Two listed cases of the simulation rig step this worker, by
> `473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md` and
> `481-what-a-worker-owes-between-the-two-marks-of-a-pass-is-judged.md`.

Three listed cases step it now, `I6_WORKER`, `I6_PAGED` and `I6_RESTED`, with one worker each.

**The sentences that the term changes.** Two stood in this entry ahead of the term. Under "What the claims send":

> No term changes here and no margin is added.

Three terms stand now, for the passes on a passed task alone, and no margin is added. As the last limit:

> While one task rests, the stepper does not rest for a task whose rows are all passed beside it, so the worker claims
> that task again at each end of its lease, up to the bound. By a reading, each such run costs a few port calls more than
> its credit. A run of the same 65,536 ends with one such task in 364 lines, where the least room is 38, and with two in
> none.

The claims go to 13 inside one rest, each costs 7 port calls more than the landed terms credit, and those are credited
now. In `473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`, which keeps its bytes, under "The terms":

> The credit of a phase stops at `liveness::PASS_CREDIT`, 1,200, so the liveness bound and the cap stay finite whatever
> the passes report, and the cap is at most 3,600.

The landed credit of a phase stops at 1,200. The credit of passes on passed tasks stands outside it and stops, for each
passed task, at the claims that the restart rule grants inside one rest, with one start and one end a claim. The bound
and the cap stay finite, and the cap can stand above 3,600. Measured outside this lane on the largest plan that the case
draws, three passed tasks of two effect rows each beside a rest at an edited count of 14: no run of the unchanged kernel
made more than 2,730 port calls across both phases, in 18,004 runs. Those runs are counts of port calls and carry no
verdict of the oracle. Their schedule forces the plan by a switch that sets a task's count by a store commit with no
fence. With the oracle on, 1,165 of the 18,004 fail by `fence.owed` at that put, and the 964 plans with no switch pass.
Under "The hold" and under "Doc comments the comment check refused" of the same entry:

> Where a phase's credit would have passed the ceiling, a clause behind the figures says that the pass credit of that
> phase stopped at its ceiling of 1,200 port calls.

> A credit of exactly 1,200 adds no clause. The clause states what the engine withheld.

and

> The doc of `liveness::RUN_BOUND` keeps its base wording: a run that marks passes adds the credits of both phases to the
> figure, at most `PASS_CREDIT` each.

Each holds for the landed credit. A phase's whole credit can pass 1,200 with no clause. The doc comment of `PASS_CREDIT`
names the landed credit now.

The same entry also describes the scope of `PASS_CREDIT`:

> In the second round it refused three wordings of a doc for `SlotContext::hire`, whose condition on the destructors
> stands in "The role" and beside the sentences of decision 28, and three that gave `liveness::PASS_CREDIT` its unit: it
> is the ceiling of one phase's accumulated credit, in port calls.

The unit remains port calls. The ceiling applies to the phase's landed credit alone.

**Limits.**

- The stepper still rests behind a pass that ended with no put by another cause.
- At a page of 1, four refusals in one walk keep its cursor, the next pass claims nothing, and the stepper can rest there.
- The worker's match of a resting row's token and the set it keeps move port calls and no verdict here, and the case
  judges nothing of a pending page that a retiring pass reads on.
- A grant of the role nested in the worker's claiming pass ends the stepper's marks of a lease until its next hire, so the
  rules of the entry of issue 481 judge less of that worker: a counter in a scratch copy of the last review round's code
  read it in 12,462 of the
  65,536 runs at the listed page. `pass_fence` judges nothing once the role raises the held lease's token.
- The clause runs with the oracle on alone and reads the store's time at the commit: a wrong grant whose commit lands
  behind a clock move past the rest's end passes it.
- A kernel that shortens a rest only above a count of 9 passes the clause. The case does reach such a count: 612 of
  the same runs hold a grant of a task that stood at ten grants or more, and the clause judges it by ten lease terms.
- A change that is neither a grant nor a committed step must leave the count too. No clause of the rig holds that part
  of the rule; the kernel's own cases fail a renewal that sets the count to 0.
- The rooms are sampled: a kernel change that costs a refused claim more calls meets this case's room under the liveness
  bound first.
- While one task rests, the stepper does not rest for a task whose rows are all passed beside it, so the worker claims
  that task again at each end of its lease, 13 claims at the most inside one rest. Each sends 7 port calls more than the
  landed terms credit, and the term credits them. A run of the same 65,536 ends with one such task in 364 lines and with
  two in none.
- The first claims beside a rest send up to 12 port calls more than 49 each. The term does not credit those, and the
  planned terms carry them. This was measured outside this lane.
- The case hires one worker. The engine test `an_overlapping_pass_does_not_count_another_slots_grant` puts a grant
  between two slots' pass marks and checks that it spends one place in the guard and earns one claim's credit.
  Measured outside this lane before credit was attributed to the committing slot, a two-worker case failed 9,169 of
  9,216 natural lines at the liveness bound, without the term and with it alike. *An open read:* with two hired workers under a scratch
  switch, the liveness phase of this case did not end in 372 of 373 lines with a million port calls of room, measured
  outside this lane. The cause is not read, and nothing is concluded from it here. The listed worker cases do not end
  with two hired workers under the landed rule, and a form for them goes to the decision panel after this change.
  Measured outside this lane in one run on one host, on a tree of the default branch with this draft laid at
  `64f5cc39`, a scratch form of a rest rule that leaves uncounted a hired worker's own put of the source's cursor with
  its stored value changes one line of this case with its one hired worker, seed 7,635, to no idle pass and 436 port
  calls of the liveness phase, where the landed rule reads `pass.idle:1` and 450 on this lane's host, so a rule for
  two hired workers keeps a worker's own put counted.
- A second rest of the open task inside one liveness phase was not found and is not proven absent. Measured outside this
  lane over the seeds 0 to 65,535 of the three worker cases, no grant of a hired worker met a row that was not stored or
  not bound, and the most claims of one passed task in a phase was 13, at an edited count of 14.
- Past seed 65,535, three lines of 983,040 of `I6_PAGED`, at the seeds 376,563, 866,347 and 956,653, hold one grant of a
  hired worker at a row not yet stored. Each such task has one such grant, and no line of 3,145,728 holds two. Over
  11,829,248 lines of four walks, with the chunks past each whole range, no line holds two grants at a row not stored.
  Both were measured outside this lane.
- At a page of 1, seed 1,023,571 of the case fails the unchanged kernel without the term: `liveness-bound` at 600 port
  calls, 174 planned and 426 of credit, with a passed task claimed 8 times beside the rest. With the term it passes, and
  its least room under the liveness bound is 50. This lane read both. It is one natural line in 1,048,576 at that page.
  Measured outside this lane at that page, the change without the term fails five natural seeds among the seeds 0 to
  6,389,759, each walked, 6,389,760 lines. 20,480 further lines ran in chunks past that range and passed. Each of the five
  fails at the liveness bound behind eight grants of a passed task with no step. The term
  alone and the ruled form pass all five.
- Apart from those five, every failing row of a passed task that is claimed again and again beside a resting one is an
  edited row or arithmetic. At the case's own page of 4 no natural seed of 1,048,576 fails, measured outside this lane.
- The most grants of one passed task with no step on a natural seed is 11, at a page of 1 and at a page of 2, measured
  outside this lane. So the margin under the guard's 13 is 2 claims on the walked seeds. It was read ahead of the review
  round. The round's code counts the claim of an open task that is passed at that claim's start or end, so such a task
  has 12 further claims in that phase where it had 13, and the margin on the walked seeds is at least 1. It is a walk's
  figure and no proof: "The guard" names a schedule of a correct kernel that has none.
- A kernel that grants a task two claims past the derived count inside one rest passes every line walked, measured outside
  this lane.
- In the liveness phase a put of an unchanged record moves the stepper's stamp too. At seed 7,635 of the case the worker
  puts the source's cursor with its stored value in the pass that ends a run, so the role steps on behind that end. This
  lane read it on the code ahead of the review round, which leaves the stepper as it was.
- The split of 20, 28 and 1 in the scripted rows is set by hand, and the row on the kernel's worker holds it to what the
  worker sends.

**Doc comments.** The comment check refused two wordings of a doc for the module `roles::restarts` and one for its
function `is_open`, so both stand without one. The paragraph "The role" states what each would have said. It refused one
for the engine's `guarded`, and "The guard" states what it holds. It refused three wordings that would have added to the
doc of `liveness::PER_GRANT` that the term is paid for a passed task alone, so that doc keeps its wording, and "What each
pass gains" states the condition. In the last review round it refused three more of that doc, three that gave the doc of
`most_claims` the spacing of its grants, two that said when `SeenClaim.admitted` is unset, and three that told a reader
why the rig's figures of a rest stand apart from the core's. Each doc keeps its wording. "The figure is 13", "The guard"
and "Its figures are the rig's own" state what those would have said.
