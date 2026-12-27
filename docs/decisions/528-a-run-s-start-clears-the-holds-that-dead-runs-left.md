# A run's start clears the holds that dead runs left
Area: Kernel verbs

A `Kernel::provider_call` that dies between its hold and its settle leaves the hold on its scope's spend row, and the
hold counts against the cap. A successor could then read `Denied(Budget)` for good. The hold now names its call, and
the start of a run clears the holds of dead runs, each by what the trace holds of its call. This ends, for a provider
call through the worker, the sentence "The increment builds no clearing rule" of decision D11 in issue 239. D11's bound
stands: no clear raises settled spend plus holds.

**The link.** `Hold::call` is an optional pair: the call's run, and the position of the call's `request` entry in that
run. `Kernel::provider_call` sets it when it reserves. A model turn's hold and a hold of the public `reserve_spend` hold
no call. `528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md` holds the stored form.

**The pass.** `Kernel::clear_dead_holds` runs once in `Worker::prepare`, behind `begin_run`. It reads the row of the
lease's task's scope and takes the holds in their order. A hold with no call stands, and so does a hold of the run that
starts. For each other hold it reads the call's task from the checkpoint entry of the call's run, and classes the call by
the entries at its position:

| Class | The trace at the call's position | The charge |
|---|---|---|
| never sent | no `request` entry | nothing |
| settle lost | a `request` entry and an `output`, a `fault` or a `late-output` entry | that entry's cost, at most the hold's amount |
| end unknown | a `request` entry alone | the hold's whole amount, once the hold's age has reached the call bound |

- **Rule 1, a hold of an earlier run of the lease's task.** Never sent and settle lost are settled at once. The
  `request` commit carries the lease's fence, so behind the successor's claim an earlier run commits no `request` entry.
  A hold whose call's end is unknown stands while the store's clock reads less than the call bound past `reserved_at`.
- **Rule 2, a hold of another task of the scope.** It is cleared only where that task reads `Done` or `Cancelled` and the
  hold's age has reached the call bound, and then by its class. A task in another state can have a live run.
- **The commits.** Each cleared hold takes one commit: the settled row at the version read, under the lease's fence. A
  later claim of the task therefore refuses the commit. A row that moved is read again and the settle is planned again,
  as `settle_spend` does, so a peer's hold on the row stands. A death inside the pass leaves each hold cleared or
  standing.
- **The settled hold is the judged one.** A settle reads the row again and takes a hold by its correlation id. It settles
  only where the row holds one hold under that id and that hold equals the one the pass classed. Otherwise the pass makes no
  commit for it and goes on. `reserve_spend` admits an id again once its hold is settled, so a peer that settles the dead
  hold between the two reads can place a live hold under the same id, and that hold stands.
- **The fence and the judge of package 5.** A settle of the pass carries one guard, the starting lease's fence. A call's own
  settle and `settle_spend` carry none, and the `Observer` of `crates/tod-kernel/tests/support/p5.rs` asserts "a settle
  carries no guard" of every settle it sees. The two files that use that `Observer`, `acceptance_p5_cap.rs` and
  `acceptance_p5_model.rs`, start no run through `tod_kernel::Worker`. A change that lets it watch such a start admits, for
  a cleared hold, exactly one `Guard::Fence` of the starting lease's task and token, and keeps the rule for every other
  settle.
- **A failed pass ends no wake.** The pass ends at the first of these: a refused lease check ahead of the first hold; a
  read that the store fails; a settle's commit that fails, that the fence refuses or that still conflicts at the last
  attempt; and a settle whose sum passes the range of the row's settled spend. A hold of limit 8 is none of them: it stands
  and the pass goes on to the next hold. What the pass cleared stays cleared, the worker drops the error and the run starts.
  The next start of the scope runs the pass again.
- **The cap of a settle-lost charge.** An answer costs at most its quote, so the cap changes no charge where the entry is
  the call's own. It binds in the fourth limit below.

