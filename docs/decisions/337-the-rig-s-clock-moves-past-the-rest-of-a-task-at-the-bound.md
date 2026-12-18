# The rig's clock moves past the rest of a task at the bound
Area: Simulation rig

A run of the rig lets a rest of `337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md` end, and the rig
gains no acceptance of a task at the bound as blocked. The rig's liveness bound, its fault words, its episodes,
its roles and its end rule keep every line.

**The clock instant.** `Run::instants` of `crates/tod-sim/src/engine.rs` gives, for a task that is neither done nor
cancelled and whose count stands at or above `RESTART_BOUND`, its stored expiry plus `rest_ms` of its count, where
it gave the expiry; the instant of a task below the bound stays the expiry, and so does the instant of a done or
cancelled task, which the fault phase keeps and which takes no claim. The instant of a sum past `u64::MAX` is one
that no clock reaches. The fault
phase and the liveness phase move the store's clock one millisecond past an instant that the clock can reach, so a
claim behind the rest is granted inside the run, the task steps, and the end rule reads its work done. The unit
case `the_liveness_clock_moves_past_the_rest_of_a_task_at_the_restart_bound` of `crates/tod-sim/src/engine/tests.rs`
holds it: for a task whose holder's lease stands, at a count of 7 the liveness clock moves one millisecond past the
lease's expiry, at 8 past the expiry and ten lease terms, and at 10 past the expiry and twenty, and another
worker's claim behind each move is granted and finishes the task.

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

What no run of the rig observes: a task that rests past the base rest, and the rig's listed cases at seeds outside
the seed list on the head. The landed case of `crates/tod-sim/tests/intake.rs` replays one entry of the list for
each `TOD_SEED` and reaches none of the four at a seed of the seed set; the seed run is what runs them. The Quint
model `quint/tod_kernel.qnt` states no count and no rest.
