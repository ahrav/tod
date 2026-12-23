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
- A lease whose pass answered `Ended(EndCause::Parked)` joins the kept list, and no later claim takes it out. The
  role hands the list at a pass that seeks and an empty one at every other. The worker's own `kept` drops its oldest
  task at a full page and drops a task that it claims from there. A seeking pass's walk of it also drops an entry whose
  row is absent, is held by another worker, is past its expiry or stands `Running`, `Done` or `Cancelled`. The walk
  ends at a claim, at a failed read and at an answer of `Unavailable` or `Paused`, so it drops the entries that it
  reaches. The role's list drops nothing until its worker is made anew. So the last page of the role's list holds no
  task that the worker dropped for room, and it can hold one that the worker claimed again or dropped on its walk.
  `resume.late` is judged for neither: a woken entry stands `Pending` under its parked token with an expiry at or past
  `at`, and the worker keeps an entry whose expiry is at or past its pass's clock reading. A kernel ticket that
  changes what a worker keeps changes this reading too.
- Where a claim leaves no such task or more than one, the role names no lease and hands no kept list until its worker is
  made anew. A new worker starts with no lease and an empty list.

**How a rule is judged.** The engine reads the world at both marks with its lock released, and no predicate joins
`Run::judge`. It takes the slot's entry out of its core for a mark and puts it back behind those reads. One thread
runs a run, so nothing reads the entry between. `at` is the store's time at a mark, and a row stands under a token
where its `fencing_token` is that token. A fault met the pass where a port call of the slot between the marks got
another grant than `Grant::Proceed`. The pass read the intake where an intake `Read` of the slot was granted between
the marks. Each rule counts a premise that held as a witness, with the oracle on or off. With the oracle on, a broken
rule fails the run by `FailureId::Clause` of its name. Where one end mark breaks several, the run keeps the first of
`bind.late`, `resume.late`, `renewal.late` and `renewal.early`, and
`an_end_mark_that_breaks_several_rules_keeps_the_first_of_them` holds that order. A call of `Engine::scans` is the
sign of a new worker, and the engine then drops its counts of unbound events.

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
this one by `bind.late` at 94 of them, on the worker of the default branch at `675f79a6`, which holds issue 472. The
test `each_worker_case_steps_its_worker_at_its_own_page` holds the page of both cases: at the seeds 0 to 7 each gives
the digests of a run at its own page, and not all those of a run at the other's.

The case adds no entry to `WITNESSES`. Its name begins with the whole name of the case of issue 473, and `report::sweep`
reads the second field of an entry as the beginning of a case's name, so this case alone would meet the entries of that
one. `each_case_whose_name_begins_another_s_reaches_its_own_witnesses` therefore sweeps such a case by itself, with the
entries that give its whole name.

**`take_in.late`.** `PassMark::End` gains two values: `renewed`, the field of the `WorkerPass`, and `ended`, true for a
pass that answered `Ended`. The engine keeps for a slot whether its worker holds a run, which an end mark with `started`
sets and any other with `ended` clears, and a reference time, none at first. A call of `Engine::scans` drops both. The
reading of a pass is the store's time behind the clock move and the nested step of the grant of the pass's first
`Method::Now` call, the value that call returns. A pass owes a take-in (`take_in.owed`) where the worker held a run at
the start mark, no fault met the pass, the end mark says neither `renewed` nor `ended`, and the reading stands
`engine::TAKE_IN_BY_MS`, 1,000 ms, or more past the reference. The rule asks that such a pass read the intake, and it
stands last in the order above. Behind the judgment the reference becomes the end mark's `at` for a pass that a fault
met, and the reading for any other pass that read the intake; else it stays. The figure is the kernel's `TAKE_IN_MS`, so
a kernel ticket that moves the one moves the other. The rule states the latest pass that takes in and no earliest one: a
kernel whose `TAKE_IN_MS` is 0 takes in at every pass of a held run that renews nothing, and no line of the two cases
fails under it at the seeds 0 to 1,023, on the worker of `675f79a6`.

On the code of the commit that brings this rule both cases pass at each of the seeds 0 to 65,535, and the first passes at
each of the seeds 0 to 9,215 at pages of 1, 2 and 8. A premise of `take_in.owed` held in 74 of the first case's lines at
the seeds 0 to 1,023, and `WITNESSES` asks it at a dev seed of that case.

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

A held run's take-in changes the end mark too, which now carries `renewed` and `ended` beside `started` and `slack`, and
it takes `renewed` out of the list of what no rule reads. Under "Limits":

> No line fails where a held run takes nothing in: a kernel of before issue 276, which took nothing in beside a held
> run, passed every line.

