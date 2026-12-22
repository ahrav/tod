# What a worker owes between the two marks of a pass is judged at the end mark
Area: Simulation rig

The case of `473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md` steps the kernel's worker under a
mark around each whole pass, and the rig judged each commit that a pass made. A worker that did nothing where it owed a
renewal, a resume or a bind made no commit, so no rule read it. Each rule of this entry is judged at a pass's end mark
from what its start mark read. No line of the kernel, the core or a store changes, and the entry adds no record to the
catalog of issue 17.

**What the marks carry.** `PassMark::Start` holds two values, which `SlotContext::pass` and `marked` take. `lease` is
the task and the token of the run that the worker holds, or none. `kept` is a list of tasks and tokens, one for each
run that this worker ended with a committed park, oldest first. The role `Stepper` fills both from the kinds of the
passes and from the stored rows of the planned tasks:

- Behind a pass of kind `Claimed` the lease is the one planned task that stands `Running` under a token it did not stand
  under ahead of the pass. The role keeps it through `Started`, `Quiet` and `Relayed` and drops it behind `Idle` and
  `Ended`.
- A lease whose pass answered `Ended(EndCause::Parked)` joins the kept list. The role hands the list at a pass that
  seeks and an empty one at every other. The list restates the worker's `kept`, so a kernel ticket that changes what a
  worker keeps changes it too.
- Where a claim leaves no such task or more than one, the role names no lease and hands no kept list until its worker is
  made anew. A new worker starts with no lease and an empty list.

**How a rule is judged.** The engine reads the world at both marks with its lock released, and no predicate joins
`Run::judge`. `at` is the store's time at a mark, and a row stands under a token where its `fencing_token` is that
token. A fault met the pass where a port call of the slot between the marks got another grant than `Grant::Proceed`. The pass
read the intake where an intake `Read` of the slot was granted between the marks.
Each rule counts a premise that held as a witness, with the oracle on or off. With the oracle on, a broken rule fails
the run by `FailureId::Clause` of its name. Where one end mark breaks several, the run keeps the first of `bind.late`,
`resume.late`, `renewal.late` and `renewal.early`. A call of `Engine::scans` is the sign of a new worker, and the engine
then drops its counts of unbound events.

**`renewal.late`.** At the start mark the row of the lease's task stands `Running` under the lease's token, and `at`
plus `engine::RENEW_BY_MS`, half of `LEASE_TERM_MS`, is at or past the row's expiry. At the end mark of a pass that no
fault met, where the row still stands so (`renewal.owed`), its expiry is no earlier than the start mark's `at` plus the
term.

**`renewal.early`.** At the start mark the row stands so, `at` plus `engine::RENEW_FROM_MS`, three quarters of the term,
is earlier than its expiry, and the lease is not the slot's unsure lease. At the end mark, where that sum over the end
mark's `at` is still earlier than that expiry and the row still stands so (`renewal.spared`), the expiry is the one that
the start mark read. A pass that a fault met is judged too. The unsure lease is the lease of the slot's last pass where
a fault met that pass, and else none. A renewal that applied and answered `Unavailable` leaves its caller the old lease
value, so the caller renews again at its next pass while most of the stored term remains. The two constants stand on
both sides of the kernel's `RENEW_AHEAD_MS`, 20,000 ms, and a kernel ticket that moves it past one of them moves that
constant.

**`resume.late`.** At the start mark an entry among the last `page` entries of the kept list is woken where its row
stands `Pending` under its token with an expiry at or past `at`. The page is the one that `Engine::scans` told, and
every entry is read where none was told. At the end mark of a pass that no fault met, with that mark's `at`, some entry
of the whole list stands `Running` under another token where a woken entry with an expiry at or past `at` still stands
`Pending` under its token. A worker may claim an older parked task first, so the rule asks for no particular one.
`resume.owed` counts a pass with such a woken entry that either still stands so or stands beside such a `Running` entry.
Store time only rises, so the code tests the expiry against the end mark's `at` alone.

**`bind.late`.** The rule reads a slot whose source and page the engine was told. At the start mark an event is unbound
where it is a `Pending` event of the source with neither task nor correlation id. The engine keeps for each unbound
event a count of passes, the source's count of `Pending` events and the cursor's stored position. At the end mark:

- An event that no longer stands `Pending` with no task loses its entry.
- A pass that a fault met sets the count of each other entry to zero and leaves its other two values.
- A pass that read no intake changes no other entry.
- In any other pass a new entry takes the start mark's two values. Where the position at the end mark is the start
  mark's and the entry's, the count grows by one, and the rule fails where it reaches twice the pages of the entry's pending
  count, two sweeps of the source's pending pages. Else the entry starts again at zero with the end mark's two values. A stored
  position only rises, so the code compares the end mark's position with the entry's alone.

`bind.owed` counts a pass that read the intake, met no fault, left the position where its start mark read it and began
beside an unbound event. The second clause has a reason of its own: a bind that a fault cut leaves its event behind the
worker's kept cursor, which returns to it one sweep later. A worker whose bind of one event fails once a sweep so owes
nothing, and `a_worker_whose_bind_fails_once_a_sweep_owes_no_bind` holds that.

**The case at a page of two.** `scenarios::waits::I6_PAGED`, `sim::i6::a_worker_runs_the_plan_s_rows_by_pages_of_two`, is
evidence for invariant 6 and stands behind the case of issue 473. It draws the same shape of plan under its own name and
steps the worker at a page of 2. `Stepper::paged` takes the page as a value and hands it to the worker's `RunLimits`, to
`Engine::scans` and to `World::sweeps`; `Stepper::new` keeps `PAGE`, 4. At a page of 2 a source holds more than a page
of pending events while nothing arrives. A kernel whose pending scan keeps no cursor behind a full page,
`rows.len() != page.get()` in `Worker::take`, passes the case of issue 473 at each of the seeds 0 to 1,023 and fails
this one by `bind.late` at 94 of them. The case adds no entry to `WITNESSES`.

