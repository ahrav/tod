# The first case of invariant 11 and its two witnesses
Area: Simulation rig

The build plan's first test of invariant 11, T1, fans out to two workers, kills one and resumes a stored wait on
another host, and asks that every new receipt and error walks to a valid root. The rig varies that schedule in
one case, `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task`, which joins the list of
the `tasks` scenario's wait cases in `crates/tod-sim/src/scenarios/waits.rs`. The binary's seed run and the sweep
of `crates/tod-sim/tests/tasks.rs` run it, and a graded test under `sim::i11::` of that file grades it.

Its shape, `I11_SHAPE`, is the crash case's (`sim::i6::two_workers_crash_one_other_finishes`) with two tasks at
least: exactly two slots, two to four tasks, wait rows beside effect rows, drawn crashes with refill, and
episode 3. It adds one shape constant and one entry of the case list, and no scenario, role step, plan rule or
fault. The case arms the whole oracle, `fact_paths` among the rules.

T1 has four parts. Two workers: the shape fixes two slots and two tasks at least. One killed and a takeover:
row 9 counts them. The two other parts take a witness each, which the engine counts from the applied commits and
the marks it already observes, equal with the oracle on and off, printed in the report line:

- `fact.after_takeover` counts an applied commit that puts an operation `Confirmed`, `Unknown` or `Failed`, the
  operation's task being one that a claim took over behind its crashed first holder. The takeover is read as
  row 9 reads it: the claim's grant names another worker than the task's first holder, that first holder held
  the task last and crashed. The commit counts once, whatever number of operations it settles.
- `wait.resumed_elsewhere` counts an applied claim of a task that was `Pending` ahead of the claim's commit,
  where the worker whose `commit_step` parked the task held it last and the claimant is another worker. The
  engine keeps each parked task with the worker that parked it until a claim of the task applies.

The sweep asks one at least of each in a case under `sim::i11::` (rows `fact.after_takeover`,
`wait.resumed_elsewhere` and row 9 under the first case's prefix) and one premise of `fact_paths` in such a case
at each of the seeds at which it runs the cases with the oracle on, and it holds the first case, as every case
of its list, to an equal digest and equal witness counters with the oracle on and off. It asks no count beyond
one. On the head of this ticket's first commit, over the seeds 0 to 63 of the first case, `fact.after_takeover`
stands at 26 seeds, `wait.resumed_elsewhere` at 18, row 9 at 28, and both witnesses in one run at 9.

A fact stored behind a resumed wait is not asked: the writer of ticket 205 puts no entry at a resumption, so no
fact's path passes through it in this increment. The sweep's rows and the zero counts of the two scripted cases
of `engine/tests/work.rs` are the whole check of the two witnesses here; neither takes a row of the table test
`engine/tests/witness_table.rs`.
