# Review changes to the tasks scenario's effect rows
Area: Simulation rig

This entry amends three entries of ticket 30: `30-the-host-and-run-steps-of-the-tasks-scenario.md`,
`30-the-task-plan-of-the-tasks-scenario.md` and
`30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md`. Where a statement below names a rule of
one of them, it replaces that rule; the rest of each entry stands. The review panel's first round on the
effect rows found each point, and each point names its reason.

**The slot's role order.** Each step of a slot draws, from the slot's workload stream, the order in which it
tries the pump, the host step and the run step: one draw below six, read as a Lehmer code over the list pump,
host, run and recorded under kind `0x0505`, a decision of its own kind, so a replay reads it. The step tries
the three in that order, does the first that acts and tries no further role once the slot is dead. One role of
the scenario, `roles::tasks::Slot`, holds the three and draws through the slot context, so the engine's loop
and every other scenario's schedule stay as they are. Each host and run step draws the order of its own
actions, as the host-and-run entry says. This is the ticket's sentence "each step draws, from the slot's
workload stream, the order in which it tries them", and it replaces the host-and-run entry's sentence on the
engine's list order. The draw samples the six orders at each step and promises no order to a single schedule;
the liveness phase, which steps each slot until it idles, brings a run to its end whatever was drawn. A test
of the scenario holds over the seeds 0 to 63 that each of the six orders is drawn, that every step tries its
roles in the order it drew, and that some slot's pump acts in two steps running while its host step was
enabled, which a rotation behind the role that acted last rules out.

