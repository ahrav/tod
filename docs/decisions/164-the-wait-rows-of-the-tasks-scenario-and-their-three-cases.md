# The wait rows of the tasks scenario and their three cases
Area: Tasks scenario

Issue 164 builds the second part of the `tasks` scenario of issue 30: the wait rows, the three graded cases
`sim::i3::waits_settle_once_under_racing_settlers`, `sim::i6::two_workers_crash_one_other_finishes` and
`sim::i6::stale_holder_is_fenced_inside_a_verb`, and the rows of the sweep that the wait rows own. The code
stands in `crates/tod-sim/src/plan_waits.rs`, `crates/tod-sim/src/roles/waits.rs` and
`crates/tod-sim/src/scenarios/waits.rs`.

**The plan.** A wait row holds a correlation id minted from its two plan ordinals, a deadline drawn as a
duration from 0, 1, 20,000 and 50,000 milliseconds, and an arrival class drawn from four. The run step adds the
duration to the store's time when it builds the request, so a wait of 0 is due at once and a wait of 1 stands
one millisecond before its deadline until the store clock moves. A completion is an arrival of its own that
carries the wait's correlation id and names the row's task:

- early: released once the task is stored; the run step holds the registration back until the completion is
  stored;
- racing: released while a `register_wait` or a `commit_step` that names the wait is in flight, or once the
  wait is stored;
- late: released once the wait is stored;
- never: no completion, so the wait times out.

An early completion is the `reorder` form "a completion taken in before its wait registers", and a racing or late
completion behind a deadline of 0 or 1 ms reaches the form "or after the wait settled". The plan draws the
early class, and the short deadlines for a racing or late row, only where the run enables `reorder`. A
registration that finds its early completion and a completion offered to a timed-out wait report `reorder` where
the run enables it, in either phase; in a run without `reorder` a crash, a delay or the liveness phase's clock
can still reach both outcomes, and they count their witnesses with no word.

A racing or late completion is also released once its task reads `Cancelled`, since a cancelled task may never
register the wait and the liveness phase fails a planned arrival that stays unpushed. A case's `Waits` value
names its rows: effect rows alone (the effect-row cases, drawn as before), wait rows alone, or mixed. In a mixed
plan each row's kind is drawn, two effect rows at most a task, and the first finding-serving task holds a wait
row first and an effect row second, so the plan holds both kinds and a cancelled first task has an effect row
for its cancel point. With `ahead` the run step registers every wait and requests every intent ahead of its
step. With `early_first`, in a run that enables `reorder`, row 0 of the first finding-serving task is early and
registered ahead; the all-words case enables every word, so each of its runs holds that row.

`TaskPlan::new` refuses, ahead of any draw, a shape whose rows cannot hold its rules: wait rows alone beside a
cancel set or a goal pair (each holds an effect row), `early_first` with effect rows alone, and mixed rows whose
task range admits no finding-serving task (reported as a `shape.tasks` range outside its sizes). A completion,
and a later row's own arrival, follow the task that the first row's delivery names through its one event that
carries no correlation id, where that task is stored, the rule by which `claim` resolves a row.

The plan records its draws in the trace ahead of the first fill under the kinds `0x0520` to `0x0523`: the slot
count and the closing verb, each task, each row, and each wait row's deadline. The effect-row cases record theirs
the same way, so the digests of every case of the scenario moved once with this change.

**The host step** gains one action beside `bind`, the receipt verbs and the cancel, so its drawn order runs over
four actions. The action does one enabled thing of: `settle_wait` with the completion, for a `Pending`
completion whose wait is stored in any state, and in the fault phase also where no wait is stored; `settle_wait`
with a timeout for an `Open` wait at or past its deadline; and in the fault phase a timeout for an `Open` wait one
millisecond before its deadline, and in the fault phase a due timeout to a completed wait. The pick is recorded
under kind `0x0510`. A host of a plan with no wait row takes the action as idle before it reads the store, so the
effect-row cases draw and record as before. A correct kernel answers `NotDue` only to the timeout offered one
millisecond before its deadline; `NotDue` to a completion or to a timeout due at the pick fails the step as an
unclassified error.

