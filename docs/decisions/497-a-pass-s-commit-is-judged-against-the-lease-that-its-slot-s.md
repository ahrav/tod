# A pass's commit is judged against the lease that its slot's last grant minted
Area: Simulation rig

`473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md` gives `i6_c`, between a slot's pass marks, the
commit's own first fence guard. The store has compared that guard with the stored token before the commit applied, and
`i6_c` is not run on a commit with no guard. So a kernel whose worker dropped a guard, or fenced under another task's
lease, failed no line of a listed case. This entry adds one rule, `pass_fence`, which judges the guards of a pass's
commit against the lease that the pass runs under. No line of the kernel, the core or a store changes, and the entry
adds no record to the catalog of issue 17.

**The held lease.** The engine keeps one lease for a slot's worker, a task and a token, in `WorkerHistory.held`: none
at first, and none again behind a hire. A grant is an applied commit of the slot between its pass marks, with no verb
of the slot in flight, after which a task stands `Running` with a lease holder under a token that the snapshot ahead of
the commit does not store for that task. `engine::minted` reads it from the two snapshots around the commit, and its
task and token take the place of the lease held before. It reads neither a worker's id nor the answer of the call, so a
claim that applied and answered `Unavailable` is a grant. Where the slot takes each of its leases by such a commit, a
pass is judged against the lease it started under or against one that it minted.

**The rule.** A task's row stands under a token where its `fencing_token` is that token. For each applied commit of a
slot between its pass marks, with no verb of the slot in flight, the hook `after` hands `Run::judge` the slot and the
commit's fence guards, `Call.fences`, in the field `Rules.pass`. Where an earlier snapshot stands and the oracle is on,
`Run::judge` joins `slot::pass_fence`, a function of the held lease, the guards and the two snapshots. The commit is
judged against the lease held ahead of it, and its own grant is taken behind the judgment. The held lease stands where
the earlier snapshot stores its task under its token. Beside such a lease the rule counts one premise under `pass_fence`
and judges two clauses. Beside none it judges nothing and counts nothing.

- `fence.other`: every guard of the commit is the held lease, task and token. A failure stands at the key of the
  guard's task.
- `fence.owed`, at the key of the held task: a commit with no guard fails where one of three changes stands between the
  snapshots. The earlier one stores the held task `Running` and the later one stores a different row of it under the
  same token. The later one holds a wait of the held task under a correlation id that the earlier one lacks. Or the
  later one stores `Dispatched` an operation of the held task that the earlier one stores `Intended`.

The first change has two exceptions, since the kernel commits each with no guard by design. One is a settlement's
wake, where the later row equals `slot::wakes` of the earlier one. The other is a read's fact, where the later row
equals the earlier one but for `exposed`, `read_private` or both newly set, as `Kernel::read` puts it.

**What was weighed.** A rule against the lease that the start mark names, `CurrentPass.lease`, was weighed; the grant's
reading stays, because it does not rest on the role's own bookkeeping. The control refused a first form of the rule. It
read a grant only where the task's holder was the slot's worker id, and it judged `fence.other` beside no held lease.
It failed every line of the unchanged kernel, since a hired worker's kernel carries an id of its own.

**The control.** The unchanged kernel is the control, and a rule that fails one line of it is a wrong rule. On the code
of this change, with the oracle on, each of the two worker cases, `scenarios::waits::I6_WORKER` and `I6_PAGED`, passes
at each of the seeds 0 to 65,535 at its own page. The first passes at each of the seeds 0 to 9,215 at pages of 1, 2 and
8 too, each in a scratch copy whose one changed line is `PAGE`. That is 158,720 lines of 158,720, and each counts a
premise of `pass_fence`, 6 at the least. Each of the 14 listed cases at each of the seeds 0 to 1,023, 14,336 lines,
gives the line of the binary built at the base in every field but `premises=`.

**The rows.** Each kernel was planted alone in a scratch copy of the tree of this change and entered no commit. The
counts are failing lines of the seeds 0 to 1,023, and each failing line fails by the clause named.

| Row | The planted kernel | Clause | `I6_WORKER` | `I6_PAGED` |
|---|---|---|---|---|
| n1 | a step that commits with no fence guard, in `plan_leased` | `fence.owed` | 1,024 | 1,024 |
| n2 | a renewal with no fence guard, in `renew` | `fence.owed` | 334 | 334 |
| n3 | a dispatch's mark with no fence guard, in `guarded`, whose version check stays | `fence.owed` | 1,024 | 1,024 |
| n4 | a step under the fence of another task that the worker ran | `fence.other` | 741 | 753 |