**The call bound.** `tod_kernel::CALL_BOUND_MS` is 60,000 ms, a working figure with no measurement behind it. It stands
as its own number and is no expression of the lease term. The rule for an adapter: no `forward` outlasts it. The change
that brings the first real adapter sets that adapter's deadline on one call at or under it, or moves the constant with its
cases, and settles whether the kernel is given the value. A hold's age runs from `reserved_at`, so it also spans the puts
of the body's parts, the `request` commit and the commit of the end entry. An adapter whose deadline leaves no room for
those meets limit 2. The pass reads the clock ahead of the trace, so it sees every end entry that was committed before its
reading of the clock.

## Limits

1. A hold charged whole never passes the cap, and it can stand above what the provider billed.
2. A returning call settles a hold only where the first hold of the spend row under the call's id equals the hold that the
   call's own reservation committed. Its pre-send cleanup and its final settlement both make that comparison, and make it
   again on a version-conflict retry. A model turn settles by the same comparison. A later reservation under the same id
   therefore survives a returning provider call.
   A first worker that settles behind the bound finds no matching hold and changes nothing. Where its answer cost less than
   the quote, the scope has paid the quote once. A first worker that lost its task between its end entry and its settle
   also finds no matching hold, at any age, and the row holds the entry's cost. In both cases that worker's call reports
   the whole hold as its charge. With one worker a store no worker settles behind its own death, so this limit binds the
   change that lets two workers serve one store.
   The kernel writes no row in which another hold under the same id stands ahead of the call's own: the holds of a row
   come from `Spend::admit`, which refuses an id that the row holds, and `Spend::settle`, which removes one hold. Such a
   row takes a write past the kernel. In that order the call's own hold is skipped and stands until a run's start judges
   it, and a start settles it only once the other hold has left the row (limit 9). In that order the returning call
   settles nothing, a call at its final settlement reports the whole of its own hold as its charge, and both holds count
   against the scope's cap for as long as both stand. No case holds that order for a returning
   call; `a_returning_call_settles_its_own_hold_where_a_second_hold_shares_its_id` holds the order with its own hold first.
   The decision panel bound when the missing leg is owed: ahead of the ready mark of the first change that touches
   `settle_applied` or `Spend::settle`, or that adds a production put of a spend row whose holds came from neither
   `Spend::admit` nor `Spend::settle`.
3. A death between the `request` commit and the send reads as end unknown, so a call that was never sent is charged whole
   at the bound.
4. Two paths leave a linked hold at a position that the run's next call takes: a call refused ahead of its `request` commit
   whose settle at nothing also fails, and a commit of the hold that applied and whose reply was lost, which returns ahead of
   any settle. The pass charges that hold by the next call's end entry, at most the hold's own amount. Where the next call
   left a `request` entry alone, both holds are charged whole at the bound. So a call that was never sent can be charged.
5. A hold is cleared at a run's start alone. A scope with no later start keeps an end-unknown hold of a finished task.
6. A hold with no call stands: one stored ahead of this change, one of a model turn and one of `reserve_spend`.
7. Until a start clears it, a dead hold still counts and can refuse another run of its scope. A late answer is still stored
   as a late output, and with two workers a long call is still paid twice
   (`241-with-two-workers-a-long-provider-call-is-paid-twice.md`).
8. A hold whose run has no checkpoint entry stands, since nothing names its task. `provider_call` requires that entry
   ahead of its reservation, so only a damaged or edited store holds such a hold. A hold stands too where the entry at the
   checkpoint's id names another run or holds another kind. A checkpoint entry with the right run and kind whose task alone
   was edited is trusted. Two more shapes stand: a hold whose checkpoint names a task with no row, and a hold where an entry
   that the pass reads at the call's position names another task or run or holds another kind. No verb removes a task's row,
   so only a damaged or edited store holds either. The pass settles no hold of this limit, at any charge, and each counts
   against the cap until its rows are repaired.
9. A run's start settles no hold whose correlation id a second hold of the row shares, and a returning call settles a hold
   there only where the first hold under the id equals the one that its own reservation committed (limit 2). `Spend::admit`
   keeps the ids of a row distinct and `Spend::settle` adds no hold, so no path of the kernel writes such a row: only a
   damaged or edited store holds one.

## The sentences this file replaces

