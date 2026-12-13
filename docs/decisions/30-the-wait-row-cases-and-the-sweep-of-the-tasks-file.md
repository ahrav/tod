# The wait-row cases and the sweep of the tasks file
Area: Simulation rig

`scenarios/waits.rs` holds three cases of the `tasks` scenario, with the profiles of decision 11 of the
specification:

- `sim::i3::waits_settle_once_under_racing_settlers`: two to three slots, one to four tasks of wait rows alone,
  completions early, racing, late and never, repeated registrations, timeout attempts one millisecond before and
  at deadlines, slot clocks skewed where the cohort enables `skew`, and drawn crashes.
- `sim::i6::two_workers_crash_one_other_finishes`: exactly two slots on one store, so two live workers at any step
  (a refill is a fresh worker in the crashed slot); one to three tasks of mixed rows, up to three crashes with
  refill, slot clocks skewed past the lease term where the cohort enables `skew`, and episode 3.
- `sim::i6::stale_holder_is_fenced_inside_a_verb`: exactly two slots; two to three tasks, the first with one wait
  row and one effect row at least; every `register_wait` and `request_effect` called ahead of its step; no drawn
  crash; a cancel set of one; and episode 2.

`witness::dev_seeds_reach_every_witness` of `tests/tasks.rs` sweeps the four `sim::` cases of the file over seeds
0 to 63 with the oracle off, and runs the oracle-on comparison at seed 0, the seed the lead's plan names. Its list
holds rows 2 to 6 and 9 to 14 of decision 12, the pair of goal-serving tasks, and the five fault kinds of the
specification's Problem section: another slot's commit inside a running verb, a commit that applied and answered
`Unavailable`, a crash after a commit and before the next port call, a failed store read and a failed
acknowledgement, and a receipt recorded a second time. Beside them it requires `step.named_stored`, a step
that names a continuation stored ahead of it, and `wait.racing`, a completion stored inside its registration.
Rows 4 and 11 must occur in `sim::i2::`, row 12 and `wait.racing` in `sim::i3::`, rows 13 and 14 in
`sim::i6::`, the rest in any case of the file. The episodes enter by three
witnesses and one counter: rows 11 and 13 count only where episodes 1 and 2 took effect, row 4's counters stand
for the state that episode 4 aims at, and episode 3 has `episode3`. By the lead's ruling this replaces the
specification's list of four episode counters. The sweep also requires `i6_c` to count a premise in each of the
two `sim::i6::` cases at seed 0; without it every case and the sweep would pass over an engine that hands `i6_c`
no fenced difference.
