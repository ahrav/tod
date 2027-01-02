# The two call rules judge a step's one commit and a registration
Area: Simulation rig

Decision 7 of the simulation rig's specification states two rules that a state function cannot judge. They
stand in `slot.rs`, beside the marks they read, as pure functions over a verb's start mark and snapshots. Each
returns the core's `Tally`, its violations each with one clause id and the count of the instances whose premise
held under the rule's name. The engine applies them.

- **`commit_step(mark, after)`** (I1.f, I6.g). `after` is the snapshot after the first commit that the calling
  slot's own port call applies inside a `commit_step`. Each event the step marks handled is `Handled` there and
  bound to the lease's task, or the rule reports I1.f at the event's key; the reference kernel refuses a step
  that handles another task's event (`WrongTask`), so a correct kernel always passes the binding. Each wait of the step is stored under its correlation id, or the
  rule reports I6.g at the wait's key. A wait is judged by its key alone: the kernel keeps a wait that an
  earlier registration stored under that correlation id, whatever its task, and `after` alone cannot tell that
  wait from one this step wrote. Each intent of the step is stored as an operation whose task is the
  lease's task and whose destination is the intent's, or the rule reports I6.g at the task's key: the operation
  record holds no effect kind, and the oracle never derives an operation id (C6). The premise counts each judged
  step; a mark of another verb is not judged, and a step whose commit the store refused reaches no rule. `SlotContext::call` panics on a fenced verb marked
  with no lease, so the slot builds no such mark. A `commit_step` mark with no lease that a caller builds by hand
  is still judged: each event it marks handled fails I1.f, since the rule requires an event bound to a task, its
  waits are judged by their keys, and its intents, which name no task, add nothing. A wait is judged by its key
  alone because `after` alone cannot tell a wait this step wrote from one an earlier registration kept; telling
  them apart needs the snapshot before the commit, which decision 7 does not pass (request `27-review-rulings`).
- **`registration(mark, start, after)`** (I3.b). The mark gives the correlation id of its `register_wait` and the
  registering lease; a mark of another verb or with no lease is not judged. `start` is the last snapshot taken before the slot's start
  mark, and `after` the snapshot after the call's own commit. The engine applies the rule to the call's own commit, the one whose
  puts hold the wait's key; the rule itself reads the two snapshots alone. The premise counts each
  `register_wait` whose own commit adds the wait, absent from `start`, while `start` held its pending completion: an event with the
  correlation id, `Pending`, unbound or bound to the lease's task. The lease names the task, so a wait that the
  kernel stores under another task still meets its completion. A wait that `after` holds `Open` there is a
  violation of I3.b. A completion bound to another task completes no wait of this task, so it holds no premise.

Each rule's unit tests pass one value and, for each clause id it reports, that value with one edit, which reports
exactly that clause.
