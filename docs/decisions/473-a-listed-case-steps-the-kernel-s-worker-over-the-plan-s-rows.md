# A listed case steps the kernel's worker over the plan's rows, and its passes raise the liveness bound
Area: Simulation rig

The rig's thirteenth case, `sim::i6::a_worker_runs_the_plan_s_rows`, steps `tod_kernel::Worker`, the loop that a
deployed service runs, over a slot's wrapped ports. The plan's slots give up their pump, bind, settle and run steps,
and the worker alone takes in, binds, settles, claims and runs the plan's rows. Before it no listed case called
`Worker::pass`, so the seed run judged no change of `crates/tod-kernel/src/worker/mod.rs` and `inbox.rs`. The entry
also narrows the owner-bound arm of `roles::settled`. No line of the kernel, the core or a store changes, and the
entry adds no record to the catalog of issue 17.

**The mark.** `ports::PassMark` is `Start` or `End { started, slack }`, and `Engine::pass(slot, mark)` has an empty
default body. `SlotContext::marked` sends the start mark, runs a closure that answers a `WorkerPass` and sends the
end mark, with `started` for a pass of kind `Started` and `slack` for `Idle` or `Quiet`; `SlotContext::pass` is
`marked` around one call of `Worker::pass`. A pass starts no verb's mark. Between its marks the engine grants or
faults each port call by the fault plan and judges each applied commit by the state clauses, the step clauses and
`woke`, under no verb's call rule, as it does for any slot with no verb in flight. Two things are new for such a
commit. The fence: it is judged with the task and the token of its own first fence guard, `Call.fences`, so `i6_c`
counts a premise. The start: for each task it puts, where exactly one event among the stored rows of its put keys is
bound to that task and `paths.starts` holds none for it, that event becomes the task's start. A `Bind` mark alone
filled `paths.starts` before, and the worker's take-in binds under no mark.

**The role.** `TaskPlan` gains `worker`, false from `TaskPlan::new`. Under it `Slot::step_noting` answers `Idle` in the
place of the pump and of the run step, behind its drawn order, and `Host::bind` and `waits::settle` answer `Idle`; the
host keeps its receipts and the planned cancel. `roles::worker::Stepper` steps one worker, made over a clone of the
slot's wrapped `Ports` with the plan's one source, a cap of `u32::MAX` turns, a deadline of 2^40 ms and `PAGE`, 4. One
worker a case: an idle pass commits the source's cursor, so two would wake each other. The slot's context holds the
worker for one fill, so a refill, a panic inside a pass and the end of the run each drop it with its wrapped ports and
its runner. `SlotContext::hire` takes the in-memory runner, the source and the run's limits and makes the worker
itself, so a hired worker stands over the wrapped ports and the engine's page is the worker's page. After a panic the
drop runs during the unwind or behind the engine's one catch, so the destructors of the runner's factory and of its
peers must not panic; the paragraph on the changed sentences gives the reason. Its runner is the in-memory runner with
a scripted peer for each run. At each move the peer reads a snapshot, exits where the run's task is none of the plan's,
and else asks the first that applies, rows in plan order:

- a continuing step that handles the event of the first unhandled row, where it is bound to the task and `Pending`,
  with the row's wait or its intent;
- a request for the effect of a row whose operation stands `Intended` or `Dispatched`;
- a park, where an `Open` wait of the task stands;
- a finish, where every row is handled and every effect row's operation is `Confirmed`;
- else an exit.

A refilled slot gets a new worker, and the role then tells the engine the worker's source and page through
`Engine::scans`. The peer and the plan's run step choose their row by `roles::tasks::next_row`. It stops at the first
row whose event this task has not handled, and reads no row behind it. It answers `Ready` where that row's one event is
bound to the task and `Pending`, `Blocked` where it is not, and `AllHandled` where every row is handled. The role draws
nothing: the peer and the rest walk the plan by ordinal and read counts, so no choice reads a minted id or a scan's
order. It counts each pass by its kind, `pass.idle`, `pass.claimed`, `pass.started`, `pass.quiet`, `pass.relayed` and
`pass.ended`.