A kernel whose `take_in_due` answers `false` now fails by `take_in.late`: at the seeds 0 to 1,023, on the worker of
`675f79a6`, 177 lines of the first case and 172 of the case at a page of 2. Under "What waits":

> A clause on a held run's take-in and the rig's rows for the kernel's ticket on a seeking worker's walks wait each for
> the ticket that first needs them.

The clause stands here, and the rows wait still. Under "Limits", on the kernels that the probe stage of issue 473
planted:

> The case judges the stored state at each change and the end conditions, and no count of passes or port calls for a
> row.

> Four fail a line of the seeds 0 to 1,023 and eleven pass each line. Five of the eleven reach
> the plan's stored work by another order or extent of the worker's walks: a take-in ahead of the first chunks, a
> source's slot closed where its chunk asks for another, a pending scan that ends a page early, a parked task that is
> not kept and a claim walk that goes on behind a claim that answered unavailable. One never renews a lease, and one
> claimant steps, so no other worker takes the expired lease.

The case is now judged at each pass's end mark too. `bind.late` counts passes beside an unbound event; no rule counts
the passes or the port calls of a planned row. Two of the eleven were planted again under the rules of this entry, and
both fail, at the seeds 0 to 1,023 on the worker of `675f79a6`: a kernel that never renews a lease by `renewal.late`, in
278 lines of the first case and 268 of the case at a page of 2, and one that keeps no parked task by `resume.late`, in
673 and 679. The other nine were not run again.

`28-the-oracle-switch-and-the-cost-of-a-snapshot.md` says what `Oracle::Off` turns off:

> The
> switch turns off the predicates, the call rules and the end conditions alone: every other failure, such as a
> bound, a panic, `not-live` or an unclassified error of a role step, fails a run with the oracle off too.

The rules of this entry are one more kind that the switch turns off. Their premises are counted as witnesses both ways,
and the other failures that the sentence names fail a run with the oracle off as before. The doc comment of
`report::Oracle` holds the same list and keeps its text, since `report.rs` is no file of this change, and this entry
states the exception.

`28-the-oracle-after-each-change.md` says where the oracle judges:

> All judging goes through one public entry, `engine::evaluate(report, ordinal, point)`, which the loop calls after
> a change and at a judged probe, the verdict calls at the end, and which a case of the edited values calls with
> values of its own.

The five rules are judged in `Run::discharge` at a pass's end mark instead. With the oracle on, a broken rule fails the
run there through `Run::fail`; its premise is counted as a witness with the oracle on or off, and enters no count of a
`Tally`. A `Point` carries no end mark, so the case of the edited values judges none of the five. The docs of the
module `engine`, of `Point` and of `evaluate` and the crate doc in `lib.rs` list the older points and keep their text.

**Limits.** The figures of this paragraph come from an independent measurement on the default branch at `e50ddda5`,
whose worker is the one that the control of the commits of the rules read. Where a figure has another source, its item
names it. The head of this change holds the worker of issue 472, from the default branch at `675f79a6`. On it the
control was read again at the same seeds and pages, and every line passes.

- That no correct kernel fails a rule is a reading beyond the control's seeds. For `bind.late` with its clause on a
  faulted pass it is the measurement's reading: the clause in its literal form cannot fail a kernel that offers an event
  once a sweep.
- The clause on a faulted pass ends the rig lines of three one-line changes of the worker's files that the count across
  faulted passes failed. The kernel's own tests hold them: `retire` answering either constant fails 6 cases each, and
  the scan's cursor put behind every page with a row fails 18 of 619.
- The excuse of `resume.late` also holds beside a task that this worker parked once and whose later run it lost, since that
  task stands `Running` under its later token until the lease expires. A counter in a scratch copy of the rig, on the
  worker of `675f79a6`, read no pass that this excuse alone passed, at the seeds 0 to 9,215 of the case at a page of 2 and
  of the first at pages of 1, 2, 4 and 8.
- The role's list holds one entry for each committed park, and `resume.late` reads its last page. The entry of a task that
  the worker claimed again, finished or dropped on its walk stays, so a task that parks twice can push an older kept task
  out of that page.
  The rule then leaves the older one unjudged. It fails no correct kernel for it.
- Where a claim leaves no newly claimed task or more than one, `renewal.late`, `renewal.early` and `resume.late` have no
  premise from behind that pass until the worker is made anew. `bind.late` and `take_in.late` still judge the worker. The
  measurement did not count this. A counter in scratch copies of the rig read no such claim in the 158,720 runs of the
  control, at the seeds 0 to 65,535 of both cases and 0 to 9,215 of the first at pages of 1, 2 and 8, on the worker of
  `e50ddda5` and on that of `675f79a6`. One claimant steps in them. No counter of the role shows it, and
  `a_claim_that_leaves_no_task_or_two_newly_claimed_stops_the_tracking_until_the_next_hire` holds it.
