# The role steps share one set of rules, and the pump is the first role
Area: Simulation rig

Decision 3 of the simulation rig's specification names four role steps, each doing one enabled thing over a slot
context: the pump (`intake`), the probe (`intake_health`), the host and the run. This unit builds the rules
every role shares, in `roles/mod.rs`, and the pump step, in `roles/intake.rs`, the module that the library's
module list gives the pump and the probe.

- **The step type.** `Role::step(&mut self, &mut SlotContext)` returns whether the step did something
  (`Did::Acted`) or found nothing enabled (`Did::Idle`). A step reports a failure by its return value and never
  panics.
- **The plan.** The shared rules read the planned tasks and their rows from the core's `ExpectedWork`. A planned
  task's stored task is the task that its first row's event is bound to. A row is closed as the end conditions
  close it: its event is `Handled` and bound to the task, and its wait is stored for the task and not `Open`, or
  the one operation of the task at the row's destination is `Confirmed`. A row whose
  operation is `Unknown` with no write held is passed: it counts as passed for the next row and bars the
  finish. Where a row matches several records (two events of its delivery, two operations of the task at its
  destination), the row resolves to none of them: two events give the row no event and the plan no task, and
  two operations leave the row open. No choice then reads which record sorts first. `end_work` reports a second
  operation of a row (I2.c); a second event of one delivery is a defect of the router that no end condition
  names.
- **Choices** order by slot, source, task and row ordinal: a step lists its candidates in plan order, each
  with its plan ordinal, and `SlotContext::pick` draws one from the slot's stream, and draws nothing where no
  candidate stands. No choice reads a minted id or the order of a `scan`.
- **Decision records.** By decision 10 of the specification each decision enters the trace, in the record that
  `25-a-run-is-named-by-commit-case-and-seed-and-its-digest-covers.md` gives with the kind ranges. `pick` records the
  number of candidates in the high 32 bits of the value and the chosen plan ordinal in the low 32 bits, under
  the kind its caller names, and the pump records its drawn batch size. The kinds of this unit are
  `roles::CLAIM` (`0x0200`), `roles::intake::PUMP` (`0x0201`) and `roles::intake::BATCH` (`0x0202`). The slot
  context hands each record to `Shared::decide` before the verb it chose starts; the engine fills in the slot's
  count of port calls and pushes it to the trace.
- **The lease value.** A run step keeps its lease value until it parks, finishes, or a verb returns `LeaseLost`
  or `TaskCancelled`; `fenced` drops it on either. `finish` also sets the value aside, as an action of the step,
  where the stored task is other than `Running` (`Done`, `Cancelled`, `Pending` or `Waiting`) or where the task
  is blocked: no row of it is open and one is passed. On a `Pending` or `Waiting` task a step, a new wait and a
  new or replaced intent need a `Running` task, so a new claim. Under a lease whose token is still the stored
  one the reference kernel still runs a `dispatch` there, and it still answers a repeated `register_wait` of a
  stored wait and a repeated `request_effect` of an operation past `Intended`; the slot gives these up with the
  value. While its row stays `Unknown` with no write held a blocked task cannot finish and no slot selects it as
  a candidate, so a slot that kept its value would claim no other work; a later held write or receipt makes the
  task a candidate again under the claim rule. Setting the value aside writes nothing, and the task and its
  operation stay as the store holds them. The held lease goes to the kernel as it is, with no test of its token or expiry: the kernel
  judges, so a stale holder calls whichever fenced verb its row needs next. The stored expiry of a task is read by
  the claim rule alone, to choose candidates.
- **Claims.** A slot with no lease value claims a `Pending` or `Running` task with an open row, or with every
  row closed so that it can finish. A task that its own worker holds on the record is claimed only after the
  stored expiry has passed. A `Waiting` task is never chosen as a candidate, and neither is a task whose rows that are not
  closed are all passed. The claim accepts every classified result, since the contract leaves a claim by the
  current holder open.
- **Selection and admission.** The claim rules are rules of candidate selection: `claim` reads them on the
  observer's snapshot and then calls `Kernel::claim`, the contract's verb, which reads the task again and commits
  under the task's version alone. The reference kernel runs unchanged under the rig, and the rig adds no claim
  of its own to it. A step of another slot that runs between the selection and the claim's commit can therefore
  leave the slot with a lease on a task that the selection would have passed over. Two such schedules are
  pinned by tests of `roles/mod.rs`, each with the nested step ahead of the claim's read, its clock call and its
  commit:
  - *A park.* The holder, its lease past the stored expiry, parks the task. `Kernel::claim` grants a `Waiting`
    task whose lease has expired, the takeover of a parked task, so the slot keeps the granted lease, and the
    task is `Running` again under the raised token with its wait still `Open`. `finish` leaves the value in
    place while the row is open (`a_claim_takes_over_a_task_that_a_nested_step_parked`).
  - *A blocking dispatch.* The old holder's dispatch meets a dropped request and stores the operation `Unknown`
    with no write held. The dispatch puts the operation alone, so the task keeps its version and the claim's
    first commit applies: the slot holds a lease on a blocked task (no row open, one passed), and the stored
    token and holder are the claimant's. `finish` then sets the value aside and writes nothing
    (`a_claim_commits_over_a_nested_dispatch_that_blocked_its_task`).

  A guarantee at admission, that no lease is granted on a `Waiting` or a blocked task, has two halves. For a
  blocked task, whose rows a dispatch or a settlement closed with the task record unchanged, the claim's commit
  would check the versions of the operations and waits that the selection read. For a `Waiting` task, which a
  park reaches by writing the task itself, also over a wait registered ahead of the park, the claim would refuse
  the `Waiting` state it reads on each plan, or check the task version that the selection read. Both halves are
  changes of the kernel's claim and no part of this unit; the kernel's takeover of a parked task stands as it
  is.
- **Finishes.** No task is finished over open work: `finish` commits the finishing step only while every row is
  closed and the task is `Running`, so a task is finished once. The lease value is dropped when the finish
  answers `Ok`; a finish that applied and answered `Unavailable` keeps it until the next `finish`, which reads
  the task `Done` and sets the value aside. Every error of the finish is classified with `moved` false (see the
  error classes).
- **Marks of a step.** `step_verb(&step)` builds a `commit_step`'s start mark from the `Step` value itself (its
  handled events, its waits' correlation ids, its intents' destinations), so the mark the call rule reads is
  the step the kernel commits.
- **Unchanged state.** An attempt that changed nothing is held in the slot's memory and not made again on
  unchanged state, and the slot reports nothing enabled. Without this rule the liveness phase never ends.
- **A refused park.** A park that the kernel refuses because a nested settlement closed its wait is a classified
  outcome (see the error classes).
- **The pump step.** `Pump` calls `intake` on a source that is unread (the pushes pass the stored length),
  unacknowledged (the acknowledged length is below the stored one) or failed (the cursor holds a failure). Its
  batch size is drawn from its range in the slot's stream, at least 1 so that every intake can consume a
  delivery and at most the range's end (1 where the end is 0; an inverted range draws its end), and it
  rests while its hold holds. The `burst`
  profiles set both.