**The case.** `scenarios::waits::I6_WORKER` is evidence for invariant 6 and stands behind the three landed cases of
`sim::i6::`. Its run draws the plan of `I6_CRASH_SHAPE`, mixed rows on two slots with drawn crashes and episode 3, sets
`worker`, builds the `tasks` scenario of that plan and adds one slot that holds a `Stepper` alone. The table `WITNESSES`
of `tests/tasks.rs` asks `pass.idle`, `pass.claimed`, `pass.started`, `pass.relayed`, `pass.ended` and `pass.swept` at a
dev seed of the case, and the same test asks each case of `sim::i6::` for a premise of `i6_c`, which the fence gives
here. A pass in which the slot dies counts its kind and no `pass.swept`. `pass.swept` also counts the step behind a
run's end that moved no part of the stamp, so it needs no fault. The test
`the_listed_case_leaves_the_pump_the_bind_the_settlement_and_the_run_to_its_worker` reads the trace of the case at the
seeds 0 to 7 and finds the drawn order of a plan's slot and no decision of a pump, a bind, a settlement or a run step.

Episode 3 fires in no run of this case. Its crash needs a port call under a verb's mark with a lease, a pass sends no
verb's mark, and the plan's slots make no leased call under `worker`. The fault plan still selects it at seeds 41 to 47
of each 64. It then keeps one crash of its budget back and draws a crash only while all three slots live.

**The rest.** The kernel's worker polls without end, so the role rests. It makes no pass where the stamp is the one at
which it last rested, and none where every planned task is stored, at least one is neither `Done` nor `Cancelled`, each
such task reads `RowState::Passed` and `World::needs_pump` is false. The kernel grants a passed task again by design,
so that rest ends the case for it. Behind a pass that was slack or moved no part of the stamp the role rests at the
stamp behind the pass. Where it would rest so and its worker's next pass seeks, it steps on instead for
`World::sweeps(source, PAGE)` such passes in a row, counts each as `pass.swept`, and rests behind the next. The role
infers from the kinds of the passes whether the next one seeks, and reads no phase of the worker: a new worker seeks, a
pass of kind `Idle` or `Ended` sets the reading, `Claimed`, `Started` and `Relayed` clear it, and `Quiet` keeps the
earlier one. A fault can cut a pass short beside work that the pass would have found, and two sweeps give the worker
each page twice. `World::sweeps` is 0 where a seeking pass has no listed work: the source needs no pump, no `Open` wait
is due, and no `Pending` event of the source has neither task nor correlation id or names an `Open` wait. Else it is
twice `ceil(pending / page) + floor(due / page) + 1`, over the source's `Pending` events and the due `Open` waits. It
restates what a seeking pass takes, a page of pending events and a page of due waits, so a kernel ticket that changes
that changes it too. The figure is a count of slack passes and no exact need: it adds the pages of two walks, and one
pass takes a page of each.

**The terms.** The planned terms of the liveness bound count the verbs of the planned rows, and a worker that polls
makes calls that no row explains. The engine keeps a credit of port calls for each phase. `liveness::PER_SEEK`, 16, is
added at the grant of the first intake `Read` of a pass, whatever the grant, where the hold counts that read.
`liveness::PER_WAKE`, 26, is added at an end mark with `started`. The liveness bound gains its phase's credit, and the
run's cap is 1,200 plus the credits of both phases. The credit of a phase stops at `liveness::PASS_CREDIT`, 1,200, so
the liveness bound and the cap stay finite whatever the passes report, and the cap is at most 3,600. The ceiling is a
margin by sampling and no figure derived from the code: it is the run's own cap, and the largest credit of one phase
over the control is 750, at a page of 1, and 516 at the case's page. No phase of the control reaches it. A correct run
that passed it could fail, and its failure text would name the ceiling. Both terms were read on the kernel at
`c9a37e36`, whose worker is that of the default branch at `e50ddda5`:

