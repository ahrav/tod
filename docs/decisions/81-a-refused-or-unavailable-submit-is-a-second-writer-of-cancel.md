# A refused or unavailable submit is a second writer of `Cancelled` on a wait
Area: Tasks, ledger and gate

The M0 contract's cancel rule says a wait is cancelled together with its task, and `CancelRule::WithTask` keeps
that doc comment. `run_tool` adds a second writer of `WaitState::Cancelled`: where the sandbox answers its submit
`Unavailable` or `Refused`, the sandbox accepted nothing, so the verb loads the call's wait and, where it stands
`Open`, makes one fenced commit that puts it `Cancelled` under the version that load returned and writes nothing
else; a conflict plans that commit again. The verb then returns `Unavailable` or `Refused`; where the cancel's own
commit fails, its error stands in place of the submit's and the wait stays `Open`. The exposed task and the call
note stay. A submit that answers `OutcomeUnknown`, or a kind the kernel does not know, may have started the job,
so the verb returns the id with the wait `Open`, and no retry runs inside the verb.

A wake context can therefore show a `Cancelled` wait on a `Running` task. A late arrival under the cancelled
wait's id ends `Handled` when it is offered to the wait, and changes no other row.
