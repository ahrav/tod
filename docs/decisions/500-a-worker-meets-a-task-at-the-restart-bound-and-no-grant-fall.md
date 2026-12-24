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

**Limits.**

- The stepper still rests behind a pass that ended with no put by another cause.