- 16 is a seeking pass with nothing to take: the pass's clock read, 1; the empty chunk's cursor read, source read, two
  clock reads, commit and acknowledgement, 6; the pending summary and page, 2; the due page with its clock read, 2;
  the open-call walk's clock read, scope row and page, 3; and the claimable page with its clock read, 2.
- 26 is a pass that starts a run: its clock read and the 25 calls of the worker's preparation of the run.

The test `a_seeking_round_and_a_run_s_start_make_the_port_calls_of_the_liveness_terms` counts both. A kernel ticket
that moves a pass's port calls moves them in its own closed list.

**The hold.** At one pair an idle slot gains the credit of each of its sweeps and of one pass more, the one that sets
the rest: 16 where `World::sweeps` is 0 and 80 where it is 4. For a slot that marks passes the engine counts the run's
changes that are the slot's own: an applied commit, an applied acknowledgement or a delivery of its port call between
pass marks, and its role step that acted. The count outside is the run's count of changes less those, and the pair is
that count and the phase. An end mark with `slack` counts toward the rest at its pair, and past the sweeps it rests the
slot there. An end mark without `slack` lifts the rest. A pass's first intake read counts where the slot is not rested
at the start mark's pair, and no further read of the same pass counts. The engine's `Passing` holds this for each slot:
`Outside` its pass marks; `Due` inside a pass whose first intake read still earns credit; and `Spent` inside a pass
whose reads earn none, since the first one came or since the slot was rested at the start mark. `Due` and `Spent` both
stand inside the pass for the fence, the start and the count of the slot's own changes.

An empty chunk makes 6 port calls and holds one read, which would earn 16. A kernel that repeats it inside one pass
would so move its bound faster than it spends calls, until the ceiling stops the credit. The planted kernel that shows
it goes on with a source's chunks while a chunk was consumed or room is left, `consumed > 0 || self.left > 0` in
`Taking::take`. It fails six of the seeds 0 to 24 of the case: 2, 10, 11, 13, 15 and 23. Its 25 seeds were run on the
code of the second review round's commit under three rules. Under the rule as it stands each of the six ends as
`liveness-bound`, at a bound of 358 to 512 or a cap of 1,290 to 1,444. Where each further read counts and the ceiling
stands, each ends so too, at a bound of 1,542 to 1,670 or a cap of 2,400. Where each further read counts and no ceiling
stands, none of the six ends within 5 s.

Two spins pass the hold, and the ceiling of the credit ends both. Two slots that pass an idle worker lift each other's
rest, since each idle pass commits the cursor, which is a change outside the other slot. A slot whose passes end without
`slack` has its rest lifted at each end mark. `two_slots_that_each_pass_an_idle_worker_end_at_the_liveness_bound` and
`a_slot_whose_every_pass_is_cheap_and_not_slack_ends_at_the_liveness_bound` hold them at seeds 0 to 7. The ceiling
bounds port calls and steps that return; a loop that makes no port call stands outside it.

The engine and the role each keep a `ports::Slack`, and `Slack::then` advances both. A correct kernel loses credit
where the engine rests a slot that the role still sweeps, so a change of either count needs the control. The engine
keys its count by the pair and counts each slack pass. The role keys its count by the stamp, counts a pass that moved
no part of the stamp too, and rests at once where its worker's next pass does not seek. At an end mark with `slack` the
engine reads `World::sweeps` anew for the source and the page that `Engine::scans` told it, 0 where none was told, and
counts the slot's slack passes in a row at one pair. A slot that is not rested stays so while that count is at most the
sweeps, and past them it rests. A rested slot stays rested at its pair. The test
`a_swept_pass_s_seeking_round_counts_until_two_sweeps_are_spent` reads the credit behind eight slack passes beside one
stored event at a page of 1: 16, 32, 48, 64 and then 80 four times. The test
`a_slot_that_passes_an_idle_worker_at_every_step_ends_at_the_liveness_bound` steps an idle worker without a rest, at
most 256 passes, and each of the seeds 0 to 7 ends at the bound ahead of that count, with 16 calls of credit in it. The
test `no_pass_of_the_stepper_starts_while_the_engine_holds_its_slot_at_rest` steps the role under the engine at the
seeds 0 to 31 of the case, where a pass is swept, and finds no such start.

