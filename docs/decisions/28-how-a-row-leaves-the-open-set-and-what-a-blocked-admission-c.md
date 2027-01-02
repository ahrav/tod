# How a row leaves the open set and what a blocked admission checks
Area: Simulation rig

This sharpens two points of `27-the-role-steps-share-one-set-of-rules-and-the-pump-is-the-fi.md`, from the
fifth round of pull request 115's review; the rules stay.

- **Two ways a task becomes blocked.** A task is blocked once no row of it is open and one is passed, whatever
  write brought its rows there. A row leaves the open set in two ways: a `dispatch` stores the task's last open
  row's operation `Unknown` with no write held, which passes it; or a write closes the last open row while
  another row stands passed already. A row closes once its event is `Handled` and bound to the task and its
  wait is settled or its operation `Confirmed`, so the closing write may be a `dispatch`, a `reconcile`, a
  `record_receipt`, a wait's settlement or a step that handles the row's event; these are the writes the roles
  meet, and any other write that brings the rows to the same states blocks the task as well. A `dispatch`, a
  `reconcile`, a `record_receipt` and the settlement of a wait whose task is not `Waiting` leave the task record
  alone, so it keeps its version: a timeout settlement puts the wait alone, and a completion settlement puts the
  wait and, where its completion event is not yet `Handled` and bound, that event. The settlement of a `Waiting`
  task's wait puts the task as `Pending`, and a step that handles an event puts the task.
- **The blocked half of an admission recipe.** A claim that refused a blocked task at admission would check, in
  its commit, the store versions of the operations and the waits that the selection read, the task's own version,
  and each record that the selection read as absent as still absent. These are changes of the kernel's claim and
  no part of the rig; the claim stands as the reference kernel writes it.
