# The probe's checks of the wait cases and the limits of their claim
Area: Tasks scenario

The probe step of issue 164 planted single defects in the reference kernel and in the rig's wait rows, ran this
ticket's tests against each, and strengthened the tests where a defect inside the ticket's claim passed them. This
entry records what the strengthened tests ask and what the three wait cases leave unjudged. It adds to
`164-the-wait-rows-of-the-tasks-scenario-and-their-three-cases.md` and replaces none of its statements.

**Premises each wait case reaches.** `witness::each_wait_case_judges_the_functions_of_its_invariant` runs each
wait case with the oracle on at seeds 0 to 63. At every seed `sim::i3::` counts a premise of `i3_c`, `end_waits`,
the `commit_step` rule and `end_work`, and each `sim::i6::` case counts one of `i6_c`, the `commit_step` rule and
`end_work`. Within the 64 seeds `sim::i3::` counts a premise of `i3_a`, `i3_d` and the registration rule, and the
stale-holder case counts one of `i6_h`. The sweep asked a premise of `i6_c` alone, so a `sim::i3::` case wired to
run with the oracle off passed every test of the file. The premises asked at every seed hold in any passing run
of the case: each run stores a wait, steps a row and ends a task, and a task ends `Done` only behind its settled
waits, so a commit follows a settled wait. `witness::a_wait_case_that_runs_with_the_oracle_off_judges_no_function`
is the control: it hands the check the `sim::i3::` shape with the oracle off and reads a finding for each premise
at each seed.

**Sizes each wait case draws.** `plan::each_wait_case_records_its_plan_and_runs_its_profile` asks that the plans
of seeds 0 to 63 draw every slot count of the case's range and every task count from one to four. A `sim::i3::`
shape cut to two slots or to one task passed before, since the test asked only that each plan lie inside the range.

**The host step's reading of a settlement answer.** `roles::waits::answered` holds what the host step does with
the answer of a `settle_wait` call: the witness it counts and the class of its error. `settle` hands it the
kernel's answer. The function stands apart so that a unit case hands it `NotDue` for a completion and for a due
timeout, an answer the reference kernel gives in no run because the store's clock never reads earlier than the
snapshot the offer was picked from. The report lines of all seven cases of the binary at seeds 0 to 63 are equal
before and after the split.

**Unit cases added in `roles::waits`.** A park whose wait a second settler times out first, ahead of the park's
first read and ahead of its commit, is refused, the task stays `Running` and the slot keeps its lease value. The
run step parks through `Run::step` once its rows are handled behind an open wait. An early timeout is offered in
the fault phase alone, and one answered `Unavailable` counts no row 12. A completion that settles its wait, and one
that meets its wait completed by another settler, count no witness of rows 5 and 6 that a role writes. Since
8022059 the engine alone writes `row5.early`, `row5.register` and the `reorder` word of an intake. Two cases of
`engine/tests/work.rs` hold the totals of the two counts in a run's report, at seeds 0 and 1 with the oracle on
and off: a run whose step creates its wait beside a pending completion counts `row5.early` once and no
`row5.register`, and a run that repeats the registration of a stored `Open` wait beside its pending completion
counts neither. The lost-reply case of that file and its control read the `reorder` word of a report, as does
`plan::a_run_without_reorder_reports_no_reorder`. The unit cases hold the role's side on its own inputs, in
eleven checks of the slot's counters and changed words. Both counts read 0 and the call changed no word behind a
registration ahead that takes its pending completion and behind an inline early step. `row5.early` reads 0 behind
the step that names the completed wait, and both counts read 0 behind the repeat of an `Open` wait beside its
pending completion. A late completion that meets its wait `TimedOut` and a settlement that another settler
overtook change no word. The recorded value of each settle pick names the offer's form.

**What the wait cases leave unjudged.** Each line is a planted kernel defect that the graded cases pass at every
seed of 0 to 63.

- A park that commits after its wait settled. Over the three cases the seeds 0 to 63 hold 141 parks and none that
  a settlement overtakes, so a kernel that parks without its check of the open wait passes them. The unit case
  `a_park_whose_witness_a_second_settlement_overtakes_is_refused_and_the_task_stays_running` of `roles::waits`
  fails that kernel: a first settlement sets the `woken` bit of the running task, and a second settler then
  times out the park's witness ahead of the park's commit with no put of the task's row. The unit case above
  passes under that kernel since ticket 174, whose settlement of a running task's wait puts the task's row, so
  the park's commit conflicts on the task's key and plans again.
- A step that marks a completion handled while its wait is `Open` or absent: the run step lists its row's own
  arrival alone (issue 30).
- A cancel that leaves the task's open waits `Open`: no predicate reads a cancel's settlement of waits, and the
  host's due timeout settles such a wait as it does behind a crash between a cancel's two commits.
- A finish admitted over an open wait: the run step finishes a task only once no wait of it stands `Open`
  (issue 17, decision 3).
- A claim granted over another worker's live lease, a claim that keeps the fencing token, and a wait stored with
  a deadline other than the requested one: the oracle takes the lease and the stored deadline as the kernel wrote
  them (issue 17, Verification Strategy). Under the kept token episode 2 ends with no commit answered `Fenced`,
  so the sweep fails on the three witnesses of row 13.
- A registration that completes its wait and leaves the completion `Pending`: no clause of the oracle reads it;
  the unit case of the early registration fails it.
