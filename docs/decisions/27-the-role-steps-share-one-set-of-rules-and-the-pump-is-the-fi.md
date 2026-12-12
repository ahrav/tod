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
  its operation, the first of the task's at the row's destination in key order, is `Confirmed`. A row whose
  operation is `Unknown` with no write held is passed: it counts as passed for the next row and bars the
  finish. Where a row matches several records (two events of its delivery, two operations of the task at its
  destination), the row reads the last event and the first operation in key order, as the end conditions do;
  the end conditions report such a duplicate themselves (I2.a, I2.c).
- **Choices** order by slot, source, task and row ordinal: a step lists its candidates in plan order, each
  with its plan ordinal, and `SlotContext::pick` draws one from the slot's stream, and draws nothing where no
  candidate stands. No choice reads a minted id or the order of a `scan`.
- **Decision records.** By decision 25 of the specification each choice enters the trace. `pick` records the
  number of candidates in the high 32 bits of the value and the chosen plan ordinal in the low 32 bits, under
  the kind its caller names, and the pump records its drawn batch size. The kinds of this unit are
  `roles::CLAIM` (`0x0200`), `roles::intake::PUMP` (`0x0201`) and `roles::intake::BATCH` (`0x0202`). The slot
  context hands each record to `Shared::decide` before the verb it chose starts; the engine fills in the slot's
  count of port calls and pushes it to the trace.
- **The lease value.** A run step keeps its lease value until it parks, finishes, or a verb returns `LeaseLost`
  or `TaskCancelled`; `fenced` drops it on either. `finish` also sets the value aside, as an action of the step,
  where the stored task is `Done` or `Cancelled` or where the task is blocked: no row of it is open and one is
  passed. A blocked task can never finish and no slot claims it, so a slot that kept its value would claim no
  other work for the rest of the run; setting it aside writes nothing, and the task and its operation stay as
  the store holds them. No step tests a token: the kernel judges, so a stale holder calls whichever fenced verb
  its row needs next. The stored expiry is read by the claim rule alone.
- **Claims.** A slot with no lease value claims a `Pending` or `Running` task with an open row, or with every
  row closed so that it can finish. A task that its own worker holds on the record is claimed only after the
  stored expiry has passed. A `Waiting` task is never chosen as a candidate, and neither is a task whose rows that are not
  closed are all passed. The claim accepts every classified result, since the contract leaves a claim by the
  current holder open.
- **Finishes.** No task is finished over open work: `finish` commits the finishing step only while every row is
  closed and the task is `Running`, so a task is finished once. The lease value is dropped when the finish
  answers `Ok`; a finish that applied and answered `Unavailable` keeps it until the next `finish`, which reads
  the task `Done` and sets the value aside.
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