**The run step.** The step for a wait row handles the row's own arrival and names the wait: inside the step, or
registered ahead with `register_wait` and named again in the step, as the kernel refuses a continuing step that
marks an event handled and names no wait of its own task and no intent. The form is drawn under `KIND_AHEAD` as
for an effect row. Once every row's event is handled and a wait of the task stands `Open`, the step parks the task
and drops the lease value; a settlement returns the task to `Pending` and a later claim takes it up. Where the run
enables `duplicate`, the repeated request also repeats a stored registration of the lease's task. Its request
asks the store's time at the request plus the planned duration plus one millisecond, so it differs from the
first request's deadline wherever the store clock stood still between the two. Each slot repeats a row once:
an `Ok` answer spends the row's repeat, a refusal leaves it. The repeat reports `duplicate` where the wait's
stored deadline moved across the call, and an `Ok` repeat that leaves the wait as it stood reports nothing.

**The three cases** follow decision 11 of issue 17. `sim::i3::` runs two to three slots over wait rows alone,
with drawn crashes and no episode. `sim::i6::two_workers_crash_one_other_finishes` runs exactly two slots over
mixed rows with drawn crashes and episode 3. `sim::i6::stale_holder_is_fenced_inside_a_verb` runs exactly two
slots over mixed rows registered and requested ahead, a cancel set of one, no drawn crash and episode 2.

**Witness counters of the wait rows**, counted at the outcome through the slot context:

- `row5.early`: a registration answered `Ok` whose slot read the completion `Pending` and no wait stored;
- `row5.no_wait`: a completion offered where no wait is stored, answered `NotRegistered`;
- `row5.register`: a `register_wait` ahead of its step answered `Ok` whose slot read the completion `Pending` and
  no wait stored;
- `row6.after_timeout`: a completion offered to a timed-out wait, answered as settled; `row6.after_completion`:
  a due timeout offered to a completed wait, answered as settled;
- `row12.store`: a timeout one millisecond before the deadline answered `NotDue` with the store's time below the
  deadline after the call; `row12.slot_clock`: such an attempt by a slot whose own clock read at or past it.

**The sweep** of `crates/tod-sim/tests/tasks.rs` asks, beside the first part's list, the three counters of row
5 and both of row 6 in any case, the two counters of row 12 in `sim::i3::`, the three counters of row 13 and row 14 in
`sim::i6::`, and a premise of `i6_c` in each `sim::i6::` case. Rows 11 and 13 stand for episodes 1 and 2;
episodes 3 and 4 keep their own counters. `sim::i6::two_workers_crash_one_other_finishes` must itself reach
episode 3 and row 9, the takeover from a crashed holder, within seeds 0 to 63. The sweep compares the oracle on
and off at seed 0, the plan's reading for this ticket. This replaces the statement of
`30-review-changes-to-the-tasks-scenario-s-effect-rows.md` that the sweep compares at seed 15; the checks it gave
seed 15 move to the eight seeds of cohort 7, 7 to 63, which enable every word. At each of them the run of each
case with the oracle on passes and holds the premises the sweep asks of its prefix (`end_work` under
`sim::i2::`, `i6_c` under `sim::i6::`), the run with the oracle off holds no premise and no accepted count, the
two runs give one digest and one set of witness counters, and each case meets a fault inside a verb at one of
them.

**The all-words case** gains mixed rows with the first wait row early and registered ahead, so each seed makes a
`register_wait` that starts with its completion pending, and it asserts the registration rule evaluated with a
premise count above zero. This replaces the statement of
`30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md` that the case runs the effect rows: the
registration rule judges a `register_wait` whose completion is pending, and only a wait row reaches it. The test
of a cohort-only profile runs at seed 1, cohort 1, which enables `crash` and `reorder`, so the forced row stands
and every premise holds while the enabled words fall short.

**The lease-expiry replays.** `30-review-changes-to-the-tasks-scenario-s-effect-rows.md` names seeds 10 and 15
of `sim::i2::` as reaching a liveness end on a stored lease expiry with the slot's role order drawn. The wait
rows record the plan in the trace and add the host's fourth action, which moves every schedule of the scenario,
so the two seeds, with seed 45, now stand as replays of the schedules where the failure was found; the engine's
test `a_lease_expiry_at_the_store_time_moves_the_clock_past_it` guards the rule.

**Two readings of the base.** Every `commit_step` of the reference kernel puts the task record: the plan of a step
ends with the task's put under the version its lease read, on every commit path, so episode 2 leaves
`commit_step` out as issue 17 has it. The finish of a slot whose stored task is other than `Running` sets its
lease value aside with no fenced call; this part adds none, since episode 2 and the expiry takeovers already bring
stale holders to the fence inside a verb, which rows 10 and 13 count.
