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
function of the kernel, since a wrong kernel can change those. The landed entries state each figure:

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
nothing, so that form fails the unchanged kernel. In a scratch copy it fails by `rest.early` at seed 9,002 of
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
the case's 95 lines of the seed run. The six planted kernels of "The rows" keep every verdict under the clause, measured
outside this lane too.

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
form claims such a task once its lease ran out. In a scratch copy with the stepper of before this change it fails the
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
liveness bound, and no term of `liveness.rs` is for it: the slack of the planned terms carries it. No term changes here
and no margin is added.

**The control.** The unchanged kernel is the control: a rig rule cannot fail a correct kernel, and a listed case cannot
fail the unchanged kernel at any seed. On the code of this change, with the oracle on, each line passes:

| The case and its page | Seeds | Lines that pass | Runs with a grant that reaches the bound |
|---|---|---|---|
| `I6_RESTED` at the listed page of 4 | 0 to 65,535 | 65,536 of 65,536 | 46,322 |
| `I6_RESTED` at a page of 2 | 0 to 9,215 | 9,216 of 9,216 | 6,400 |
| `I6_RESTED` at a page of 8 | 0 to 9,215 | 9,216 of 9,216 | 6,525 |
| `I6_WORKER` at its page of 4 | 0 to 65,535 | 65,536 of 65,536 | not counted |
| `I6_PAGED` at its page of 2 | 0 to 65,535 | 65,536 of 65,536 | not counted |

The runs at pages of 2 and 8 are scratch copies whose one changed line gives the case's stepper that page. Each of the 14
cases that the base lists gives the base's line at each of the seeds 0 to 1,023, 14,336 lines, in every field but
`premises=`, which gains the count of `rests`. At a page of 1, over the seeds 0 to 9,215, each of the 9,216 lines passes
too, with a grant to the bound in 3,983 runs. That row is a report and no control: four refusals at the bound in one walk
keep the walk's cursor there, and the stepper can rest behind the pass that then claims nothing.

*The rooms are sampled.* The least room of a run of the case under its cap is 552 port calls, at seed 35,371, and under
the liveness bound 30, at seed 56,546, over the seeds 0 to 65,535. Under the liveness bound it is 34 at a page of
2, 34 at a page of 8 and 14 at a page of 1. No line stands at its cap or its bound.

**The rows.** Each kernel was planted alone in a scratch copy of the tree of this change and entered no commit. The gate's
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
`each_wait_case_judges_the_functions_of_its_invariant` red.

**The unit rows of the role** stand in the test module of `roles/restarts.rs`, over a rig with one planned task of one
effect row, stored and bound.

| The task | It ends in | It is red |
|---|---|---|
| `Pending`: one step in the liveness phase, then steps in the fault phase | no claim; then `restart.granted` 8, `restart.bound` 1, `restart.refused` 0, a row at 8 grants, and an idle step | without the test of the phase, and without the test of the bound |
| `Running` under another worker, at that lease's expiry and 1 ms past it | no claim | under the refused form |
| the same row read as `Pending`, at the same two times | closed, then open | where a live lease of another worker leaves the task open |
| `Pending`, where one port call of each claim fails | `restart.refused` 16, no grant, and an idle step | without the count of claims |

**The raced road.** A step of the worker's slot and a clock move can run inside one claim of the role, behind the
role's read of the row and ahead of the claim's own. The worker then claims the task and runs it, its lease runs out,
and the kernel grants the role a task that the worker runs. The worker's pass ends by a lost lease, and the stepper of
before this change could rest behind it. An outside measurement of 24 December 2026 on a scratch form of this change,
over the default branch with issues 492 and 497 in it, met a failing line of the unchanged kernel by this road at
another page than the listed one and none at the listed page, and the first commit's step turns that line to pass.
This change's own control reaches the road at every page. Over the seeds 0 to 65,535 at the listed page, 59 grants of
the role stand over a row that another worker ran, 32 passes end by a lost lease, and 13 of those leave the stamp
unmoved. No line of these runs needs the step: with the stepper of before this change under the rest of it, the case
passes each of the seeds 0 to 65,535 at pages of 1, 2, 4 and 8. The unit row is what holds the step here.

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

The second of the three now holds for a run that ended by another cause than a lost lease.

The clause joins the rules of a judged change. In the same entry, under "The mark":

> Between its marks the engine grants or faults each port call by the fault plan and judges each applied commit by the
> state clauses, the step clauses and `woke`, under no verb's call rule, as it does for any slot with no verb in flight.

`rests` now judges each such commit beside `woke`, and each judged change of every other slot. In
`28-the-oracle-after-each-change.md`:

> All judging goes through one public entry, `engine::evaluate(report, ordinal, point)`, which the loop calls after a
> change and at a judged probe, the verdict calls at the end, and which a case of the edited values calls with values of
> its own.

`Run::judge` joins `rests` to the tally of the change, as it joins `woke`, so the case of the edited values judges no
`rests`. In `337-the-rig-s-clock-moves-past-the-rest-of-a-task-at-the-bound.md`:

> The four lines witness the rule by their schedule and by no design: nothing in a verdict line says that its run reached
> the bound, and the rig's unit case carries the design.

A judged line now names the count of `rests`, and a count above zero says that its run granted a task at the bound.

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

It was read on another worker. On the kernel of this change `I6_PAGED` grants a task at the bound at seeds 906, 2,191 and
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

The new case stands under `sim::i6::` and counts none of the `commit_step` rule, as the two worker cases do.

**Limits.**

- The stepper still rests behind a pass that ended with no put by another cause.
- At a page of 1, four refusals in one walk keep its cursor, the next pass claims nothing, and the stepper can rest there.
- The worker's match of a resting row's token and the set it keeps move port calls and no verdict here, and the case
  judges nothing of a pending page that a retiring pass reads on.
- A grant of the role nested in the worker's claiming pass ends the stepper's marks of a lease until its next hire, so the
  rules of the entry of issue 481 judge less of that worker: a counter in a scratch copy read it in 12,462 of the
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
  that task again at each end of its lease, up to the bound. By a reading, each such run costs a few port calls more than
  its credit. A run of the same 65,536 ends with one such task in 364 lines, where the least room is 38, and with two in
  none.

**Doc comments.** The comment check refused two wordings of a doc for the module `roles::restarts` and one for its
function `is_open`, so both stand without one. The paragraph "The role" states what each would have said.