**The kinds.** `0x0500` and `0x0501` hold the Lehmer code of the host's and the run step's action order;
`0x0502` (bind, task ordinal), `0x0503` (receipt, task ordinal times `MAX_ROWS` plus row), `0x0506` (cancel,
task ordinal), `0x0508` (the step's form), `0x0509` (dispatch, row) and `0x050a` (the repeated request, row)
are picks, whose value holds the candidate count in its high 32 bits and the chosen ordinal in its low 32
bits; `0x0504` holds 1 for `reconcile` and 0 for `record_receipt`. `0x0505` holds the Lehmer code of the
slot's role order. `0x0507` is unused in this part.

**The step's form.** The form of a row's step is a pick under `0x0508` among the forms whose attempt the
slot's memory does not hold on the current state: the intent carried inside the step (ordinal 0) and, where
the row has no operation, the intent requested ahead of the step (ordinal 1). The pick draws also where one
form stands, so the decision draws once whatever the stored state, as decision 10 of the specification asks;
where no form stands, the step is idle and draws nothing. A row whose intent is stored takes the inline form,
which names the stored intent. The form that the plan forces ahead of every step belongs to the wait rows'
part, which adds it with the plan's `ahead` field.

**An intent's bytes.** An intent's bytes are the 16 bytes of the building worker's id, then `t<task>r<row>`,
with the mark `a` once this slot's repeated request for the row answered `Ok`. A step by the worker that
stored the intent ahead carries the stored bytes, so the payload changes only by a repeated request, which
runs where the run enables `duplicate`, or by a successor, whose bytes differ by its worker's id.

**The repeats.** The request made again is offered for a row whose `request` attempt the memory does not hold,
and counts against its once-per-row-and-slot budget only on an `Ok` answer; the receipt recorded again after
`Confirmed` counts against its once-per-operation-and-slot budget the same way. A cut repeat stays eligible for
the refilled slot. Each reports `duplicate` where its call answered `Ok` and the store version of the operation
it names moved inside the call. A receipt recorded again on a `Confirmed` operation writes nothing on the
reference kernel. The host step reads the operation's store version ahead of the whole `record_receipt` call and
behind it, and reports `duplicate` where the call answered `Ok` and the two versions differ. The report's word
follows the version and not the call's own put: where a callback nested inside the call put the operation again,
the word is reported although `record_receipt` wrote nothing, and where no commit put the operation inside the
call, no word is reported.

**The error readings.** The role steps read `moved` from the store after a call for `IllegalTransition` alone:
the lease's task no longer `Running` for `request_effect` and `commit_step`, and the task `Done` or `Cancelled`
for `cancel_task`. `dispatch`, `record_receipt` and `reconcile` classify every error with `moved` false, since
the reference kernel answers none of them with `IllegalTransition` on an operation with a held write or a
stepped row; such an answer fails the case as an unclassified error.

**`row3.successor`.** It counts a request or a step answered `Ok` for a row whose stored operation's payload
holds a full worker id in its first 16 bytes and that id is another worker's. The fenced call's `Ok` shows
that the slot holds the task's lease, so the other worker requested before this lease was granted. The test
reads no time, so a takeover in the store millisecond of the predecessor's request counts.

**`goal_pair`.** It counts on a finish that acted where both planned goal-serving tasks are stored `Done` with
`Serves::Goal` in one compartment, each with its own operation at `mail`.

**The plan's sizes.** `TaskPlan::new` refuses, by one message in debug and release builds, a shape range that
is reversed or stands outside decision 11's sizes: two to three slots, one to four tasks with the goal pair, at
least one finding where the shape cancels, and one to three rows in a task. A task's row budget reserves one
row for this task and each later one, so no task is planned with no row.

**The graded file.** The sweep compares the digest and the witness counters with the oracle on and off at seed
15, cohort 7 with all five words and episode 1, in place of seed 0, which cohort 0 leaves without a fault; the
test also asserts that a word lands in that run of each case. The all-words case asserts a premise count
above zero for each predicate, end condition and call rule whose premise the effect rows hold (`i1_a`, `i1_b`,
`i2_a`, `i6_c`, `commit_step`, `end_intake`, `end_operations` and `end_work`) on every seed, and that the
wait functions (`i3_a`, `i3_c`, `i3_d` and `end_waits`) and `i6_h` were evaluated; `i6_h` judges an applied cancel,
which a seed can lack, since the host's planned cancel runs only while the task is neither `Done` nor
`Cancelled`. `i5_e` judges an intake probe. In the all-words case alone the scenario holds one slot behind the
plan's slots that probes the source's intake health with the `Probe` role of `roles::intake`, as the `burst`
scenario's probe slot does, and the case asserts a premise count above zero for `i5_e` on every seed; every
other case keeps the scenario without that slot. A probe is judged where no commit applied and the store's
time held inside the call. A probe that was not judged leaves its source a candidate, and the liveness phase
injects no fault, so each passing run of the case holds a judged probe. The registration rule judges a `register_wait`;
the wait rows of the ticket's second part make the call it judges.
The edited-value case binds the request event by its delivery, and asserts for each edit the failure header `failure: <clause>: `
and at least one violation line that names the clause, beside the rules it held. The file's `plan` module
checks decision 11's sizes by their literal values, the liveness bound of at most 600 port calls and the
agreement of the expected work with the plan's tasks over both shapes of the file, the refusal of a shape
outside the sizes, the absence of the repeats' counters in cohorts without `duplicate` and of the other
cohort's closing-verb counter, and the Lehmer decode; it replays seed 45 of `sim::i2::`, the seed whose
liveness phase once ended on a stored lease expiry, and seeds 10 and 15, which reach that state with the
slot's role order drawn. The sweep's list holds the rows of decision 12 named in
the effect-row entry and `step.named_stored`, a witness of this part beyond that table; rows 4 and 11 must
occur under `sim::i2::` and the rest in any case of the file.

**The plan's draws.** The task plan's draws reach the trace only through the decisions they shape. The engine's
`Scenario` holds a `decisions` field since the merge of the `burst` scenario's branch, and the `tasks` scenario
passes an empty list there. By the lead's answer to the request `30-role-draw-and-probe`, the plan records its
draws in that field with the wait rows of the ticket's second part, in ticket 164, so that the scenario's
digests move once.

**Row 11's report.** Under a kernel that leaves a `Dispatched` operation whose write is absent as it is, a
run of `sim::i2::` fails by name at the liveness bound, as decision 9 of the specification orders, and its
failure text states `end_operations(I2.m)` as the end conditions' finding, the function and clause that
decision 12 names for row 11, so the report follows decision 9.
