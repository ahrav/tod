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
  finish.
- **Choices** order by slot, source, task and row ordinal: a step lists its candidates in plan order and draws
  one from the slot's stream. No choice reads a minted id or the order of a `scan`.
- **The lease value.** A run step keeps its lease value until it parks, finishes, or a verb returns `LeaseLost`
  or `TaskCancelled`; `fenced` drops it on either. No step tests a token or an expiry itself: the kernel judges,
  so a stale holder calls whichever fenced verb its row needs next.
- **Claims.** A slot with no lease value claims a `Pending` or `Running` task with an open row, or with every
  row closed so that it can finish. A task that its own worker holds on the record is claimed only after the
  stored expiry has passed. A `Waiting` task is never claimed, and neither is a task whose rows that are not
  closed are all passed. The claim accepts every classified result, since the contract leaves a claim by the
  current holder open.
- **Finishes.** No task is finished over open work: `finish` commits the finishing step only while every row is
  closed and the task is `Running`, so a task is finished once. A slot whose stored task is already `Done` drops
  its lease value.
- **Unchanged state.** An attempt that changed nothing is held in the slot's memory and not made again on
  unchanged state, and the slot reports nothing enabled. Without this rule the liveness phase never ends.
- **A refused park.** A park that the kernel refuses because a nested settlement closed its wait is a classified
  outcome (see the error classes).
- **The pump step.** `Pump` calls `intake` on a source that is unread (the pushes pass the stored length),
  unacknowledged (the acknowledged length is below the stored one) or failed (the cursor holds a failure). Its
  batch size is drawn from its range in the slot's stream, and it rests while its hold holds. The `burst`
  profiles set both.