Where a pass was credited, the failure text of the liveness bound names the credit as its last term: behind the planned
figure and the intake cost in a run that plans a task and holds an intake cost, and else behind the rest of the bound.
The text calls that rest planned where it is the planned figure, and else names it as the intake cost with one call of
headroom. The cap's text gives the raised cap. Both keep their bytes where no pass was credited. Where a phase's credit
would have passed the ceiling, a clause behind the figures says that the pass credit of that phase stopped at its
ceiling of 1,200 port calls. The liveness bound's text says so for its own phase, and the cap's for each phase. A credit
of exactly 1,200 adds no clause. The clause states what the engine withheld. It does not decide between a spin and a
correct run that outgrew the ceiling, so such a failure needs a reading of its run.

**The owner-bound arm of `settled`.** The kernel denies an admitted send to the owner only where
`tod_core::message::read` of the payload does not give the task's id and scope. The arm reads the live store: behind a
`Denied(Publish)` of an owner-bound operation it reads the payload from the unwrapped host's blob store by the stored
row's compartment and payload hash, and the row of the operation's task. It leaves the denial unjudged only where both
stand and the header does not give that task's id and scope. Every other denial goes to the check against
`Found::Denied`. Six controls hold the arm: the landed one, whose payload holds no header that reads;
`a_send_to_the_owner_under_another_task_s_header_is_left_unjudged` and its twin of another scope;
`a_wrong_denial_of_a_matching_send_to_the_owner_fails`;
`a_wrong_denial_of_a_send_to_the_owner_whose_payload_or_task_is_absent_fails`; and
`a_wrong_denial_of_a_send_whose_operation_the_store_does_not_hold_fails`.

**The rule on predicates.** A predicate that `Run::judge` runs in the scope that stores the snapshot stands under the
engine's core lock and reads the snapshot alone; one that calls a method of the engine that takes the lock fails at
its first run. This entry adds none there. The fence comes from the commit's own call, the start reads the world's
stored rows ahead of the lock, the end mark reads the world with the lock released, and `settled` reads the store and
the blob in the role.

**The control.** The unchanged kernel is the control of every rule here. With the oracle on it passes the case at each
of the seeds 0 to 65,535, and at each of the seeds 0 to 9,215 at pages of 1, 2, 4 and 8. The figures of this paragraph
were read on the code of the commit that brings the ceiling of the credit, the first review round's, and read again on
the second round's, where each report line equals the first reading's. They are a sample of the walked seeds. The
largest count of port calls of one run is 1,267, at seed 2,019, against that run's cap of 1,898, and three of the
65,536 runs pass 1,200; at a page of 1 it is 1,332 at seed 807, against 2,042. The liveness bound stands closer than
the cap. At each check of the liveness phase the bound less the phase's calls and its acted steps without a call is at
least 30, at seed 11,202, and at least 35, 32 and 32 at pages of 1, 2 and 8. The largest credit of one phase is 516 at
the case's page and 750 at a page of 1. No pass of any of these runs starts while the engine holds its slot at rest.
The case adds no line to `sim/seeds.txt`: each of three planted changes of the worker's two files, one a call or a
condition, fails the case at a seed of 0 to 3.

**The sentences this entry changes.** Each file named here keeps its bytes. In
`465-a-settlement-wakes-its-wait-s-task-a-finish-stands-on-a-stat.md`, under "The roles' checks", "The oracle switch"
and "Limits":

> `settled` judges no `Denied(Publish)` where the stored operation's destination is owner-bound
> (`tod_core::message::is_owner_bound`): the kernel also denies a send there where the payload's header names another
> task or scope, and `found` reads no payload.