In `241-a-dead-run-s-hold-is-left-standing.md`, whose table of what each kill leaves stands:

- The title, "A dead run's hold is left standing". The hold stands until a later start of its scope clears it.
- "A successor asks again under a new run id and a new reservation, and is answered where the cap holds the dead hold and the
  new quote." A successor that the worker starts is answered where the cap holds the new quote and what the pass left: the
  charges, and the holds that stand.
- "At a cap of 356,000, one quote, the successor of a call killed between its hold and its `request` entry is answered
  `Denied(Budget)`, and nothing was sent." This still holds of a host that calls `Kernel::begin_run` and
  `Kernel::provider_call` itself, since neither verb clears a hold. A successor that the worker starts is answered.
- "The change that fixes it is the ticket that clears dead holds or the first verb that moves a task between scopes,
  whichever comes first. That change moves the judge of a guarded spend put with it." The first verb that moves a task
  between scopes owes that fix, since no verb of the kernel changes a task's scope today and a foreign writer alone reaches
  the state. The pass reads the row of the task's own scope, so it reaches a hold on the task's old scope by rule 2 alone,
  from a start of another task there. The reservation's commit and its judge stay as they were.
- "**No stored record pairs a hold with its call.** A hold holds a correlation id, an amount and a time, and a trace entry
  holds no correlation id. So a reader classes a dead call from the trace alone". A provider call's hold names its run and
  position. The sentence stands for a hold with no call.
- "The rule that clears such a hold is a later ticket's, due ahead of the first real provider. It must tell a hold whose
  call was never sent from one whose call may have been billed." This file is that rule.

In `79-spend-is-the-twelfth-record-kind-with-the-code-12.md`:

- "A hold whose run died stays a hold and counts against the cap; a rule that clears a dead run's hold is OQ5's and a later
  ticket's." This file is that rule for a provider call. The first half stands for a model turn's hold and for a hold that no
  start has cleared.
- "A charge above its hold is recorded whole". That stays true of `settle_spend` and of a call's own settle. The pass charges
  at most the hold.

In `79-what-a-verb-puts-notes-trace-entries-and-the-spend-row-and-n.md`: "and the spend row (`reserve_spend` and
`settle_spend`)". The pass puts the spend row too, and it puts no other record.

In `274-the-waking-pass-repeats-a-contended-read.md`, as `288-a-stored-tool-call-whose-job-is-gone-is-served-again.md` amends
it: the list of a waking pass's calls that ends "`jobs` and `begin_run`". `clear_dead_holds` stands behind `begin_run` and
runs once.

In `337-the-limits-of-a-stand-that-ends-by-time.md`: "a hold that a dead run placed stays against its scope's cap, as #72
states it". A provider call's hold stays until a start clears it.

In `473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`: "`liveness::PER_WAKE`, 26" and "26 is a pass
that starts a run: its clock read and the 25 calls of the worker's preparation of the run". The figure is 28: the pass
reads the task and the spend row, so the preparation makes 27 calls. By the code, each hold that names another run adds a
reading of the clock and the reads of its class, also where it then stands. A hold that the pass goes to settle adds a read
of the row, and a commit where it is settled. No run of the simulation makes a provider call, so `PER_WAKE` counts a start
beside no such hold. The largest credits that the file reports for one phase, 750 and 516, were read with the term at 26.

In `500-a-worker-meets-a-task-at-the-restart-bound-and-no-grant-fall.md`: each figure made from `PER_WAKE` at 26. At 28 the
figures follow from the constants of `crates/tod-sim/src/liveness.rs` by the engine's rules:

- A claiming pass of a passed task sends and earns `PER_SEEK + PER_GRANT`, 20. The start behind it sends and earns
  `PER_WAKE` and `PER_UNKNOWN` for each `Unknown` operation, 30 with one and 32 with two. The end sends and earns
  `PER_END`, 1. So a claim is 51 port calls with one such operation and 53 with two.
- A claim with the landed credit alone earns `PER_SEEK + PER_WAKE`, 44. A claim past the 13 of `most_claims` earns that and
  sends 51, so it loses 7, as it did at 26.
