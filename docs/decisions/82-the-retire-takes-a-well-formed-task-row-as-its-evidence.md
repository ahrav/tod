# The retire takes a well-formed task row as its evidence
Area: Worker loop

This adds one condition to the retire of `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md`, which
goes on where the event's task is stored `Cancelled`: the task's row must also pass `Task::is_well_formed`, so its
lease holder and its lease expiry are both set or both empty. The decision panel did not confirm the decline of review
finding C60 of round 1 on pull request 151, and the lead took the change.

The retire writes a durable `Handled` mark on an event that no step continued, and the cancelled task's row is its one
ground. "What decode checks across fields" leaves the pair rule of a task's lease fields to the kernel, so a row that
breaks it decodes as stored. The retire now treats such a row as no evidence: the plan ends with nothing retired, the
event stays `Pending` at its version and the task's row stays as stored. A cancelled row that holds both lease fields,
as a cancel of a leased task leaves it, or neither, retires as before.

What this leaves: the check reads the lease pair alone. A row that is stored `Cancelled` in the right shape is taken
as it stands, whoever wrote it. No kernel verb writes one lease field alone and none repairs such a row, so an event
of that task stays pending, and in its source's pending count, until the row is put right.

The case `a_cancelled_task_row_with_half_a_lease_retires_no_event` of `crates/tod-kernel/tests/worker_inbox.rs` stores
a cancelled task's row with its holder alone and with its expiry alone: the take-in retires nothing and the event's
row is equal across it. With both fields set the next take-in retires the event.
