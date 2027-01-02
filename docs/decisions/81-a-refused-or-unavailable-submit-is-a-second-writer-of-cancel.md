# A refused or unavailable submit is a second writer of `Cancelled` on a wait
Area: Tasks, ledger and gate

The M0 contract's cancel rule says a wait is cancelled together with its task, and `CancelRule::WithTask` keeps
that doc comment. `run_tool` adds a second writer of `WaitState::Cancelled`: where the sandbox answers its submit
`Unavailable` or `Refused`, the sandbox accepted nothing, so the verb loads the call's wait. A wait that another
task holds, open or settled, ends the cancel with `WrongTask` and no commit; an absent wait, and a settled wait of
the lease's task, end it with no commit. For an `Open` wait of the lease's task the cancel judges the lease as
`renew` does and makes one commit that puts the wait `Cancelled` under the version its load returned. Where the
task is `Waiting`, as after a park under the same lease that may wait on this wait, the fence guards that commit
and it also puts the task `Pending` under the version read, as a completion and a timeout do, so no parked task
is left with no open wait. Otherwise the fence and a check of the task row at the version read guard it, and it
writes nothing else. A conflict plans that commit again from fresh reads, so a renewal that lands first is
planned around. A task that already woke to `Pending` has the wait cancelled like a `Running` one.

The verb then returns `Unavailable` or `Refused`; where the cancel fails, its own error stands in place of the
submit's. Every error of the cancel but `Unavailable` (`NotFound` or `NotLeased` of the task, `TaskCancelled`,
`LeaseLost`, `Contended`, `TooLarge`, `WrongTask`) means its commit applied nothing, and the wait stays as another
writer left it; after `TaskCancelled` the task's own cancel or the wait's timeout settles it. After `Unavailable`
the cancel's outcome is unknown. The cancel writes `Cancelled` only where its guarded commit applies, and another
writer, such as a due timeout, may settle the wait first, so a reader takes the wait's state from the stored wait
and never from the error. A call that returns `Contended` after its cancel's every plan conflicted answers the
lease check's refusal in its place where a fresh check finds one. In every case the sandbox accepted no job.
The exposed task and the call note stay. A submit that answers `OutcomeUnknown`, or a kind the kernel does not
know, may have started the job, so the verb leaves the wait it committed `Open`, cancels nothing, runs no retry
and returns the id. Another writer, such as a completion or a due timeout, may settle that wait ahead of the
verb's return, so a successor reads the stored wait. That id names the recorded call, not a confirmed job. Probes
settle no wait: a call whose wait is `Open` is not made again, whatever the probe of its job reads, and a call
whose wait timed out or was cancelled may be made again, as a new call with a new id. Behind a timeout the new
call is refused `Unavailable` while `Compute::held` still lists the timed-out call's instance at its limit,
whether or not it lists a usable instance beside it, as "A call at the limit" of
`docs/decisions/81-run-tool-and-ask-person-have-bodies-and-jobs-and-job-log-joi.md` says.

A wake context can therefore show a `Cancelled` wait on a `Running` task. A late arrival under the cancelled
wait's id ends `Handled` when it is offered to the wait, and changes no other row.