> With the oracle on, a `Denied(Publish)` where a watch stands and gives another answer than `Denied` is an
> unclassified error; a denial that matches its watch, a denial where no watch stands and a denial of an owner-bound
> send stay refusals.

> The owner-bound arm leaves a denied send to the owner unjudged.

Each now holds only for a denial whose payload's header does not give the task's id and scope. `found` still reads no
payload. Under "What waits" of the same entry:

> A role that steps one worker of the kernel over its slot's gated ports waits for a later ticket of the round.

> A clause on a timeout stored beside an unread answer waits for the decision panel's words, asked on a built clause
> and its rows with the worker role's ticket.

The role has landed here. The clause now waits with the rig's rule on a due wait. The entry of issue 467 holds both
sentences too, and they change there in the same way. Under "Doc comments the comment check refused":

> The doc comment of `Run::judge` and the module doc of `engine.rs` keep their base wording, which says the engine
> releases its lock before a predicate; the paragraph "The windows judged under the lock" states the exception, and
> the start mark's `found` stands under the lock as well.

The module doc now names a role step, an adapter call and `World::snapshot` as what the engine releases its lock for.
`426-a-size-refusal-of-a-bind-a-mark-and-a-finish-is-a-refusal-on.md` still holds the sentence that decision 465
replaced:

> By the lead's ruling on finding C13 of round 1 on pull request 435, the judge takes the open windows out of the
> engine's core in one lock scope, tests their grounds against the snapshot with the lock released, and puts them
> back in a second scope, so the engine holds no lock across a predicate.

In the entries of issue 28 on the bound the cap of 1,200 and the terms of the bound hold for a run that marks no pass. A run that
marks passes adds the credit of its phase to the bound and the credits of both phases to the cap. In
`28-a-run-that-plans-a-task-adds-its-intake-cost-to-the-liveness.md`:

> In a run that plans a task the engine checks the planned figure plus the intake cost: eight calls for each arrival
> that stands unacknowledged when the faults stop and for each arrival the engine pushes later, six for each time a
> source starts with or returns to a nonempty backlog, and the six of one empty chunk for a caught-up source whose
> cursor holds a stored read failure at the stop.

> A taskless run keeps the greater of its planned figure and the intake cost plus one.

> The detail names the two terms where the run plans a task and the intake cost is above zero, and keeps its earlier
> text elsewhere.

> The run's cap of 1,200 port calls still holds every run.

In `28-the-two-phases-their-loop-and-the-four-constants-of-the-live.md`:

> The bound the engine checks holds the intake cost that `28-what-counts-as-liveness-progress.md` gives: for a
> taskless run it is the greater of `liveness::bound` and the intake cost plus one, and for a run that plans a task it
> is their sum (`28-a-run-that-plans-a-task-adds-its-intake-cost-to-the-liveness.md`).

> Decision 14's time budget, `liveness::RUN_BOUND`, 1,200 port calls across both phases, holds every run, by the
> lead's ruling on the engine's and the liveness draft's review rounds: a verb that keeps calling a port inside one
> step reaches no phase bound between steps.

> The 1,200th call reaches its adapter, and a call made once the count stands at 1,200 is answered with a crash, the
> suspended call behind a nested step or claim among them.

> A taskless run's bound is the greater of the planned bound and its intake cost plus one, and the bound of a run that
> plans a task is their sum (`28-what-counts-as-liveness-progress.md` gives the intake cost and the cap's check
> points).

In `28-what-counts-as-liveness-progress.md`:

> For a taskless run the engine takes the greater of the planned bound and this intake cost plus one: reaching the
> bound exactly stops the run.

> For a run that plans a task it takes the planned bound plus this intake cost, since that run's planned bound budgets
> for its tasks' verbs and holds no call of the pump
> (`28-a-run-that-plans-a-task-adds-its-intake-cost-to-the-liveness.md`).

> A fault-phase step whose last call is the run's 1,200th ends the run with `liveness-bound` there, whatever the step
> returns, an error among them: no arrival is pushed, the phase does not change and no liveness role runs behind it.

