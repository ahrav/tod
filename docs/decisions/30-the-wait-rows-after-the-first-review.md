# The wait rows after the first review
Area: Simulation rig

This entry amends `30-the-wait-rows-of-the-tasks-scenario.md` and
`30-the-wait-row-cases-and-the-sweep-of-the-tasks-file.md`, and the workload of the all-words case in
`30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md`, after the first review of the wait rows'
pull request. Where it and those files differ, this entry stands.

**Completions before their wait.** A completion taken in before its wait is stored is a `reorder` form of the
fault table. A `racing` completion is released while a registration is in flight, and a registration that then
fails before its put leaves the completion stored with no wait. So both `early` and `racing` stand only where
the run enables `reorder`: without it the class draw leaves `early` out and takes `racing` as `late`, with the
same count of draws, so a seed's other plan choices stay where they were. A registration answered `Ok` that
started with its completion stored `Pending` and no wait stored reports `reorder`, since that registration
marks the early completion handled.

**The shape's rules.** `TaskPlan::new` refuses a shape that would leave a promised row or task out: `both` with
rows other than mixed rows, `both` and `cancel` with fewer than two finding-serving tasks at the low bound, a
task of `both` with fewer than two rows of room, and any task with no row of room once each later task keeps
one. `rows_of` refuses an effect-only task with more rows than destinations; a mixed row drawn as an effect row
takes a wait row once both destinations are used.

**The registration.** The run step's three registrations (the step that carries the wait, `register_wait`
ahead of it, and the registration made again) are one function. The registration made again carries new bytes:
its deadline is one millisecond later where the deadline it would build equals the stored one, as the fault
table's `duplicate` asks of a registration repeated. A refusal of a registration in any of the three forms, or of a
standalone `request_effect`, counts as a move where the task was not `Running` before the call or after it: a
lease value kept after a park that answered `Unavailable` can find its task woken to `Pending` and claimed
again by another slot inside the call.

**The witnesses.** `wait.racing` counts only a registration that creates its wait. `row6` counts what decision
12 names: a completion answered `AlreadySettled` after a timeout, or a timeout due by the store's time at the
offer answered `AlreadySettled` after a completion; a settlement that loses to one of its own kind counts none.
Four counters join the sweep: `row12.minus_one` (a timeout answered `NotDue` offered one millisecond before the
deadline by the store's time) and `wait.timeout_at_deadline` (a timeout settled with the store's time on the
deadline at the offer), both under `sim::i3::`; `wait.again` (a registration made again of a settled wait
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

**The all-words case.** The case draws mixed rows with two finding-serving tasks: the first holds a wait row and
an effect row at least, the second is the cancel set of one, and every continuation is registered or requested
ahead of its step. So a `register_wait` applies a put of its wait in every run, and the case requires the
registration rule among the functions it evaluated. `i5_e` judges intake probes, which no slot of the `tasks`
scenario makes, and stays outside the list.
