# Second review changes to the tasks scenario's effect rows
Area: Simulation rig

This entry amends `30-review-changes-to-the-tasks-scenario-s-effect-rows.md` and, through it, the three entries
of ticket 30 that it names. Where a statement below names a rule of one of them, it replaces that rule; the
rest stands. The review panel's second round on the effect rows found each point.

**Starvation.** Each step of a slot draws the order of its three roles, as the paragraph "The slot's role
order" of the first review entry states; this paragraph's first sentence is corrected in place to that draw.
Each host and run step draws the order of its own actions, which varies the order inside one role. This
replaces the host-and-run entry's sentence that a fixed action order would let the pump or the host starve the
run step.

**The way into the scenario.** `scenarios::tasks::scenario` is private, so `TaskPlan::new` inside `run_shape`
is the one way to build the `tasks` scenario, and every plan of it holds decision 11's sizes and expected work
that agrees with its tasks. The engine's `Scenario` stays open for engine fixtures built by hand.

**The plan's refusals.** The refusal names the field and both ranges, as `shape.slots 3..=2 outside 2..=3`.
`TaskPlan::new` refuses a range of `shape.slots` or `shape.tasks` alone; a task's row count is one draw below
three plus one, capped by the row budget and the two effect rows, and no shape field sets it.

**An intent's bytes.** The run step reads the stored operation's payload through the host handle. A step whose
worker built the stored payload restates it byte for byte. A repeated request sends this worker's encoding of
the row (`t<task>r<row>` behind the worker's id) that differs from the stored payload, with the mark `a` or
without it. Every other request sends the encoding without the mark. The slot's set of repeated rows is the
repeat budget alone, spent on an `Ok` answer.

**The duplicate word of a repeated request.** It lands where the payload hash of the row's operation after an
`Ok` answer differs from the hash before the call. While the slot's fenced call answers `Ok`, no other slot's
commit replaces that payload, so a nested receipt that confirms the same operation lands no word. The receipt
recorded again keeps the version rule of the first review entry: it reports `duplicate` where the operation's
store version differs on the two sides of the whole `record_receipt` call, also where a callback nested inside
the call put the operation again and the call's own commit wrote nothing.

**`row3.successor`.** It counts where the stored payload is another worker's encoding of this task and row:
the same bytes behind the worker's id as one of this worker's two encodings, and a different id. A payload of
another row, a short or unrelated blob and this worker's own payload count nothing.

**The error readings.** `request_effect` and `commit_step` read `IllegalTransition` as a move where the task is
stored and other than `Running`; an absent task reads as not moved, as the claim's reading has it. `cancel_task`
reads it as a move where the task stands `Done`; the reference kernel answers a cancel of a `Cancelled` task
with `Ok`, so an `IllegalTransition` there fails the case.

**The kinds' values.** An order kind's value is the Lehmer code: the first place takes the action at
`code % count` of the list, the code is divided by `count`, and each later place does the same over the
actions left, so `lehmer(1, 3)` is `[1, 0, 2]`. The host's list is bind, the receipt call, cancel; the run
step's is claim, the row's step, dispatch, finish, the repeated request. `0x0504` records the verb the receipt
call runs: its draw decides the verb for a late receipt, and the closing and repeated forms fix it.

**The sweep's list.** This part's sweep requires eighteen witnesses: `row2`, `row3.again`, `row3.successor`,
`row9`, `row10`, `row14`, `episode3`, `goal_pair`, the engine's five fault counters (`fault.nested_commit`,
`fault.applied_unavailable`, `fault.crash_after_commit`, `fault.failed_store_read`, `fault.failed_ack`),
`fault.receipt_again` and `step.named_stored` in any case of the file, and `row4.record_receipt`,
`row4.reconcile` and `row11` in a case under `sim::i2::`. `step.named_stored` is a witness of this part beyond
decision 12's table, and the unrestricted `row14` here leaves the wait rows' `sim::i6::` obligations as they
stand. At the oracle seed the sweep also requires the `end_work` premise of the `sim::i2::` case with the oracle
on, and the test requires an engine fault counter inside a verb in that run of each case.

**The graded checks.** The edited-value case parses each violation row's function and clause, and requires every
row to name the edit's pair of the two. The rows differ from one another: one row for each edit and two for the
`end_intake` edit, whose fixture misses a delivery and a source position. Any other line of the failure text
that starts with white space fails the edit, apart from a decision line. The plan test checks the literal limit
of two effect rows a task and the names `mail` and `tracker`, the accepted edges of the sizes (a goal pair with
no finding, and four findings that reach eight rows), and draws the all-words plans under that case's own name.
