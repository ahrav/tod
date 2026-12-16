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
fault. The case arms the whole oracle, `fact_paths` among the rules. In `crates/tod-sim/tests/tasks.rs` the
profile table of `each_wait_case_records_its_plan_and_runs_its_profile` holds the case to two slots, mixed rows,
episode 3, drawn crashes, its cohort's fault words and the task counts two to four over the seeds 0 to 63, so a
plan of one task fails there; the table of `each_wait_case_judges_the_functions_of_its_invariant` asks a premise
of `fact_paths`, `i6_c`, `commit_step` and `end_work` at each of those seeds. Both tables stand for the three
cases of issue 164 in `164-the-wait-rows-of-the-tasks-scenario-and-their-three-cases.md` and
`164-the-probe-s-checks-of-the-wait-cases-and-the-limits-of-their.md`, and the checks that a run repeats a
registration and reports reorder only where its cohort enables the word in
`164-a-repeated-registration-counts-a-witness-of-its-own.md` and that probe file. Each of them gains this
fourth case, and the profile table gains a column of each case's task range. The three cases of issue
164 keep one to four tasks, and this case draws two to four, since T1 fans out to two workers.

T1 has four parts. Two workers: the shape fixes two slots and two tasks at least. One killed and a takeover:
row 9 counts them. The two other parts take a witness each, which the engine counts from the applied commits and
the marks it already observes and prints in the report line. Neither draws from a stream or records a
decision, so a run that the oracle passes holds equal counts with the oracle on and off:

- `fact.after_takeover` counts an applied commit that puts an operation `Confirmed` with its receipt, `Unknown`
  or `Failed`, the operation's task being one that a claim took over behind its crashed first holder. The
  takeover is read as row 9 reads it: the claim's grant names another worker than the task's first holder, that
  first holder held the task last and crashed. The takeover counts from the commit after the claim that makes
  it, so a commit that grants the takeover and stores an outcome counts that outcome only where an earlier
  commit took the task over. The commit counts once, whatever number of operations it settles.
  The engine keeps these tasks in a set of their own for the whole run: row 9 takes a task out of its own set at
  the task's finish, and an outcome that a kernel stores on a finished task still counts here.
- `wait.resumed_elsewhere` counts an applied claim of a task that was `Pending` ahead of the claim's commit,
  where the worker whose `commit_step` parked the task held it last ahead of the claim's commit and the claimant
  is another worker. The engine keeps each parked task with the worker that parked it until a claim of the task
  applies, also a claim by the parker itself, which counts nothing. The parker is
  the worker of the applied `commit_step` with `StepEnd::Park` that put the task, read from that mark; the
  stored lease holder names the task's last holder, which is the worker of a later claim as well. A park that
  the kernel stores `Pending`, a task woken while it ran, counts as a park: a stored wait of the task settled,
  and another worker that claims the task resumes it behind that wait.

The sweep asks one at least of each in a case under `sim::i11::` (rows `fact.after_takeover`,
`wait.resumed_elsewhere` and row 9 under the first case's prefix) and one premise of `fact_paths` in such a case
at each of the seeds at which it runs the cases with the oracle on, and it holds the first case, as every case
of its list, to an equal digest and equal witness counters with the oracle on and off. It asks no count beyond
one. On the head of this ticket's first commit, over the seeds 0 to 63 of the first case, `fact.after_takeover`
stands at 26 seeds, `wait.resumed_elsewhere` at 18, row 9 at 28, and both witnesses in one run at 9.

A fact stored behind a resumed wait is not asked: the writer of ticket 205 puts no entry at a resumption, so no
fact's path passes through it in this increment. The checks of the two witnesses here are the sweep's rows,
which ask one at least, the zero counts of the two scripted cases of `engine/tests/work.rs`, and the unit case
`an_outcome_is_a_confirmed_put_with_its_receipt_or_an_unknown_or_failed_put`, which holds the classing of an
operation put through `Call::commit`; neither witness takes a row of the table test
`engine/tests/witness_table.rs`. No committed case observes the following, which a reviewer's reading holds: a
witness that counts more than once at the commit that owes it, or that counts nothing there, since the sweep
asks one at least and the scripted cases ask zero; the count of `fact.after_takeover` at a `Confirmed` put with
no receipt behind a takeover, and at an outcome stored in the commit of the takeover itself; a same-worker
reclaim of a parked task beside another worker's claim of it; and a plan whose effect rows all stand ahead of
its wait rows, which only the probe stage's scratch writer shows.
