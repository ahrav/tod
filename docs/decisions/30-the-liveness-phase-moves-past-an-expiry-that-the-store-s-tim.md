# The liveness phase moves past an expiry that the store's time has reached
Area: Simulation rig

This sharpens one rule of `28-the-two-phases-their-loop-and-the-four-constants-of-the-live.md`. After a round
that changed nothing, the liveness phase moves the store clock one millisecond past the nearest stored lease
expiry, or `Open` wait deadline, that the store's time has not passed. A lease is live while the store's time
stands at or before its expiry, so an expiry equal to the store's time still holds the task back: the phase
now takes the nearest instant at or after the store's time, where it took those after it alone.

The first full draft of the `tasks` scenario met it on the reference kernel: a clock move one millisecond past
a wait deadline landed exactly on a lease expiry, every slot idled behind the live lease, and the phase ended
with the task `Running`. `end_work` reported I6.i at seeds 10, 23 and 55 of `sim::i3::`, 31 of `sim::i2::` and
55 of `sim::i6::stale_holder_is_fenced_inside_a_verb`, and `end_operations` reported I2.m at seed 45 of
`sim::i2::`; each passes with this rule. On the committed plans the earlier rule fails seed 45 of `sim::i2::`,
seed 10 of `sim::i3::`, seed 45 of `sim::i6::two_workers_crash_one_other_finishes` and seed 95 of
`sim::i6::stale_holder_is_fenced_inside_a_verb` (with others), which the test
`plan::a_lease_expiry_at_the_store_s_time_is_passed` of `tests/tasks.rs` replays.
A deadline at the store's
time holds nothing back, since a timeout is due there, and moving one millisecond past it changes no verdict.