**The control.** The unchanged kernel is the control of every rule, and a rule that fails one line of it is a wrong
rule. On the code of the commit that brings the four rules, with the oracle on, the case passes at each of the seeds 0 to
65,535, and at each of the seeds 0 to 9,215 at pages of 1, 2 and 8. Each line of the seeds 0 to 1,023 keeps the digest
and the verdict that it had ahead of the rules. Over those 1,024 lines a premise of `renewal.owed` held in 244, of
`renewal.spared` in 1,007, of `resume.owed` in 139 and of `bind.owed` in 107. The table `WITNESSES` of `tests/tasks.rs`
asks each of the four at a dev seed of the case. On the code of the commit that brings the case at a page of 2, that case
passes at each of the seeds 0 to 65,535 too.

**The sentences this entry changes.** `473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md` keeps its
bytes. Under "The mark":

> `ports::PassMark` is `Start` or `End { started, slack }`, and `Engine::pass(slot, mark)` has an empty default body.
> `SlotContext::marked` sends the start mark, runs a closure that answers a `WorkerPass` and sends the end mark, with
> `started` for a pass of kind `Started` and `slack` for `Idle` or `Quiet`; `SlotContext::pass` is `marked` around one
> call of `Worker::pass`.

The start mark now carries the lease and the kept list. Under "The role":

> `roles::worker::Stepper` steps one worker, made over a clone of the slot's wrapped `Ports` with the plan's one source,
> a cap of `u32::MAX` turns, a deadline of 2^40 ms and `PAGE`, 4.

Under "The rest":

> Where it would rest so and its worker's next pass seeks, it steps on instead for `World::sweeps(source, PAGE)` such
> passes in a row, counts each as `pass.swept`, and rests behind the next.

The page is now a value of the role in both places, and `PAGE` is the value of the first case. Under "Limits":

> The role drops the reply to a run's request, a turn's refusal, the cause of a run's end and `WorkerPass.renewed`, and
> the peer chooses its next request from the stored rows. A wrong one of these fails a line only where it leaves the
> plan's work undone or breaks a clause on the stored state.

The role now reads whether the cause of a run's end is `Parked`. Under "What waits":

> The next ticket of the round, on this one, brings the role's four rows, a second case at a page of 2, a case of rows
> released in turn, a second claimant and the kind of a requested effect in `found`.

The role's four rows are the four rules above, and the second case is the one at a page of two. The others wait still.

**Limits.** The figures of this paragraph come from an independent measurement on the default branch at `e50ddda5`,
whose worker is the one that the control read.

- That no correct kernel fails a rule is a reading beyond the control's seeds. For `bind.late` with its clause on a
  faulted pass it is the measurement's reading: the clause in its literal form cannot fail a kernel that offers an event
  once a sweep.
- The clause on a faulted pass ends the rig lines of three one-line changes of the worker's files that the count across
  faulted passes failed. The kernel's own tests hold them: `retire` answering either constant fails 6 cases each, and
  the scan's cursor put behind every page with a row fails 18 of 619.
- The excuse of `resume.late` also holds beside a task that this worker parked once and whose later run it lost, since that
  task stands `Running` under its later token until the lease expires. No such pass was met at the seeds 0 to 9,215 of the
  case.
- No line shows that `Engine::scans` drops the counts of `bind.late`. A new worker follows a crash, and the pass that
  crashed has set each count to zero. A row of the rule's test holds the drop.
- The kernel's own tests alone hold the one-line changes of the worker's two files that fail no rig line. The two of a
  held run's take-in aside, the measurement read 78 of them over the seeds 0 to 1,023 of the two cases. Thirty move a
  line of a case and fail none. They change the claim walk's cursor, the filter of the kept list, the open flag of a
  source's slot, the page count and the cursor of the pending scan, the open-call walk, or the due page with its
  deferrals and settlements, and each fails 2 to 29 of the kernel's 619 tests. Forty-five move no line and fail 1 to 50
  each. The other three are those of the clause above. An outside search over the seeds 0 to 9,215 found one line that
  the scan's cursor put behind every page with a row fails, by `bind.late` in the case at a page of 2.
- An answer of `Contended` or `Paused` with no fault in its pass, a bind that the kernel holds back and a run ended at
  its deadline are not excused. The cases hold none.
- The cases bring a task to the restart bound in 2 of their runs over the seeds 0 to 9,215 at the four pages, both of the
  first case at a page of 1, so they are no evidence for a kernel's walk behind tasks at that bound.
- For `RequestEffect(to)` the `found` of issue 465 reads any operation of the task to the destination, since the stored
  row holds no kind. This entry changes no line for it.

**What waits.** Each has no line here and no ticket: the witness of the due wait's loss and a rule on when a due wait is
settled, with the kernel round's ticket on the due wait; the owner-bound arm of the settled judge read at the watch's
cut, with the first listed case that sends to the owner; a second claimant beside the worker; the open-call walk and the
due page's choice in a rig case; the twin of record stores as a feature of the rig; a case whose rows are released in
turn, which comes back where a kernel whose `seek` starts no later round fails a line or an assertion there and in
neither other case; a rule excused under a pause, with a case that holds an operator's slot; and a case whose plan holds
tasks at the restart bound.