> Where a nested step or claim makes the run's 1,200th call, the suspended call that ordered it is answered with a
> crash, so it reaches no adapter, and a failure recorded inside the nested frame, by the oracle or by a role, stays the
> run's failure (C5 of the liveness draft's second delta round).

In `28-the-fault-phase-ends-at-its-bound-or-when-every-slot-idles.md`:

> The bound is checked between steps and at every port call: a call of the fault phase made once the bound is reached,
> by the step in flight or a step nested in it, takes the plain answer (`Grant::Proceed`, no clock move, no nested step)
> and draws nothing from the plan, while the run's count of port calls across both phases stands below the run's cap,
> `liveness::RUN_BOUND`, 1,200, and the run has not failed.

> Such calls count in the phase's calls, so the report's count of the phase's port calls may pass 600 by what the step
> in flight made, up to the cap: the call that brings the run's count to 1,200 reaches its adapter, and a call made once
> the count stands there, the suspended call behind a nested step or claim among them, is answered with a crash, and the
> run fails with `liveness-bound` (`28-the-two-phases-their-loop-and-the-four-constants-of-the-live.md`, under the run's
> cap).

`28-the-engine-preserves-role-evidence-across-a-panic.md` says what the engine leaks behind a panic:

> If any callback or its destructor panics, the engine releases the contexts, kernels and wrapper references it owns,
> and deliberately leaks any scenario callbacks whose destructors have not started.

> Running another user destructor after the catch could lose the first report; running it during unwinding could abort
> the process.

A hired worker narrows the first sentence. The slot's context owns it, so behind a panic the engine drops it with its
runner, the runner's factory and each peer that the runner holds, where it leaked all of them while the role held the
worker. The drop runs during the unwind where the panic leaves `SlotContext::pass` or the step of the same slot, and
else in `Run::finish`, which runs behind the engine's one catch. The reason in the second sentence still holds there:
`Worker::drop` catches a panic of the worker's own stop and of nothing else, so a factory's capture or a peer whose
destructor panics would abort the process or lose the first report. A role that hires a worker therefore gives its
runner a factory and peers whose destructors do not panic. `SlotContext::hire` takes `InMemoryRunner` and no other
runner. The factory of `Stepper` and its peers own references to the world and to the plan and a task id, and the
engine's tests hire a runner with no factory. Every other scenario callback still leaks, with what it owns.
`a_panic_frees_the_run_and_the_world_of_a_stepper_s_worker` sees the run and its world freed behind four panics: beside
a pass and inside one, each with a run held and with none.

The probe stage measured the condition on the code of the second review round's commit, in a scratch test that hires
a runner whose factory holds a capture that panics on drop, as the engine's test of an idle pass hires its runner.
Where a panic leaves a pass of that worker, the capture's destructor runs during the unwind, the test process ends by
an abort, and the run reports nothing. Where a panic leaves the step of another slot behind the hire, the engine
catches it and records it, the drop in `Run::finish` then panics outside the catch, and the call of the engine ends by
the destructor's panic in the place of the first report. No test of the repository holds either row, since the first
ends its process.

The fence and the start of a pass's commit reach three more entries, whose sentences name a verb in flight. In
`28-the-oracle-after-each-change.md`:

> A `Point::Change` runs the three state functions on the new snapshot (`check_state`, so `i1_b` runs after every
> acknowledgement); where a stored record or its version differs from the snapshot before, the step functions
> (`check_step`: `i3_c`, `i3_d`, `i6_h` and `i2_a`, so the operation id rule of ticket 24 holds between every two states
> the rig checks) and, where the calling slot's own verb in flight is fenced, `i6_c` with that verb's lease.

In `24-the-oracle-s-predicates-and-end-conditions.md`:

> The caller decides which differences belong to a fenced verb; the function judges the one it is given.

`i6_c` now also judges a commit between pass marks that carries a fence guard. In
`194-the-oracle-judges-invariant-11-by-the-rule-fact-paths.md`:

> At each applied commit under a `bind` mark, each task key among the commit's puts is mapped to the event the mark
> names; a key already mapped keeps its event.

