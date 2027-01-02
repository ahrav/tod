# The rig's clock moves past the rest of a task at the bound
Area: Simulation rig

A run of the rig lets a rest of `337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md` end, and the rig
gains no acceptance of a task at the bound as blocked. The rig's liveness bound, its fault words, its episodes,
its roles and its end rule keep every line.

**The clock instant.** `Run::instants` of `crates/tod-sim/src/engine.rs` gives, for a task whose count stands at or
above `RESTART_BOUND`, its stored expiry plus `rest_ms` of its count, where it gave the expiry; the instant of a task
below the bound stays the expiry, and the instant of a sum past `u64::MAX` is one that no clock reaches. Each phase
reads the instants by its own rule. At quiescence, the liveness phase moves the store's clock one millisecond past
the nearest instant at or after the store's time that the furthest-ahead slot clock can pass, so a claim behind the
rest can be granted inside the run, the task step, and the end rule read its work done; an `Open` wait's deadline
that the clock can reach and not pass takes the landed move onto it. In the fault phase a delay draw proposes a
target one millisecond before, onto or past the nearest future instant that the largest refill skew leaves
passable; a target at or behind the store's time, or one that the aimed episodes supersede, changes nothing, and a
move past a rest's end can let a claim be granted. The directed episodes keep aiming at the stored expiry. A clock
move grants nothing alone: a claim must reach the task and pass the claim's other checks.

The unit case `the_liveness_clock_moves_past_the_rest_of_a_task_at_the_restart_bound` of
`crates/tod-sim/src/engine/tests.rs` holds the liveness phase, with the oracle off: for a task whose holder's lease
stands, at a count of 7 the liveness clock moves one millisecond past the lease's expiry, at 8 past the expiry and
ten lease terms, and at 10 past the expiry and twenty, and another worker's claim behind each move is granted and
finishes the task. The unit case
`the_fault_phase_hands_the_plan_the_rest_s_end_of_a_task_at_the_restart_bound` holds the fault phase at sixteen
seeds of a cohort with delay, each run passing: it judges each list that a call hands the fault plan while the
stored task row stands as forged, read from the store at the call, and some such list holds the expiry at a count
of 7 and the expiry and the rest at 8 and 10, with no bare expiry beside the rest's end. A cancelled task at the
bound in the fault phase stands in no case: the rig's roles read a claim of a cancelled task as an unclassified
error.

**The rig's sentences that this narrows.** Each landed file keeps its bytes, and each sentence below narrows to a
task below the bound; for a task at or past it the instant is the stored expiry plus `rest_ms` of its count:
`26-faults-are-drawn-for-a-whole-run-and-aimed-where-chance-fail.md`, "one millisecond before, onto and past the
nearest stored lease expiry, wait deadline or staleness bound";
`26-the-fault-plan-answers-at-each-port-call-between-steps-and-a.md`, "every stored lease expiry, wait deadline and
staleness bound"; `28-the-two-phases-their-loop-and-the-four-constants-of-the-live.md`, "a task that is neither
`Done` nor `Cancelled` stores a lease expiry"; `28-what-counts-as-liveness-progress.md`, "It moves past each lease
expiry and wait deadline that `reachable_past` accepts before deciding whether work remains."; and
`28-the-engine-runs-one-stack-on-one-thread.md`, "The engine gives the plan only the stored instants". The rustdoc
of `CallContext::instants` in `crates/tod-sim/src/faults.rs`, a file that this ticket leaves, reads "Every stored
lease expiry, wait deadline and staleness bound." and narrows the same way. So does the oracle `instants_of` of
`crates/tod-sim/src/engine/tests/work.rs`, whose doc reads "The instants the fault plan reads over `snapshot`: every
stored lease expiry, the deadline of each `Open` wait and every staleness bound, in ascending order."; its landed
case stays unedited, since its scenario reaches no count at the bound.

**The four seed lines.** On the default branch at `a2ecd7f8`, four verdict lines of the rig's eight listed cases
failed at seeds outside the seed list, each `end_work(I6.i)` on a task that took eight grants between two
committed steps and stood at the bound with open work: 4 lines of 524,288 at seeds 0 to 65,535. All 32 grants of
the four runs are takeovers of a lease past its expiry from a holder that had not crashed. `sim/seeds.txt` gains
the four among its failed seeds, each with `end_work(I6.i)`, the base's short commit and the ticket's number:
59079 for `sim::i2::one_action_one_write_across_workers`, 33663 and 37575 for
`sim::i3::waits_settle_once_under_racing_settlers`, and 63210 for
`sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task`. The seed run replays every listed case
at every listed seed, so it prints 664 lines where it printed 632. At this ticket's base, `0507a1da`, the seed run
over the head's list prints the base's 632 lines and 32 lines at the four seeds, of which the four above read
`verdict=fail:end_work(I6.i)`; at the head each of the 32 reads `verdict=pass` and the other 632 lines are the
base's byte for byte.

The four lines witness the rule by their schedule and by no design: nothing in a verdict line says that its run
reached the bound, and the rig's unit case carries the design. The rule and the rig's clock each pass the four
lines only together: the ticket's trial took each out alone and the lines failed.

Weighed and not taken: an acceptance of a task at the bound as blocked in the rig's end rule, which would read open
work as done; a raised liveness bound, which the four lines do not need; and a designed row with a role of its own,
which the trial built at 72 production lines and an allowance of the liveness bound for what case 21 of
`337-the-cases-of-a-stand-that-ends-by-time.md` and the four lines hold.

What the seed run's replay of the list does not observe: a task that rests past the base rest, and the rig's listed
cases at seeds outside the list on the head, beyond the ticket's sweep on the base; the unit cases above reach a
rest past the base at a count of 10, and the landed cases of `crates/tod-sim/tests/intake.rs` run cases at seeds
off the list for their own ends. One of them replays one entry of the list for
each `TOD_SEED` and reaches none of the four at a seed of the seed set; the seed run is what runs them. The Quint
model `quint/tod_kernel.qnt` states no count and no rest.
