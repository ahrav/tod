# The end conditions, and how a row and a task are found
Area: Invariant tests

The end conditions take the final snapshot and the plan's `ExpectedWork`: for each planned task its rows in
order and whether the plan cancels it, and for each row the delivery id of its own arrival and its kind, a wait
row with its correlation id or an effect row with its destination. `end_work` and `end_operations` read the
expected work; `end_intake` and `end_waits` read the snapshot alone.

A row's event is the stored event with the row's delivery id that carries no correlation id: a completion is no
row's event, also in place of the first row's arrival. A planned task's stored task is the task that its first
row's event is bound to, for every task, since a task that serves the goal has no finding to match on; a planned
task with no such task counts as not `Done`, and so does a later plan entry whose first row's event is bound to
a task that an earlier entry already matched, so one stored task and its writes stand for one plan entry. A
row's operations are the stored operations of that task at the row's destination, and its operation is the
first of them in key order; the effect rows of one planned task name distinct destinations, a rule of the plan,
while the kernel may store operations of two effect kinds at one task and destination. A row's wait is the
stored wait under the row's correlation id. A wait row is closed when its event is `Handled` and bound to the
task and its wait is stored, belongs to the task and is not `Open`; an effect row is closed when its event is
`Handled` and bound to the task and its operation is `Confirmed`.

| End condition | Checks, each under one clause id | Premise counted |
|---|---|---|
| `end_intake` | I1.e: each distinct pushed delivery id has a stored event; the stored and the acknowledged length each cover every push | each distinct pushed delivery id |
| `end_operations` | I2.i: each held write names a stored operation at the destination that holds it, `Confirmed` with that write's receipt, every held write included. I2.e: a `Confirmed` operation has its write held. I2.m: no operation of a task whose stored state is neither `Cancelled` nor blocked is `Intended` or `Dispatched`, and an `Unknown` operation with no write held has its id in its destination's `sends` | each stored operation |
| `end_waits` | No wait is `Open`, and a `Completed` wait has a `Handled` event with its correlation id bound to the wait's task; it has no clause and reports its own name | each stored wait |
| `end_work` | I6.i: each planned task is `Done`, or `Cancelled` where the plan cancels it, or blocked. I6.g: each row of a `Done` task is closed. I2.c: no row of any planned task has two operations | each planned task |

A write is matched to an operation by the operation's stored id, at the operation's own destination. Blocked
means that the task is neither `Done` nor `Cancelled` and one row's operation is `Unknown` with no write held. A
blocked task need not close its other rows under I6.g, while I2.c still judges each of its effect rows. Each
blocked task counts once as `blocked_task`, also where the plan cancels it and it has yet to reach `Cancelled`.
A task that the plan cancels and that ends `Cancelled` with one row's operation `Unknown` and no write held
also counts once as `blocked_task`, in a count beside the cancel that passes I6.i, as the lead ruled on round
1's C12; its other rows are judged as any cancelled task's.
The ticket says "not `Done`"; the specification
says "left unfinished", and a `Cancelled` task is finished, so a task that the plan does not cancel and that
ends `Cancelled` fails I6.i whatever its operations hold. Only a planned cancel stores `Cancelled`, so a correct
kernel meets the stricter reading. Where the specification names two ids for one check, one is reported: I1.e for a
pushed id with no event, I2.c for two operations of one task at one destination.

Four states are accepted and counted by name. Decision 9 of the simulation rig's specification (#17) names
three, because the contract has no rule for them yet, and the fourth, `operation_of_blocked_task` (by
`end_operations`, one count for each exempted operation), comes from the lead's answer below:
`lost_completion_pending` (by `end_waits`: a `Pending` event whose correlated wait is stored and settled, unbound
or bound to the wait's task; a `Completed` wait counts as settled only beside a `Handled` completion bound to
the wait's task, which the kernel stores in the commit that completes the wait; the final snapshot shows that
such a completion exists, and says nothing on which event won), `pending_event_of_stopped_task` (by `end_work`: a
`Pending` event bound to a task that is `Cancelled` or blocked) and `blocked_task` (by `end_work`: a blocked
task, or a planned cancel behind an `Unknown` operation with no write held).

I2.m and the other rows of a blocked task (the lead's answer to request `24-blocked-task-i2m`): for a blocked
task "nothing is asserted on that task's other rows", and that sentence governs I2.m too, so an `Intended` or
`Dispatched` operation on a planned effect row of a blocked task is no failure of I2.m. `end_operations` takes
the expected work and reads the blocked tasks as `end_work` classifies them, through the same plan-entry match
and the same rows: the exempt operations are those of a blocked planned task at the destination of one of its
effect rows. Each operation exempted this way counts as the accepted state `operation_of_blocked_task`, so a
run in which the exemption carried many rows shows it. An `Intended` or `Dispatched` operation of a task that no
plan entry matches, of a task that holds no unanswered `Unknown` operation on a planned row, or at a destination
that none of its rows names, fails I2.m unless the task is stored as `Cancelled`.
