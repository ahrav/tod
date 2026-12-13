# The wait rows of the tasks scenario
Area: Simulation rig

This extends `30-the-host-and-run-steps-of-the-tasks-scenario.md` and `30-the-task-plan-of-the-tasks-scenario.md`
with the wait rows, which stand in `plan_waits.rs`, `roles/waits.rs` and `scenarios/waits.rs`.

**The plan.** A wait row carries its correlation id, minted from the params stream at the store's start, a
deadline planned as a duration (5, 20, 45 or 90 seconds; the run step adds it to the store's time when it builds
the request) and the arrival class of its completion, an arrival under delivery key `t<task>r<row>c` that
carries the correlation id and names no task:

- early: pushed at once, so it is stored before its wait registers; the run step holds the row's registration,
  ahead of the step and inside it, back until the completion's event is stored. A completion taken in before
  its wait registers is a `reorder` form of the fault table, so the plan draws this class only where the run
  enables `reorder`;
- racing: released while a verb in flight registers the wait (a `register_wait` of its id, or a `commit_step`
  that carries it), or once the wait is stored; the engine pushes inside every port call, so the push lands
  inside the registration;
- late: released once the wait is stored;
- never: no completion, so the wait times out.

A shape draws effect rows alone, wait rows alone, or both (`Rows`); with `both` the first finding-serving task
holds one wait row and one effect row at least, in drawn order, and the cancel set moves to the second, which
holds effect rows alone. With `ahead` the run step registers or requests every row's continuation ahead of its
step.

**The host step** adds two actions:

- `settle_wait` with a completion, for a `Pending` completion whose wait is stored. In the fault phase it also
  offers the settlement where no wait is stored: a legal call that a correct kernel answers `NotRegistered`.
- `settle_wait` with a timeout, for an `Open` wait at or past its deadline by the store's time. In the fault
  phase it also tries a timeout one millisecond before the deadline, or while the slot's own clock stands at or
  past the deadline and the store's time below it: legal calls that a correct kernel refuses with `NotDue`.

**The run step** adds the wait row's step and two actions:

- The step for a wait row carries the row's wait; by a draw, or always with `ahead`, the wait is first
  registered with `register_wait`, and the step then names the stored wait again.
- Park, once every row's event is handled and a wait of the lease's task is `Open`: a `commit_step` with no
  handled event, no wait and no intent, ending `Park`. The lease value is dropped when the park answers `Ok`. A
  park that the kernel refuses because its wait settled inside the call is a move.
- Where the run enables `duplicate`, a registration made again for a stored wait of the lease's task, `Open` or
  settled, once for each row and slot.

The role side counts row 5's three witnesses (`row5.early`: a registration, ahead or inside the step, answered
`Ok` that started with its completion stored `Pending` and no wait stored; `row5.unregistered`: a settlement
answered `NotRegistered`; `row5.registration`: such a `register_wait` ahead of its step), row 6's (`row6`: a
settlement answered `AlreadySettled`) and row 12's two (`row12.store`: a timeout answered `NotDue` while the
store's time stayed below the deadline; `row12.clock`: such an attempt by a slot whose own clock was at or past
the deadline before the call), and `wait.racing`, a registration answered `Ok` whose completion's event was
stored inside the call. A registration made again reports `duplicate` where it answered `Ok` and the state
moved inside it. A wait row's step that names a wait registered ahead of it counts `step.named_stored`.
