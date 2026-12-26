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
- **A failed pass ends no wake.** The pass ends at its first failed read or commit. What it cleared stays cleared, the
  worker drops the error and the run starts. The next start of the scope runs the pass again.
- **The cap of a settle-lost charge.** An answer costs at most its quote, so the cap changes no charge where the entry is
  the call's own. It binds in the fourth limit below.

**The call bound.** `tod_kernel::CALL_BOUND_MS` is 60,000 ms, a working figure with no measurement behind it. It stands
as its own number and is no expression of the lease term. The rule for an adapter: no `forward` outlasts it. The change
that brings the first real adapter sets that adapter's deadline on one call at or under it, or moves the constant with its
cases, and settles whether the kernel is given the value.

## Limits

1. A hold charged whole never passes the cap, and it can stand above what the provider billed.
2. A first worker that settles behind the bound finds no hold and changes nothing. Where its answer cost less than the
   quote, the scope has paid the quote, once. With one worker a store no worker settles behind its own death, so this
   limit binds the change that lets two workers serve one store.
3. A death between the `request` commit and the send reads as end unknown, so a call that was never sent is charged whole
   at the bound.
4. A call refused ahead of its `request` commit whose settle at nothing also fails leaves a linked hold at a position that
   the run's next call takes. The pass charges that hold by the next call's end entry, at most the hold's own amount.
5. A hold is cleared at a run's start alone. A scope with no later start keeps an end-unknown hold of a finished task.
6. A hold with no call stands: one stored ahead of this change, one of a model turn and one of `reserve_spend`.
7. Until a start clears it, a dead hold still counts and can refuse another run of its scope. A late answer is still stored
   as a late output, and with two workers a long call is still paid twice
   (`241-with-two-workers-a-long-provider-call-is-paid-twice.md`).
8. A hold whose run has no checkpoint entry stands, since nothing names its task. `provider_call` requires that entry
   ahead of its reservation, so only a damaged or edited store holds such a hold.

## The sentences this file replaces

In `241-a-dead-run-s-hold-is-left-standing.md`, whose table of what each kill leaves stands:

- The title, "A dead run's hold is left standing". The hold stands until a later start of its scope clears it.
- "At a cap of 356,000, one quote, the successor of a call killed between its hold and its `request` entry is answered
  `Denied(Budget)`, and nothing was sent." This still holds of a host that calls `Kernel::begin_run` and
  `Kernel::provider_call` itself, since neither verb clears a hold. A successor that the worker starts is answered.
- "The change that fixes it is the ticket that clears dead holds or the first verb that moves a task between scopes,
  whichever comes first. That change moves the judge of a guarded spend put with it." The first verb that moves a task
  between scopes owes that fix. The pass reads the row of the task's own scope, so it reaches a hold on the task's old
  scope by rule 2 alone, from a start of another task there. The reservation's commit and its judge stay as they were.
- "**No stored record pairs a hold with its call.** A hold holds a correlation id, an amount and a time, and a trace entry
  holds no correlation id. So a reader classes a dead call from the trace alone". A provider call's hold names its run and
  position. The sentence stands for a hold with no call.
- "The rule that clears such a hold is a later ticket's, due ahead of the first real provider. It must tell a hold whose
  call was never sent from one whose call may have been billed." This file is that rule.

In `473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`: "`liveness::PER_WAKE`, 26" and "26 is a pass
that starts a run: its clock read and the 25 calls of the worker's preparation of the run". The figure is 28: the pass
reads the task and the spend row, so the preparation makes 27 calls. Each dead hold adds the reads of its class and its
settle, and no run of the simulation makes a provider call.

## Weighed and not built

- **The link as a record of its own** beside the hold, keyed by the hold's correlation id. It leaves the spend record at
  level 1. By an estimate from the core's files, with no build behind it, it takes 100 to 150 changed production lines. It
  moves no judged literal only if the new kind enters at level 1, which
  `190-each-record-kind-has-its-own-stored-form-level.md` leaves to the decision panel. It loses the one row of a hold with
  its call: each call leaves a row that no verb removes, and an earlier binary opens a store with rows it cannot read.
- **A clear inside `begin_run` or `provider_call`.** The case
  `acceptance::p5::provider_call_survives_a_kill_ahead_of_each_commit` holds that a successor under these two verbs leaves
  the dead hold standing.

## The cases

Seven cases of `acceptance::p5` in `crates/tod-kernel/tests/acceptance_p5_takeover.rs` drive the pass through workers: one
for each class, one for rule 2, one for the fence and the row's version, one for a failed pass and one for the cap of
limit 4. A kill is the store's refusal at a commit boundary, and the clock is the fixture's.
