# `commit_step` refuses two steps, by the decision panel's ruling
Area: Kernel verbs

This entry replaces the two readings of decision 8 that the bullet on `commit_step` in "The reference kernel's
verb bodies" keeps on the lead's ruling on request `11-review-spec-readings`: that a step may mark handled an
event bound to its task that carries a correlation id, and that a `Continue` step with no wait and no intent
marks its events in the commit of the task's own record. The campaign's decision panel ruled against that
reading, and `commit_step` refuses both steps with `KernelError::IllegalTransition`, before any blob put or
commit, as commit `3683f89` had it.

- **A completion before its wait (invariant 3, three seats of three).** A pending event that carries a
  correlation id is a completion, and it is consumed only by settling a wait. `commit_step` refuses to mark such
  an event handled while no wait for its correlation id is stored or stands among the step's own waits. A
  completion that arrives before its wait registers stays observable as a pending event; a step that marked it
  handled first would let a later `register_wait` open a wait that times out, and a successor with the
  transcript discarded could not find the completion. A step that holds the wait plans it as `register_wait`
  does, so the event completes that wait in the step's commit.
- **A handled mark with nothing that continues it (invariant 1, two seats of three).** A handled mark needs, in
  the same commit, what continues the event: a wait, an operation intent, or the task's end, a finish as `Done`
  or a park into `Waiting`. `commit_step` refuses a `Continue` step that marks an event handled and holds no wait
  and no intent, so what comes next never lives in a transcript alone. The dissenting seat would have kept the
  lead's reading: a wait or an intent that its own verb stored before the step is a safe order, and this refusal
  refuses it too.

Open for the tasks, leases and waits package: whether such a completion stays pending for good when no wait for
its correlation id ever registers, and whether a step may cite a wait or an intent stored before it as what
continues its events.