**The premise.** The rule does not run with the oracle off, and a witness counts with the oracle on and off alike, so
`WITNESSES` gains no entry. The table `JUDGED` of `tests/tasks.rs` gains one tuple for each worker case. Each asks
`pass_fence`, `i6_c` and `end_work` at every seed of 0 to 63, and its second list is empty. `commit_step` stands in
neither list: it counts under a `CommitStep` mark alone, and a pass sends no verb's mark. A build that reads a grant by
the worker's id holds no lease, so no line of a worker case fails under it and that table's test does.

**The unit test.** `a_pass_s_commit_is_judged_against_the_lease_its_pass_runs_under` stands in
`engine/tests/passes.rs`. In each of its seven rows a kernel of the test claims a task inside a marked pass, and the
row's commit follows inside another. A bare commit goes through the slot's store with no guard. Each of the three rows
that end in no failure also counts one premise.

| The row's commit | It ends in | It is red |
|---|---|---|
| a renewal under that lease, 1 ms later | no failure | where a grant is read by the worker's id |
| behind the claim of a second task, a renewal under the first lease | `fence.other` | without that clause, and where a later grant leaves the held lease |
| bare, the held task's row with a later expiry | `fence.owed` | without the arm on the held row |
| behind a renewal under that lease, bare, a new wait of the held task | `fence.owed` | without the arm on a new wait, and where one commit ends the held lease |
| bare, an `Intended` operation of the held task put `Dispatched` | `fence.owed` | without the arm on a dispatch's mark |
| bare, the held task's row with `read_private` newly set | no failure | without the exception for a read's fact |
| the settlement by timeout of an `Open` wait of the held task | no failure | without the exception for a wake |

`a_held_lease_ends_with_its_token_or_its_worker_and_a_lost_claim_takes_its_place` stands beside it. Each of its four rows
begins with the same marked claim, and each asserts the count of premises too.

| Behind the claim | It ends in | Premises | It is red |
|---|---|---|---|
| a second claim of the task outside the marks, then a marked renewal under the new token | no failure | 0 | where a lease that stands no longer is judged |
| a hire, then bare, the task's row with a later expiry | no failure | 0 | where a hire keeps the held lease |
| a marked claim of a second task that applies and answers `Unavailable`, then a marked renewal under the first lease | `fence.other` | 2 | where a claim that lost its answer is no grant |
| a marked cancel of the task, then a marked intake | no failure | 1 | where a cancel is read as a grant |

`the_pass_rule_meets_the_kernel_s_read_a_renewal_outside_a_grant_and_a_second_guard` stands there too. Each of its three
rows begins with the same marked claim and asserts the count of premises.

| Behind the claim | It ends in | Premises | It is red |
|---|---|---|---|
| the kernel's own read of the scope above the task's, inside a marked pass | no failure | 1 | where that read puts more than the fact it owes |
| a second claim of the task outside the marks, then two marked renewals under the new token | no failure | 0 | where a renewal is read as a grant |
| a marked commit with the held lease's guard and a second guard under another task | `fence.other` | 1 | where the engine hands the rule the first guard alone |

`pass_fence_excuses_two_facts_and_judges_the_held_task_alone` stands in `slot::tests::rules` and calls the function over
snapshots written by hand. `exposed`, `read_private` or both newly set pass; each cleared again fails, and so does each
set beside a later expiry. A changed row of a `Waiting` held task passes, and so does a row whose token rose. A second
guard under another task fails `fence.other`. A new wait and a dispatch's mark fail at the held task and pass at
another. It calls the function alone. The kernel's own read runs in the first row of the table above: beside a held
lease it commits `read_private` with no guard, and the rule fails nothing and counts one premise. Three planted reads are
red in that row by `fence.owed`: the fact's put also moves the lease's expiry, it also sets `woken`, or it clears
`exposed`. The read of that row sets `read_private` alone. That a read which sets `exposed` puts no more is a reading of
the kernel. No listed case calls `Kernel::read`, so no line of the seed run observes the exception.

`pass_fence_judges_the_held_row_s_whole_change_from_its_earlier_state` stands beside it and calls the function over a
held task that is `Running` in the earlier snapshot. A wake passes. A wake cleared, a wake beside a later expiry, a wake
beside `read_private`, a park, and a later expiry beside an open wait each fail `fence.owed`. A later expiry of another
task's row passes. It is red where the arm on the held row reads the later row's state or judges every task, where a
newly set `woken` or an open wait excuses any change, and where a cleared `woken`, or a `woken` beside a read's fact, is
excused.

