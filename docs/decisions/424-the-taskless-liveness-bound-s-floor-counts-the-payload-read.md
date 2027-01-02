# The taskless liveness bound's floor counts the payload read of a commit that handles an event
Area: Simulation rig

Ticket 384 adds one read of the blob store ahead of each commit that moves an event from `Pending` to `Handled`.
At seed 450 the lap of `engine::tests::the_fault_phase_hands_the_plan_the_rest_s_end_of_a_task_at_the_restart_bound`
then makes 23 counted port calls for its one arrival, against 22 before that ticket: slot 0's `Bind` 6 and `Claim`
4, slot 1's `Claim` 7 over two plans and its finishing `CommitStep` 6, one of them the guard's `BlobGet`. A role
step that acted with no port call counts one more, which brings the lap to the taskless bound of 24, so ticket
384 left that seed out of the case's walk and pinned the lap at the bound. This entry gives the floor of the
taskless bound the read and brings the seed back.

**The form.** For expected work that plans no task, `liveness::bound` is twice the greater of two sums: the
arrivals at `PER_ARRIVAL` (6) port calls each, and the floor's arrivals, `MIN_ARRIVALS` (2) for each source and
for one source where none receives an arrival, at the new constant `liveness::PER_FLOOR_ARRIVAL` (7) each. The
floor is the budget of a scenario whose roles handle an event with few arrivals, and the one call beyond the
figure of 6 is the read of the payload ahead of the commit that handles the event. A take-in's calls of the blob
store are the `put_batch` that stores its arrivals' payloads and, since ticket 407, one bounded read of the
payload for each distinct delivery key of a chunk whose event stands. `PER_ARRIVAL` keeps its figure, and the
`burst` plans of 20 to 50 arrivals over two sources keep their planned bound of 240 to 600. No arrival, one, and
two on one source go from 24 to 28; up to four arrivals on two sources from 48 to 56. Every other bound of a
scenario with one or two sources keeps its figure. The count of the floor was made against the default branch at
`a6f1e127`, ahead of ticket 407, and read again on the tree that holds ticket 407 (`a1fed951`): the fourteen tests
of the taskless budget pass there, and the walk of the sixteen seeds 2 + 64k makes at most 24 counts in the
liveness phase, 23 port calls and one role step that acted with no port call at seed 450, against the bound of 28
at each of the counts 7, 8 and 10. The three cases of the `burst` scenario pass there at each seed of 0 to 1,023.

Weighed against 7 for every arrival: the largest burst plan's bound would reach 700, past the recorded rule of
600, and eight landed tests would move. Weighed against leaving the pin: the case would keep seed 450 out of its
walk.

**The seven tests that move**, each figure an exact equality, or in the two probe tests the guard and the count of
silent steps:

- `engine::tests::the_fault_phase_hands_the_plan_the_rest_s_end_of_a_task_at_the_restart_bound`: the walk was the
  first sixteen seeds of 2 + 64k other than 450, which seed 1026 ended, with the constant `AT_THE_BOUND = 450` and
  behind each count's walk three assertions on the lap at seed 450 (its cohort, `FailureId::LivenessBound` with
  the judge's text at the bound of 24, and `liveness_calls` 23). It is now the walk of the sixteen seeds 2 + 64k
  for k below 16, seed 450 among them, with every lap assertion that the walk holds; the constant and the pinned
  block leave, and seed 1026 leaves the walk.
- `engine::tests::a_role_step_that_never_idles_fails_with_liveness_bound_and_the_end_conditions` and
  `engine::tests::a_role_after_one_that_idles_at_the_bound_is_not_entered`: `liveness_calls` 24 becomes 28.
- `engine::tests::a_verb_that_keeps_calling_stops_at_the_liveness_bound`: `liveness_calls` 24 and its text "the
  bound of 24" become 28; the stored cursor's version stays 5, since four empty intakes commit it within the 28
  calls, and the comment and the message name 28 calls.
- `engine::tests::a_step_that_reaches_the_bound_and_idles_fails_with_liveness_bound` and
  `engine::tests::a_role_behind_one_that_idles_on_a_live_slot_at_the_bound_is_not_entered`: `probe < 24` and
  `24 - probe` become `probe < 28` and `28 - probe`.
- `liveness::tests::the_bound_counts_tasks_wait_rows_and_effect_rows_or_arrivals_with_a_floor`: the bound of one
  arrival on one source 24, of one on each of two sources 48 and of no arrival 24 become 28, 56 and 28; its
  figures 60, 60, 600 and 240 keep their text.

The cases that run to or under the floor's bound and assert no figure of it keep their text and their verdict,
among them `one_arrival_held_until_the_liveness_phase_passes_below_the_bound`,
`one_arrival_on_each_of_two_sources_held_until_the_liveness_phase_passes_below_the_bound` (28 calls of a passing
run, whose bound goes from 48 to 56), `engine::tests::waves::a_fifty_arrival_burst_with_grouped_ready_pushes_keeps_its_planned_bound`
(600) and `plan::tests::the_most_pushes_keep_the_liveness_bound_at_or_under_600_port_calls`.

**What this entry changes in two recorded entries.**

- `28-the-two-phases-their-loop-and-the-four-constants-of-the-live.md`: its sentence that the bound is twice the
  sum "of `PER_ARRIVAL` (6) for each arrival, with `MIN_ARRIVALS` (2) arrivals at least on each source that
  receives one, where the expected work plans no task" now reads as the form above, the greater of the arrivals at
  `PER_ARRIVAL` and the floor's arrivals at `PER_FLOOR_ARRIVAL`. In its paragraph on the arrival floor, "28 port
  calls for one arrival on each of two sources, under 48" reads under 56, and the bound of 24 for a scenario with
  no task and no arrival reads 28. `PER_FLOOR_ARRIVAL` stands beside that entry's four constants and comes from a
  count of the kernel's calls, where the four are the ticket's figures. Its sentences on 600 stand.
- `384-an-event-s-payload-is-read-in-full-before-the-event-moves-to.md`: its sentences on the restart-bound case,
  the walk of the sixteen seeds other than 450 that seed 1026 ends, the constant `AT_THE_BOUND`, and the lap
  pinned at the bound of 24 with its 23 counted calls, are replaced by the walk above.
