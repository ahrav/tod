# The claim reads its task's state after an IllegalTransition alone
Area: Simulation rig

This sharpens the `Moved` row of `27-the-role-core-s-error-classes-come-from-the-reference-kernel.md`, from
the fifth round of pull request 115's review; the class table stays.

`roles::claim_class` is the role core's reading of a claim's error. For `IllegalTransition` the claim reads the stored
task after the call and passes `moved` true where the task is `Done` or `Cancelled`, the two states from which
the reference kernel's claim refuses; an absent task and every other state leave the error
unclassified. Every other error of the claim goes to `classify` with `moved` false and takes no read after the
call, since `classify` reads `moved` in the `IllegalTransition` arm alone. Two other sites keep a copy of this
reading and call `classify` themselves: the engine's claim of episode 2, `Run::claim_for` in `engine.rs`, and the
test worker of `engine/tests/work.rs`. Each reads the stored task after every error of its claim and passes
`moved` true for `Done` or `Cancelled`, which gives the same class. The `holder` fixture of `engine/tests.rs`
judges its claim's error with `moved` false and makes no read.

The role core's selection builds no snapshot. Ahead of the call it reads the store through the world's unwrapped
host handle: each planned task's first event by its delivery's index entry (`World::unique_event`), the task by
its key (`World::task`), and for the rows' progress the task's operations, each wait row's record, each other
row's event and the destinations' held writes. The read after the call is one more read of the task's key
through the same handle, so it makes no port call and leaves the trace and the run's digest as they are, and it
sees a cancel or a finish that a nested step made inside the call. The engine's copy reads the task's key the
same way; the test worker's copy reads the task from a snapshot it builds after the call.
