# The claim reads its task's state after an IllegalTransition alone
Area: Simulation rig

This sharpens the `Moved` row of `27-the-role-core-s-error-classes-come-from-the-reference-kernel.md`, from
the fifth round of pull request 115's review; the class table stays.

`roles::claim_class` is the one reading of a claim's error. For `IllegalTransition` the claim reads the stored
task after the call and passes `moved` true where the task is `Done` or `Cancelled` (`roles::claim_moved`), the
two states from which the reference kernel's claim refuses; an absent task and every other state leave the error
unclassified. Every other error of the claim goes to `classify` with `moved` false and takes no read after the
call, since `classify` reads `moved` in the `IllegalTransition` arm alone. The claim's selection reads its own
snapshot ahead of the call; the read after the call is a second snapshot through the world's unwrapped host
store, so it makes no port call and leaves the trace and the run's digest as they are, and it sees a cancel or a
finish that a nested step made inside the call.
