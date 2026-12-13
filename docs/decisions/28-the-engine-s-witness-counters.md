# The engine's witness counters
Area: Simulation rig

A witness is counted at the outcome, never at the injection: the engine counts what a grant, a mark or an
adapter's result shows, and a role step counts the rest through `SlotContext::count`, which the report folds in
at the run's end. The engine's counters stand in `engine::witness`:

| Counter | Counted where |
|---|---|
| `row1.stored` | a commit that applied and moved a source's stored cursor position to a position at or before the source's last push |
| `row1.acked` | an acknowledgement that applied and moved the source's acknowledged position |
| `row2` | the first applied commit of a `commit_step` whose puts hold a wait its mark names, or an operation where its mark names a destination; a mark alone shows what the step asked, the puts show what the commit carried |
| `row7` | an applied commit of an `intake` that puts events while the store holds no task |
| `row9` | a commit that leaves a task `Done` after a claim took it over from its first holder: the worker of the task's first applied claim crashed, and a different worker's claim applied over it, with the replaced holder read after the claim commit's nested step, just before the commit reaches its adapter; a takeover from a later holder counts nothing |
| `row10` | a commit answered `Fenced` inside a fenced verb whose lease's token was not the stored one at its start |
| `row11` | after episode 1 fired, a `deliver` of its operation by another worker, the crashed slot's refill among them |
| `row13.register_wait`, `row13.request_effect`, `row13.dispatch` | episode 2: the other slot's claim applied inside the holder's outer commit, and the holder's verb then meets a commit answered `Fenced` on the lease's task, with only commits answered `Conflict` on that task, each carrying the lease's fence, ahead of it and none that applied |
| `row14` | the first applied commit of a `cancel_task` |
| `episode3` | episode 3's refill with its clock move past the stored expiry |
| `fault.nested_commit` | another slot's commit that applied inside a running verb |
| `fault.applied_unavailable` | a commit under an apply-and-fail grant that applied |
| `fault.crash_after_commit` | a crash grant at a slot's first port call after its commit applied |
| `fault.failed_store_read`, `fault.failed_source_read`, `fault.failed_ack` | a fail-before grant on a store read, a source read and an acknowledgement |
| `fault.ack_again` | an acknowledgement that moves a source's position after an earlier one of that source was failed by a grant or cut by a crash grant |

Rows 11 and 13 name episodes 1 and 2 in their witnesses and count only where the episode took effect. Row 4,
which the host step counts at its outcome, stands for episode 4, so episodes 1, 2 and 4 have no counter of their
own. Row 13 follows the decision panel's ruling `c3-episode2-witness` and
`26-how-each-episode-meets-its-trigger.md`.