> Outside a judgment the engine makes one key read through the observer's handle at the end mark of a `dispatch` whose
> own commit marked its operation.

A pass's commit now maps its task as well, and for it the engine reads each event among the commit's put keys.

**Limits.** The figures of this paragraph come from an independent measurement of the same rules on the default branch
at `e50ddda5`.

- The seeking term is the count of a round beside no kept task, no listed pending event and no listed wait. The slack
  of the planned terms carries the rest: 427 of 2,121 idle passes made more calls, up to 27, and no line failed for it.
- No line fails where a held run takes nothing in: a kernel of before issue 276, which took nothing in beside a held
  run, passed every line.
- No later round of a seeking pass took an arrival in 36,864 runs of the role's cases. One takes where the first chunk
  left the source's slot open, the first round's claim found no task and a further arrival stands in the source.
- The case sees neither the open-call walk, since the plan holds no tool call, nor the due page's choice.
- One claimant steps, so the worker's filter of its kept list has no holder in the rig.
- The owner-bound arm reads the live store's row. Where a commit replaces an `Intended` operation's payload inside a
  dispatch, that is not the row the kernel read. The arm reads no state of the operation, so a wrong
  denial of a settled operation whose header does not match is left unjudged too. No listed case sends to the owner.
- No line of the control fails a build that counts a passing slot's acted role step as a change outside it. The test of
  the idle spin alone fails it: under such a build the slot gains credit at every step, up to the ceiling.
- The case's premise of `i6_c` shows that a fenced commit applied, and no more. The store applies a guard only where its
  token is the stored one, so the token comparison repeats a check that passed, and the plan cancels no task, which the
  other arm needs. A pass's commit that carries no fence guard is not given to `i6_c`, so `i6_c` judges no commit whose
  guard a worker dropped. The landed cases judge a verb's commit by the caller's own lease.
- The start of a task that a pass maps first is the one event among the pass's own put keys that is bound to the task,
  and a mapped task keeps its event. So I11.W7 checks the task's entries against the event that the worker's own commit
  bound, and passes a worker that bound the wrong event and traced its entries to that event. It still fails an entry
  that walks to another event, a binding that a later commit moves and a commit that gives the task no single event. The
  landed cases take the start from the event that the role's `bind` mark names.
- A pass sends no verb's mark, so what the engine reads from a mark is silent for the worker's passes. A `Racing`
  completion waits here until its wait is stored, as a `Late` one does, so none arrives while the worker registers the
  wait. The witnesses that read a grant, a takeover, a park or a step from a verb's commit count none of the worker's,
  though the worker claims, parks and steps. Its take-in reports no completion order, no repeated acknowledgement and
  no failed store read of an intake. The engine still counts the advances of the cursor and of the acknowledgement, and
  each failed store read under its general counter. The host's own verbs send their marks, and other faults and nested
  changes still report their words.
- An attempt that a pass leaves `Dispatched` does not join `Paths::open`: the engine adds an operation at the end mark
  of a `dispatch` alone. A later confirmation of such an operation that lacks the failed entry of I11.W6 passes here. An
  operation that reads `Failed` or `Unknown` is still judged.
- The role drops the reply to a run's request, a turn's refusal, the cause of a run's end and `WorkerPass.renewed`, and
  the peer chooses its next request from the stored rows. A wrong one of these fails a line only where it leaves the
  plan's work undone or breaks a clause on the stored state.
- The case reaches no failure of the runner: a repeated, refused or failed submission, an idle poll or a failed answer.
  A fault on the wrapped ports still cuts a wake short ahead of its submission.
