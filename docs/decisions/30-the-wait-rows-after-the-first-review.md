# The wait rows after the first review
Area: Simulation rig

This entry amends `30-the-wait-rows-of-the-tasks-scenario.md` and
`30-the-wait-row-cases-and-the-sweep-of-the-tasks-file.md`, the workload of the all-words case in
`30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md`, and, for a standalone `request_effect`,
the rule of `30-the-host-and-run-steps-of-the-tasks-scenario.md` that a refusal's move is read after the call,
after the two review rounds of the wait rows' pull request. Where it and those files differ, this entry stands.

**Completions before their wait.** A completion taken in before its wait is stored is a `reorder` form of the
fault table. A `racing` completion is released while a registration is in flight, and a registration that then
fails before its put leaves the completion stored with no wait. So both `early` and `racing` stand only where
the run enables `reorder`: without it the class draw leaves `early` out and takes `racing` as `late`, with the
same count of draws, so a seed's other plan choices stay where they were. A registration answered `Ok` that
started with its completion stored `Pending` and no wait stored reports `reorder`, since that registration
marks the early completion handled.

**The shape's rules.** `TaskPlan::new` refuses, before its first draw, a shape that would leave a promised row
or task out or pass the scenario's sizes: task bounds that are reversed or that, with the goal pair, give fewer
than one or more than four tasks (`MAX_TASKS`); slot bounds that are reversed or stand outside one to three
(`MAX_SLOTS`); `both` with rows other than mixed rows; and a low task bound that gives `both` and `cancel` fewer
than one finding-serving task each. Four tasks with one row each and two for the task of `both` fit in
`MAX_ROWS`. `rows_of` refuses an effect-only task with more rows than destinations; a mixed row drawn as an
effect row takes a wait row once both destinations are used.

**The registration.** The run step's three registrations (the step that carries the wait, `register_wait`
ahead of it, and the registration made again) are one function. The registration made again carries new bytes:
where the deadline it would build equals the stored one, it takes the next millisecond, or the one before at the
largest timestamp, as the fault table's `duplicate` asks of a registration repeated. A refusal of a standalone
`request_effect` counts as a move where the task was not `Running` before the call as well as after it: a lease
value kept after a park that answered `Unavailable` can find its task woken to `Pending` and claimed again by
another slot inside the call. A registration's refusal is a move only where the task is not `Running` after the
call, since no answer of the reference kernel to a registration needs more.

**The witnesses.** `wait.racing` counts only a registration that started with neither its wait nor its completion stored and ended
with both stored. A timeout answered `NotDue` while the store's time stood at or past the deadline at the offer
fails the case as an unclassified error, since the store's clock never moves back. `row6` counts what decision
12 names: a completion answered `AlreadySettled` after a timeout, or a timeout due by the store's time at the
offer answered `AlreadySettled` after a completion; a settlement that loses to one of its own kind counts none.
Four counters join the sweep: `row12.minus_one` (a timeout answered `NotDue` offered one millisecond before the
deadline by the store's time) and `wait.timeout_at_deadline` (a timeout settled with the store's time on the
deadline at the offer and after the call), both under `sim::i3::`; `wait.again` (a registration made again of a settled wait
answered `Ok`) under `sim::i3::`; and `wait.park` (a park answered `Ok`) in any case. `step.named_stored` is
required twice: in `sim::i2::`, whose rows are effect rows alone, and in `sim::i3::`, whose rows are wait rows
alone.

**Offers and answers.** The host's snapshot enables a settlement offer and judges nothing: the kernel answers
by the wait, the event and the store's time it reads inside the call, which a nested step or a clock move can
change, so a settlement offered with no wait stored may find one, and a timeout offered before its deadline may
find the deadline passed.

**The crash case's slots.** `sim::i6::two_workers_crash_one_other_finishes` runs exactly two slots on one store.
A crash leaves one live worker until the engine refills the dead slot with a fresh worker; a drawn refill delay
and episode 3's held refill keep that interval for some steps.

**The all-words case.** The case passes two runs of its seed, both with all five words enabled: the drawn shape
(mixed rows, the goal pair, one or two finding-serving tasks, a cancel set of one, each continuation carried in
its step or set ahead of it by a draw), and a registering shape with two finding-serving tasks, the first holding
a wait row and an effect row at least, the second the cancel set, and every continuation registered or requested
ahead of its step. In the second run a `register_wait` puts its wait in every run, and the case requires the
registration rule there and the `commit_step` call rule in the first. By the lead's ruling the case asserts, by
name, a premise count above zero across the two runs for each predicate and end condition it reaches, save
`i3_a`, `i3_c`, `i3_d` and `i6_h`: their premises (a correlated event handled, a settled wait in a step, a wait
timed out, a task entering `Cancelled`) some seeds' schedules reach in neither run, so for them the case asserts
that the first run evaluated them. `i3_c` and `i6_h` joined that list at the merge of the effect rows' review
fixes, whose schedules reach neither premise at seeds 111 (`i3_c`) and 108, 142 and 338 (`i6_h`), where the
run's one cancel lands after its task is `Done`. `i5_e` judges intake probes, which
the cases of the intake scenario evaluate and no slot of the `tasks` scenario makes, and stays outside the list.