- A fault on any port call of a pass excuses that pass from `renewal.late`, `resume.late`, `bind.late` and `take_in.late`.
  A failed read of the source or a failed acknowledgement does so too, though a worker still scans and claims behind it.
  A kernel that leaves its scan or its claim out only behind such a fault fails none of the four in that pass. Its passes
  without a fault are judged.
- No line shows that `Engine::scans` drops the counts of `bind.late`. A new worker follows a crash, and the pass that
  crashed has set each count to zero. A row of the rule's test holds the drop.
- The kernel's own tests alone hold the one-line changes of the worker's two files that fail no rig line. With the rule
  on a held run's take-in the measurement read 78 of them over the seeds 0 to 1,023 of the two cases. Thirty move a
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

**Limits of a held run's take-in.** The figures come from the same measurement. The two builds of the first limit were read on
this change's rules, on the worker of `e50ddda5` and again on that of `675f79a6`.

- The rig's clock moves to listed instants, so no line of the two cases at the seeds 0 to 1,023 stands on the second of
  the take-in: under a strict comparison in `take_in_due`, and under a `TAKE_IN_MS` of 1,001, each keeps the unchanged
  kernel's digest and verdict. The test
  `a_pass_of_a_held_run_owes_a_take_in_a_second_after_the_last_one` pins the rule's own boundary, and three cases of the
  kernel's `acceptance::p5::take_in_beside_a_run` fail both changes.
- A take-in of a held run that skips the pending scan fails by `bind.late`, in 26 and 16 lines of the two cases at the
  seeds 0 to 9,215, and fails 37 of the kernel's tests. One that skips the due page fails no line and 22 of them.
- No line shows that `Engine::scans` drops the reference: the pass that crashed has set it, and a new worker starts
  a run only behind a seeking pass, which sets it again. A row of
  `a_new_worker_a_faulted_pass_and_the_end_of_a_run_owe_no_take_in` holds the drop, and one more holds that of the held
  run.
- The excuse of a pass that ends its run is unobserved in the listed cases. Only an end at the run's deadline skips a
  take-in that is due, and no run of the role reaches its deadline. A row of the same test holds the excuse with an end
  mark that the test makes.
- A pass that renews is not judged, so a kernel whose take-in is skipped at such a pass fails no line. The rule over such
  a pass waits for a later ticket, which reads the renewal's answer at the end mark.

**What waits.** Each has no line here and no ticket: the witness of the due wait's loss and a rule on when a due wait is
settled, with the kernel round's ticket on the due wait; the owner-bound arm of the settled judge read at the watch's
cut, with the first listed case that sends to the owner; a second claimant beside the worker; the open-call walk and the
due page's choice in a rig case; the twin of record stores as a feature of the rig; a case whose rows are released in
turn, which comes back where a kernel whose `seek` starts no later round fails a line or an assertion there and in
neither other case; a rule excused under a pause, with a case that holds an operator's slot; and a case whose plan holds
tasks at the restart bound.

**Doc comments the comment check refused.** Each is left out or stands at its base wording, and this entry says what it
would have said. `engine::RENEW_FROM_MS`, in three wordings: `renewal.early` judges a lease with more than this figure
left at both marks, and the kernel's `RENEW_AHEAD_MS` is below it, as it is above `RENEW_BY_MS`. The five witness names:
each counts the passes that meet the premise of its rule, with either setting of the oracle, and no successful renewal,
claim, bind or intake read. `PassMark::Start.kept`: the last page of the list gives the woken entries, and a later run of
any entry meets `resume.late`. `PassMark::End.renewed` is `WorkerPass::renewed`, true where the pass called `renew`,
whatever `renew` answered, and `ended` is true for each cause of an end. `Stepper.kept`: a later claim leaves the earlier
lease in the list. `Run::count_sweeps`: at the end mark of a slot whose page the engine was told it moves the counts, also
where it answers that no premise held. `Engine::scans`: `SlotContext::hire` calls it ahead of `Worker::new`, and the
call drops the counts of unbound events, the held run and the reference; the slot's slack and its unsure lease stay.
`Stepper.kept`, once more: its kernel counterpart is `Worker::kept`, and `resume.late` reads it. `engine::evaluate`:
`Run::discharge` judges the five rules at the end mark.
