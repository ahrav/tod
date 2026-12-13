# A park takes no completion that its step leaves unlisted
Area: Tasks, ledger and gate

This entry extends decision 7 of "The staged finish, a completion beside its settled wait, and a handled mark
that names its continuation", and decisions 6 and 7 of the tasks, ledger and gate specification (#52). A `Park`
step that names a new wait whose completion is already stored is refused with `IllegalTransition` where the step
leaves that completion out of its handled list. Such a wait is born `Completed` in the step's commit, and the
commit marks its event `Handled`. Beside another open wait the park was admitted and left the task `Waiting`,
with no wake for the completion the commit took, since only `settle_wait` wakes a `Waiting` task and it settles
waits stored `Open`.

- The step is refused, and the kernel adds no second commit that wakes the task: the refusal stores nothing, so
  the task stays `Running` and the completion stays `Pending` and unbound. The run's next call is
  `register_wait` on the born wait, with the correlation id the refused step named: its registering commit
  stores the wait `Completed`, binds the completion to the task and marks it `Handled`, so the run needs no event
  id it cannot see, and a park that names that wait beside another open wait then commits. A wake in a second
  commit could fail after the first and leave the task `Waiting` with no `Open` wait for the host's poll to
  settle.
- The refusal stands after the continuation rule and before the park's witness and any payload put, as the
  park's other refusals do. A park with no other open wait meets the same answer from `machines::task`.
- A park that lists the completion as handled commits: the run has acted on it in that step, and the task waits
  on its other open wait. `Continue` and `Finish` steps beside a wait born `Completed` keep their answers, and a
  park whose waits are all stored `Open` keeps the further look.