- The case reaches neither the cap of turns nor the deadline of a run.
- The case judges the stored state at each change and the end conditions, and no count of passes or port calls for a
  row. The probe stage planted fifteen one-line changes of its own in the worker's two files beside the three rows of
  the control paragraph. Four fail a line of the seeds 0 to 1,023 and eleven pass each line. Five of the eleven reach
  the plan's stored work by another order or extent of the worker's walks: a take-in ahead of the first chunks, a
  source's slot closed where its chunk asks for another, a pending scan that ends a page early, a parked task that is
  not kept and a claim walk that goes on behind a claim that answered unavailable. One never renews a lease, and one
  claimant steps, so no other worker takes the expired lease. One turns the holder test of the kept list, which the
  limit on one claimant names. Two send a settlement that the kernel's own verb refuses or admits: a timeout behind a
  completion that settled, and a completion that the same take-in deferred. Two change no line of those seeds: a
  claim walk that stops behind its first page, and a run's end that leaves the stop of the held run to the next
  seeking pass.
- The plan cancels no task and pauses no scope, so the case reaches no `Paused` answer, no run that ends as `Cancelled`
  and no commit of the worker's `retire`.
- `World::sweeps` counts no claimable task, and the role steps on only where its worker's next pass seeks, as the ticket
  asks. So the role can rest beside work that a pass would find: where a pass bound the last arrival and its claimable
  page then failed; where a run ended on an unmoved stamp beside another `Pending` task and `World::sweeps` is 0; and
  where a fault cut a waking or running worker ahead of its first commit, in a pass of kind `Relayed` or of kind `Quiet`
  behind one that does not seek. The rest holds until the stamp moves, at the latest at the phase's change. Where every
  other slot lives and idles, it can end the fault phase, and the work left then runs in the liveness phase without a
  fault. No counter shows how often. A case that steps a worker over a plan that cancels needs the count of claimable
  tasks.

**What waits.** Each has no line here. The next ticket of the round, on this one, brings the role's four rows, a second
case at a page of 2, a case of rows released in turn, a second claimant and the kind of a requested effect in `found`.
The witness of a timeout stored beside an unread answer waits with the rig's rule on a due wait. The arm read at the
watch's cut waits with the first listed case that sends to the owner. The open-call walk and the due page's choice wait
for a rig case that reaches them. A clause on a held run's take-in and the rig's rows for the
kernel's ticket on a seeking worker's walks wait each for the ticket that first needs them.

**Doc comments the comment check refused.** Four were refused in three wordings, so each is left out or stands at its
base wording, and this entry says what it would have said. The doc of `Run::judge` keeps its base wording: `Run::judge`
holds the engine's lock while each `Held` and each `Sought` takes the new snapshot, and a predicate called there reads
the snapshot alone. The doc of `liveness::RUN_BOUND` keeps its base wording: a run that marks passes adds the credits of
both phases to the figure, at most `PASS_CREDIT` each. `liveness::PER_SEEK` has none: the port calls of a seeking round
with nothing to take. The doc of `roles::settled` keeps its first sentence: the check refused each wording of the
owner-bound arm beside it, and the line on `Ok(state)` and `OutcomeUnknown` as well, so the paragraph "The owner-bound
arm of `settled`" states the arm.

In the first review round the check refused three wordings of each of seven more, and the paragraphs above state what
each would have said: `liveness::PER_WAKE`, `Engine::scans`, `ports::Slack`, the engine's `Passing`, `TaskPlan.worker`,
`roles::tasks::next_row` and `misaddressed`, which keeps its earlier sentence. It refused one addition to the field
`fence` of `Point::Change`, that `i6_c` compares a pass's commit with its own guard, which stands under "Limits".

In the second round it refused three wordings of a doc for `SlotContext::hire`, whose condition on the destructors
stands in "The role" and beside the sentences of decision 28, and three that gave `liveness::PASS_CREDIT` its unit: it
is the ceiling of one phase's accumulated credit, in port calls. It refused two for `ports::PassMark`: `End` follows a
closure that returned, and a panic skips it. It refused one each for `NextRow::Blocked`, for `Passing::Spent`, for
`Engine::pass` and for the panic paragraph of `engine::run`, which would have named the hired worker. `PASS_CREDIT`,
`Engine::pass` and `engine::run` keep their earlier sentences, and the others have none. `Core.credit` and `Host` stand
as they stood.
