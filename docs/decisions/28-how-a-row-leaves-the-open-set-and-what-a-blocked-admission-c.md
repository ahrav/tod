# How a row leaves the open set and what a blocked admission checks
Area: Simulation rig

This sharpens two points of `27-the-role-steps-share-one-set-of-rules-and-the-pump-is-the-fi.md`, from the
fifth round of pull request 115's review; the rules stay.

- **Two ways a task becomes blocked.** A task is blocked once no row of it is open and one is passed. A row
  leaves the open set in two ways: a `dispatch` stores the task's last open row's operation `Unknown` with no
  write held, which passes it; or a `dispatch` or a settlement closes the last open row while another row stands
  passed already. Either way the task record keeps its version.
- **The blocked half of an admission recipe.** A claim that refused a blocked task at admission would check, in
  its commit, the store versions of the operations and the waits that the selection read, the task's own version,
  and each record that the selection read as absent as still absent. These are changes of the kernel's claim and
  no part of the rig; the claim stands as the reference kernel writes it.
- **The moved reading.** `roles::moved` is the one reading of whether a claim's task moved: `Done` or
  `Cancelled`, the two states from which the reference kernel's claim refuses. The claim reads the stored task
  only for an `IllegalTransition`, and classifies every other error with `moved` false.