- A phase's credit is the landed sum, stopped at 1,200, plus the passed sum. A liveness bound is the plan, 56 port calls for
  each task of the unit rows, plus that credit. The run's cap is 1,200 plus the credits of both phases.

The same rules at 26 give each landed figure. The cases of `engine/tests/passed_tasks.rs` hold the bounds, the cap and the
credits at 28, and the unit row on the kernel's worker in `roles/worker.rs` holds what the worker sends.

| Landed sentence | At 28 |
|---|---|
| "For one `Unknown` operation the claiming pass sends 20 port calls, the start 28 and the end 1: 49, where the landed terms credit 42." | 20, 30 and 1: 51, where the landed terms credit 44 |
| "With two such operations the start sends 30 and the claim 51." | 32 and 53 |
| "`PER_UNKNOWN`, 2: one get and one destination lookup, which the pass that starts the run sends for each `Unknown` operation of the task beside its 26." | beside its 28 |
| "A later start of one claim keeps its 26 in the landed sum." | its 28 |
| "The landed sum holds each 16 and each 26 and has no stop." | each 16 and each 28 |
| "The passed sum holds every credit of a pass on a passed task: the new terms, and with them the 16 of the claiming pass, where that pass was credited it, and the 26 of the start, which leave the landed sum." | the 28 of the start |
| "A bound's text names the ceiling where the landed sum stands above 1,200 at that failure, so a 16 or a 26 that passed it and then moved out leaves no clause." | a 16 or a 28 |
| "A pass on a passed task keeps its 16 or 26 in the landed sum or moves it outside, inside the count of claims and past it, in both phases." | its 16 or 28 |
| "A claim past it gains none of the new terms, and its 16 and 26 stay in the landed sum, inside the ceiling." | its 16 and 28 |
| "With one `Unknown` operation such a claim keeps 42 of its 49 port calls and loses 7." | 44 of its 51, and loses 7 |
| "The start and the end of an admitted claim then put 28 and 1 outside the ceiling with no place in the liveness count." | 30 and 1 |
| "Those of a refused claim keep 26 inside it and lose 3, and the text of the liveness bound names no guard for them." | keep 28, and lose 3 |
| "A claim is then three marked passes of 20, 28 and 1 port calls, a split that the script sets by hand." | 20, 30 and 1 |
| "Six of the eleven also state a bound that holds at a count of 13 alone: 877, 793, 735, 1,428, 693 and the cap of 2,558." | 911, 823, 763, 1,482, 719 and the cap of 2,614 |
| "Over a passed task with one `Unknown` operation and with two, at each of three claims of one hired worker, the claiming step sends 20 port calls, the last four of them the claim's, the starting step 28 and 30 with one lookup an operation, and the ending step one reading of the clock." | the starting step 30 and 32 |
| "The split of 20, 28 and 1 in the scripted rows is set by hand, and the row on the kernel's worker holds it to what the worker sends." | 20, 30 and 1 |

Its tables of the unit rows state such figures too. Each row below quotes the figures of one landed row:

| The unit row | Landed | At 28 |
|---|---|---|
| `a_slot_that_claims_one_passed_task_without_end_ends_at_the_liveness_bound_by_the_guard` | "the 18th claim, at a bound of 877: 56 planned and 821" | the 18th claim, at 911: 56 and 855 |
| `a_claim_of_a_passed_task_that_sends_a_call_more_than_its_credit_ends_at_the_liveness_bound` | "a bound of 793: 56 and 737" | 823: 56 and 767 |
| `claims_of_a_task_with_an_open_row_gain_the_landed_credit_alone` | "168 of credit for 196 port calls and the one ahead of them, and a bound of 224" | 176 for 204, and 232 |
| `a_slot_whose_every_pass_is_credited_behind_two_claims_of_a_passed_task_ends_by_the_ceiling` | "a bound of 1,354: 56 and 1,298" | 1,358: 56 and 1,302 |
| `as_many_claims_of_one_passed_task_as_the_restart_rule_grants_keep_every_credit` | "637 of credit" | 663 |
| `one_claim_more_than_the_restart_rule_grants_keeps_its_landed_credit_and_meets_the_guard` | "679 of credit" | 707 |
| `each_passed_task_has_a_count_of_claims_of_its_own` | "1,274 of credit with no mark, then 1,316" | 1,326, then 1,370 |
| `each_phase_has_a_count_of_claims_of_its_own` | "679 and 637 of credit" | 707 and 663 |
| `a_claim_gains_two_calls_an_unknown_operation_and_the_landed_credit_alone_under_a_slot_s_id` | "49, 51, 49 and 42 of credit" | 51, 53, 51 and 44 |
| `a_second_start_of_one_claim_keeps_its_landed_credit_inside_the_ceiling` | "starts without end, of 28 port calls each and of 26 each"; "48 outside in both; a bound of 468 with no ceiling, and one of 1,304 with the ceiling's clause" | of 30 and of 28; 50 outside, 470 and 1,306 |
| `a_hire_alone_drops_the_claim_that_a_quiet_pass_keeps` | "49 outside behind the quiet pass; behind the hire 20 outside and 26 in the landed sum" | 51; 20 and 28 |
| `a_run_behind_an_ended_one_gains_nothing_from_its_claim` | "49 outside, and 42 in the landed sum" | 51 and 44 |
| `a_start_behind_the_claim_of_an_open_task_is_credited_outside_where_the_task_is_passed` | "16 in the landed sum, 28 and then 29 outside" | 16, 30 and then 31 |
| `an_end_mark_that_holds_both_flags_credits_a_passed_task_s_start_and_drops_its_claim` | "48 outside" | 50 |
| `a_passed_task_behind_an_open_one_in_the_plan_is_credited_by_its_own_rows` | "49 outside, then 42 in the landed sum" | 51, then 44 |
| `a_credit_that_returns_the_landed_sum_to_the_ceiling_leaves_no_clause_in_the_bound_s_text` | "a claim's 16 or a start's 26 that moves out" | a start's 28 |
| `the_text_of_the_run_s_cap_names_the_guard_of_each_phase` | "the cap of 2,558" | 2,614 |
| `a_claim_of_the_kernel_s_worker_earns_its_run_s_calls_and_one_under_the_slot_s_id_its_seek` | "49 of credit for 49 port calls at each claim" | 51 for 51 |
| `a_claim_of_a_task_that_no_planned_row_names_gains_the_landed_credit_alone` | "42 in the landed sum" | 44 |
| `a_worker_s_next_claim_takes_the_place_of_a_claim_that_did_not_end` | "16 in the landed sum and 49 outside" | 16 and 51 |
| `a_claim_of_the_fault_phase_keeps_its_verdict_and_its_place_there_in_the_liveness_phase` | "29 outside for the first and 26 inside for the 14th" | 31 and 28 |
| `a_start_ahead_of_the_loss_leaves_the_next_start_of_its_claim_to_move_outside` | "42 in the landed sum; then 28 outside; then 26 more in the landed sum" | 44; then 30; then 28 |
| `a_claim_of_a_task_whose_rows_are_all_closed_gains_the_landed_credit_alone` | "42 in the landed sum" | 44 |

What that file measured over seeds was read with the term at 26, and this change read none of it again: the rooms under the
liveness bound and the cap, the counts of port calls of whole runs, and the failing line at "174 planned and 426 of credit".
Two of its measured sentences name a figure of the term: "Under a stricter form, in which a claim past the count loses its
16 and 26 as well, those 12 fail and no other verdict moves." and "The first claims beside a rest send up to 12 port calls
more than 49 each." The terms they name are 28 and 51 now.

## Weighed and not built

- **The link as a record of its own** beside the hold, keyed by the hold's correlation id. It leaves the spend record at
  level 1. By an estimate from the core's files, with no build behind it, it takes 100 to 150 changed production lines. It
  moves no judged literal only if the new kind enters at level 1. By `190-each-record-kind-has-its-own-stored-form-level.md`
  the level of the first kind added behind that entry's end event is the decision panel's. It loses the one row of a hold with
  its call: each call leaves a row that no verb removes, and an earlier binary opens a store with rows it cannot read.