**The sentences this entry changes.** Each file named here keeps its bytes. In
`473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`, under "The mark":

> Between its marks the engine grants or faults each port call by the fault plan and judges each applied commit by the
> state clauses, the step clauses and `woke`, under no verb's call rule, as it does for any slot with no verb in
> flight. Two things are new for such a commit. The fence: it is judged with the task and the token of its own first
> fence guard, `Call.fences`, so `i6_c` counts a premise.

`i6_c` still reads the first guard. `pass_fence` now judges such a commit as well, over each of its guards and also where
it has none. It is a rule of the pass marks and of no verb's mark, so it is a third thing that is new for such a commit.
Under "The hold":

> `Due` and `Spent` both stand inside the pass for the fence, the start and the count of the slot's own changes.

It holds for those three uses. For an applied commit with no verb in flight, both values now also set `Rules.pass`, with
a guard or with none, so `pass_fence` judges the commit under either. Under "Limits":

> The case's premise of `i6_c` shows that a fenced commit applied, and no more. The store applies a guard only where its
> token is the stored one, so the token comparison repeats a check that passed, and the plan cancels no task, which the
> other arm needs. A pass's commit that carries no fence guard is not given to `i6_c`, so `i6_c` judges no commit whose
> guard a worker dropped. The landed cases judge a verb's commit by the caller's own lease.

Each sentence holds for `i6_c` still. The premise of `pass_fence` shows more: a commit applied beside a held lease that
stands, and its guards were compared with that lease. A dropped guard fails by `fence.owed` within the limits below.
Under "Limits" too:

> The case judges the stored state at each change and the end conditions, and no count of passes or port calls for a
> row.

The two worker cases now also judge the guards of a pass's commit beside a held lease that stands. No rule counts
the passes or the port calls of a planned row. Under "The rule on predicates" and under "Doc comments the comment check refused":

> A predicate that `Run::judge` runs in the scope that stores the snapshot stands under the engine's core lock and reads
> the snapshot alone; one that calls a method of the engine that takes the lock fails at its first run.

> The fence comes from the commit's own call, the start reads the world's
> stored rows ahead of the lock, the end mark reads the world with the lock released, and `settled` reads the store and
> the blob in the role.

`i6_c` still takes its fence from the call. `pass_fence` takes the expected task and token from the slot's last grant,
so it can judge a commit even when the call supplies no guard. The start, end mark and `settled` keep their stated reads.

> The doc of `Run::judge` keeps its base wording: `Run::judge` holds the engine's lock while each `Held` and each
> `Sought` takes the new snapshot, and a predicate called there reads the snapshot alone.

`465-a-settlement-wakes-its-wait-s-task-a-finish-stands-on-a-stat.md` states the same rule, under "The windows judged
under the lock":

> From here on a predicate that `Run::judge` runs reads the snapshot alone and calls no method of the engine.

`Run::judge` takes the core lock once more for a commit of a pass, behind the scope that stores the snapshot, and
`pass_fence` and `minted` run under it. `minted` reads the two snapshots alone, and `pass_fence` reads them with the
held lease and the guards. Neither calls a method of the engine. `28-the-oracle-after-each-change.md` says of the lock
and of the entry `evaluate`:

> The engine evaluates into a scratch report outside its lock and merges it under the lock, so no predicate runs under
> the lock.

> All judging goes through one public entry, `engine::evaluate(report, ordinal, point)`, which the loop calls after
> a change and at a judged probe, the verdict calls at the end, and which a case of the edited values calls with
> values of its own.

`pass_fence` runs under the lock, as the grounds of the open windows do since the entry of issue 465. `Run::judge` joins
it to the tally of the change beside `woke`. A `Point` carries no held lease, so the case of the edited values judges no
`pass_fence`. `28-the-engine-runs-one-stack-on-one-thread.md` states the lock's rule under "The lock":

> The engine's state stands behind one lock, taken with `ports::hold`, for one decision or one record, and released
> before a role step, an adapter call, a snapshot or a predicate.

It holds for a role step, an adapter call and a snapshot. `pass_fence` is a predicate, and it runs with the lock held.

In `424-an-operator-slot-moves-scope-rows-and-the-call-rule-admitted.md`, under "`admitted`, the third call rule":

> A call of a slot with no verb mark, the operator's own commit among them, sets no rule.

It holds for the operator's commit and for `admitted`; an applied commit between a slot's pass marks now sets one, in
`Rules.pass`.

In `481-what-a-worker-owes-between-the-two-marks-of-a-pass-is-judged.md`, under "How a rule is judged", under
"`take_in.late`" and under "Doc comments the comment check refused":

