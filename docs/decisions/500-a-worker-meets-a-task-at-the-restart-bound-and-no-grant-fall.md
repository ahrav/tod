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

**Limits.**

- The stepper still rests behind a pass that ended with no put by another cause.
- The clause runs with the oracle on alone and reads the store's time at the commit: a wrong grant whose commit lands
  behind a clock move past the rest's end passes it.
- A kernel that shortens a rest only above a count of 9 passes the clause.
