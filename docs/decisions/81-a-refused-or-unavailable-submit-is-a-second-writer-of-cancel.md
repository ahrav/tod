# A refused or unavailable submit is a second writer of `Cancelled` on a wait
Area: Tasks, ledger and gate

The M0 contract's cancel rule says a wait is cancelled together with its task, and `CancelRule::WithTask` keeps
that doc comment. `run_tool` adds a second writer of `WaitState::Cancelled`: where the sandbox answers its submit
`Unavailable` or `Refused`, the sandbox accepted nothing, so the verb loads the call's wait and, where it stands
`Open`, belongs to the lease's task and that task is `Running`, makes one commit, guarded by the fence and a check
of the task row at the version read, that puts the wait `Cancelled` under the version its load returned and writes
nothing else; a conflict plans that commit again from fresh reads, so a renewal that lands first is planned
around. A wait that is absent or already settled ends the cancel with no commit. A task that left `Running`
before the cancel's commit, as a park under the same lease that waits on this wait, keeps the wait `Open`: the
wait's arrival or its timeout settles it and wakes the task, so no parked task is left with no open wait. A wait
that another task holds ends the cancel with `WrongTask` and no commit.

The verb then returns `Unavailable` or `Refused`; where the cancel fails, its own error stands in place of the
submit's. After `LeaseLost`, `Contended`, `TooLarge` or `WrongTask` from the cancel its commit applied nothing and
the wait stays as another writer left it. After `Unavailable` the cancel's outcome is unknown, and the wait stands
`Open` or `Cancelled`: a reader takes its state from the stored wait. In every case the sandbox accepted no job.
The exposed task and the call note stay. A submit that answers `OutcomeUnknown`, or a kind the kernel does not
know, may have started the job, so the verb returns the id with the wait `Open`, and no retry runs inside the
verb. That id names the recorded call, not a confirmed job. Probes settle no wait: a call whose wait is `Open` is
not made again, whatever the probe of its job reads, and a call whose wait timed out or was cancelled may be made
again, as a new call with a new id.

A wake context can therefore show a `Cancelled` wait on a `Running` task. A late arrival under the cancelled
wait's id ends `Handled` when it is offered to the wait, and changes no other row.