> The engine reads the world at both marks with its lock released, and no predicate joins `Run::judge`.

> A call of `Engine::scans` is the sign of a new worker, and the engine then drops its counts of unbound events.

> The engine keeps for a slot whether its worker holds a run, which an end mark with `started` sets and any other with
> `ended` clears, and a reference time, none at first. A call of `Engine::scans` drops both.

> `Engine::scans`: `SlotContext::hire` calls it ahead of `Worker::new`, and the call drops the counts of unbound events,
> the held run and the reference; the slot's slack and its unsure lease stay.

The first still holds for the five rules of that entry; the rule of this one joins `Run::judge` at a pass's commit. The
engine now keeps the held lease too, and a call of `Engine::scans` drops it with the other three. In
`164-the-probe-s-checks-of-the-wait-cases-and-the-limits-of-their.md`:

> At every seed `sim::i3::` counts a premise of `i3_c`, `end_waits`, the `commit_step` rule and `end_work`, and each
> `sim::i6::` case counts one of `i6_c`, the `commit_step` rule and `end_work`.

The two worker cases stand under `sim::i6::` and count one of `pass_fence`, `i6_c` and `end_work` at every seed of 0 to
63, and none of the `commit_step` rule.

**Limits.**

- Nothing is judged beside no held lease: a pass ahead of the slot's first grant, and a pass whose held lease no longer
  stands since a cancel, or a grant outside the slot's passes, raised the task's token.
- A claim that the slot makes outside its pass marks, or under a verb's mark, is not read as a grant. Where it is a claim
  of the held task, that task's token rises and nothing is judged, as above. Where it is a claim of another task, the held
  lease still stands, and a later commit of a pass that is rightly fenced under the new lease fails `fence.other`. A rig
  test that mixes the two forms meets this; the kernel's worker claims inside its passes alone, so no listed case does.
- The engine keeps one held lease for a slot, since the kernel's worker runs under one lease at a time. A worker that
  claims a second task while its first run is live would fail `fence.other` at the first run's commits.
- The rule runs with the oracle on alone.
- A guard dropped beside a put that equals the stored row is unjudged. So a request with no guard passes: a kernel whose
  `request_effect` commits without its fence line puts rows equal to the ones that its step stored. A commit with no
  guard that puts an operation that no step stored is not judged by that put. A guard dropped from a commit whose one
  change of the held row is a read's fact is judged by the arms on a new wait and on a dispatch's mark alone. A guard
  dropped from a commit that only settles or cancels a stored wait of the held task is unjudged.
- Trace entries, spend rows and notes stand outside `fence.owed`, and a start of a run with no guard is unjudged.
- The rule reads the engine's last judged snapshot, which equals the store ahead of the commit only where every store
  change went through a slot's wrapped port.
- One claimant steps in the listed cases, so a pass under a lease that another worker took is not exercised.
- The exception for a settlement's wake is judged by the row's form alone: the later row equals the earlier one with
  `woken` set. The rule does not test that a wait settled in that commit. So a guard dropped from a commit whose one
  change of the held running row is a newly set `woken` is not judged by the arm on the held row; the arms on a new wait
  and on a dispatch's mark still judge it. Tying the exception to a settled wait is a row of the rig's follow-up list.
- The role's peer asks no read, so no line of the seed run observes the exception for a read's fact. The unit tests hold
  it by rows written by hand, and a test of the engine holds it for the kernel's own read of the scope above the task's,
  inside a marked pass beside a held lease. An outside measurement of 23 December 2026 on a scratch form of the rule,
  whose peer reads the scope row above its task, failed lines of the first case without the exception and none with it.
- That no correct kernel fails the rule is a reading and the control above.
- Two of these limits were read from the code and not measured: that the engine keeps one held lease for a slot, and that
  a guard dropped from a commit that only settles or cancels a wait is unjudged.

**What waits.** No rule of the landed rig changes, and the terms and the ceiling of the pass credit stay. The other rows
of the rig's round have no line here and no ticket.

**Doc comments.** The comment check refused three wordings of each of two, so each is left out. `slot::pass_fence` would
have named its premise and its two clauses, and `slot::owes_guard` its three arms and its two exceptions; the paragraph
"The rule" states both. The doc of `Rules` names the rule. The comment of `report::Oracle` is neither of the two. It
keeps its text by choice, since the entries of issues 425, 426, 465 and 481 each say that it does. The sentence that it
would have gained stands here: `pass_fence` is one of the call rules that the switch turns off. The crate doc in `lib.rs`
counts three call rules in `slot` and keeps its text, since `lib.rs` is no file of this change.