- **A clear inside `begin_run` or `provider_call`.** The case
  `acceptance::p5::provider_call_survives_a_kill_ahead_of_each_commit` holds that a successor under these two verbs leaves
  the dead hold standing.

## The cases

Ten cases of `acceptance::p5` in `crates/tod-kernel/tests/acceptance_p5_takeover.rs` drive the pass through workers: one
for each class, one for rule 2 with each class, one for the fence and the row's version, one for a failed pass, one for a
failure at each of seven reads of the pass, one for the cap of limit 4, one for limit 8 and one for the first worker of
limit 2 that settles behind the bound. The seven reads are the spend row, the clock, the old checkpoint, that
checkpoint's task, the `request` entry, the `output` entry and the settle's read of the row. No case fails the read of
the lease's task, of a `fault` entry or of a `late-output` entry. A kill is the store's refusal at a commit boundary, and
the clock is the fixture's. No case checks a hold of the starting run, since that run has made no call when the pass runs.

The module `dead_holds` of the same file holds six more cases, from the ticket's probe:
`a_hold_s_age_runs_from_its_reservation_on_a_row_made_earlier` ages a hold from its own `reserved_at`,
`a_hold_reserved_ahead_of_the_store_s_clock_has_no_age` keeps a hold whose `reserved_at` is later than the clock,
`a_dead_call_of_a_pending_task_stands_at_the_call_bound` keeps the hold of a `Pending` task past the bound,
`a_dead_call_behind_an_answered_one_that_was_never_sent_is_settled_at_nothing` classes a second call by its own position,
`a_pass_makes_no_commit_behind_its_first_refused_one` ends a pass at its first refused commit, and
`a_dead_hold_that_stands_refuses_another_run_of_its_scope` counts a standing dead hold against the cap.

The same module holds three cases from the first review round, each red on the code ahead of its fix:
`a_live_hold_placed_again_under_a_judged_hold_s_id_stands` reaches its state through `settle_spend` and `reserve_spend`
alone. `a_dead_hold_whose_id_a_second_hold_shares_stands_alone` and
`a_hold_whose_checkpoint_id_holds_another_entry_stands_alone` hold limits 9 and 8 over a row and an entry written past the
kernel.

Two more cases of the module hold the two further shapes of limit 8. Each places a valid dead hold behind the damaged one,
asserts that the valid one alone is settled in the same pass, and is red on the code ahead of the change:
`a_hold_whose_owner_task_has_no_row_stands_alone` answers the reads of the owner task as absent, and
`a_hold_whose_call_s_entry_names_another_task_run_or_kind_stands_alone` writes the damaged entry past the kernel, at each of
the ids of the `request`, `output`, `fault` and `late-output` entries in turn.

The second review's two cases stand in the same module. `a_late_provider_settlement_preserves_a_reused_correlation` holds
limit 2 where a successor's start cleared the call's hold and a peer reserved again under its id: the peer's hold stands
behind the call's pre-send cleanup in one leg, and behind its final settlement, on a version-conflict retry, in the other.
`a_lost_reservation_reply_leaves_a_hold_at_the_next_calls_position` walks the second path of limit 4. The commit of a hold
applies and its reply is lost, the run's next call takes the same position and is answered at a cost above that hold, and
the next start charges the hold its own amount.

The modules `dead_holds` and `dead_holds_plants` stand outside every judged prefix, by the ruling of the campaign's lead on
26 December 2026. The per-seed command of issue 239, whose filter is `acceptance::p5::`, selects none of their cases. This
command runs both modules at one seed of that set, 0 to 63, 4294967296 and 18446744073709551615:

```text
TOD_SEED=<n> cargo test -p tod-kernel --test acceptance_p5_takeover -- dead_holds
```

## Rustdoc that this entry holds

The builders' comment check refused three wordings of two doc comments, so this entry holds what they leave out. The doc of
`CALL_BOUND_MS` says how the kernel uses the figure; the rule that binds an adapter stands above, under "The call bound". The
doc of `Hold::call` says that the position identifies the call within its run; limit 4 is the exception, where two holds of
one run name one position.
