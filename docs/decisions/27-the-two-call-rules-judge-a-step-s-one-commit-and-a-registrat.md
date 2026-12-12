# The two call rules judge a step's one commit and a registration
Area: Simulation rig

Decision 7 of the simulation rig's specification states two rules that a state function cannot judge. They
stand in `slot.rs`, beside the marks they read, as pure functions over a verb's start mark and snapshots. Each
returns the core's `Tally`, its violations each with one clause id and the count of the instances whose premise
held under the rule's name. The engine applies them.

- **`commit_step(mark, after)`** (I1.f, I6.g). `after` is the snapshot after the first commit that the calling
  slot's own port call applies inside a `commit_step`. Each event the step marks handled is `Handled` there, or
  the rule reports I1.f at the event's key. Each wait of the step is stored under its correlation id, or the
  rule reports I6.g at the wait's key. Each intent of the step is stored as an operation whose task is the
  lease's task and whose destination is the intent's, or the rule reports I6.g at the task's key: the operation
  record holds no effect kind, and the oracle never derives an operation id (C6). The premise counts each judged
  step; a mark of another verb or with no lease is not judged, and a step whose commit the store refused reaches
  no rule.
- **`registration(correlation, start, after)`** (I3.b). `start` is the last snapshot taken before the slot's start
  mark, and `after` the snapshot after the call's own commit. The premise counts each `register_wait` whose own
  commit adds the wait, absent from `start`, while `start` held its pending completion: an event with the
  correlation id, `Pending`, unbound or bound to the wait's task. A wait that `after` holds `Open` there is a
  violation of I3.b. A completion bound to another task completes no wait of this task, so it holds no premise.

Each rule's unit tests pass one value and, for each clause id it reports, that value with one edit, which reports
exactly that clause.
