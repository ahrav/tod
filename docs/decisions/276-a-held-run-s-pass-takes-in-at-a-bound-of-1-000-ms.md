# A held run's pass takes in at a bound of 1,000 ms
Area: Worker loop

A pass of a held run runs the take-in once its reading of the store's clock stands 1,000 ms or more past the
reading of the worker's last pass that took in, so a held run starves neither the intake nor a source's freshness
(#276). Before this entry the take-in stood in the seeking pass alone: with one worker in a host, a delivery
appended during a held run was stored as an event only after the run ended, a wait's completion or timeout was
settled only after it ended, and a source cursor's last good check stood still, since only a take-in's commit moves
it. In a run of the whole system in one process under the system clock, with a cursor whose staleness bound is
2,000 ms and a run of 8,000 ms, `tod status` named the source stale 4,000 ms into the run and `raise_alerts` stored
a stale alert's note for a live host with a drained spool.

## The rule

The worker keeps one more private value, `taken_at`: the store's clock reading of its last pass that took in. A
seeking pass sets it to its own reading and takes in, as before. A running pass reads the store's clock at its top
and judges the deadline, the renewal and the take-in's turn by that reading. Behind its deadline judgment and its
renewal and ahead of its poll it compares the reading with `taken_at`:

| The running pass | What it does ahead of its poll |
|---|---|
| the reading stands less than 1,000 ms past `taken_at` | nothing more than before, with no added port call |
| the reading stands 1,000 ms or more past it, and the lease's renewal is not left due by this pass | sets `taken_at` to this pass's reading, runs the take-in once, reads the store's clock again and judges the deadline by that second reading |
| the reading stands 1,000 ms or more past it, and the renewal is left due (the store refused it in this pass) | nothing more than before; the next pass judges again |

At or past the deadline by the second reading, the pass ends the run with `Deadline` by the path of the top
judgment: no poll, no relay, one `stop`, and what the take-in committed stays. Where the second reading fails, the
pass answers `Quiet`, polls nothing and keeps its phase, its renewed lease and `taken_at`. A waking pass takes
nothing in; there are at most three of them a wake. A pass that ends the run at its deadline by the top reading
returns ahead of the take-in, and the next pass seeks and takes in.

The take-in is the landed one, called as `Worker::take_in` calls it: every source in order, one page of arrivals a
source, the pending scan, the due waits settled and the walk of open calls. It answers a count and no error, so a
take-in that fails cannot end the pass; `taken_at` is set in every pass that runs it, so a failed take-in is tried
again one bound later and not in every pass. Its commits carry no fence, as a caller's own take-in beside a run
does, which the specification allows: "A seeking pass calls the take-in first, and the caller may call it at any
time, also while a run is in flight" (#72). They run between two relayed requests, so no two verbs of a run overlap
under its lease.

The renewal comes first: a pass whose renewal the store refused as busy or unavailable takes nothing in, and the
pass that renews does. The landed case `renewal_refused_for_now_is_due_again` holds a pass of a refused renewal to
the renewal's commit attempts alone, and it passes unedited.

The bound is the private constant `TAKE_IN_MS`, beside the renewal's constant. It is a working figure with no
measurement behind it, like the specification's C10 figures. It is no field of `RunLimits` and no parameter of any
method: a figure of the caller would need a fourth field and a default for a choice that no criterion asks for.
Three measurements would set it: the cost of one take-in on a deployment's stores, the delay that a deployment
accepts for a delivery behind a held run, and the smallest staleness bound that a deployment registers. The figure
stands under the staleness bound of the run that found the defect (2,000 ms) by more than a step, and it caps the
added load at one take-in a second for each worker that holds a run.

## What the bound gives

A delivery appended to a listed source during a held run is stored as an event by the end of the first running pass
whose reading stands 1,000 ms or more past `taken_at`: within 1,000 ms of store time and one step of the caller
behind the append. Where a pass ends the run ahead of its take-in (at the deadline, or on a cancel or a lost lease
that the renewal reports), the next pass seeks and takes in, so the figure is two steps; each pass whose renewal
the store refused adds one more. A completion or a due deadline of a wait is settled by the same take-in. The
cursor's last good check can be older than that, since the passes between two take-ins also count the waking pass;
the next section gives its bound.

A pass at the bound costs the take-in's port calls beside the relay's. Counted for the record store's port over
in-memory adapters, with a page of 16 rows and the held run's own trigger pending in the source's page: a relayed
read below the bound makes 7 calls, as before; a relayed read at the bound over one source where nothing is new
makes 19, the cursor's commit and the second clock reading among them; each further source where nothing is new
adds 6, and an arrival that the take-in stores and binds adds 10. So a held run adds at most one take-in for each
1,000 ms of store time, whatever the caller's step. Taking in at every pass of a held run would add those calls to
every pass.

## The rule that ties a cursor's staleness bound to the take-in

A host registers a cursor whose `stale_after_ms` stands above 1,000 ms plus three of its longest store times
between two passes of a worker, seeking passes included, plus the longest time one pass spends inside its port
calls. Three, since a waking pass takes nothing in and a pass that ends the run returns ahead of its take-in: a
seeking pass, the waking pass, a first running pass that ends the run, and the next seeking pass. Each further
waking pass behind an unknown submit, at most two a wake, and each pass whose renewal the store refused adds one
more step. Under the specification's C10 (a pass at least every 10,000 ms), with seeking passes at the same rate, a
bound above 31,000 ms plus the longest pass serves, but for unknown submits and refused renewals. The service of
#216 keeps the rule: its bound is 60,000 ms and its longest wait between two passes is 5,000 ms. Where a cursor's
bound lies under the time between two take-ins, the operator's read still names a live host's source stale and
`raise_alerts` stores the note; the operator's read keeps every line.

`70-raise-alerts-records-each-onset-of-stale-intake-and-old-work.md` states that "stale intake holds while
`now - base > stale_after_ms`", with `base` the last good check. That sentence stands. This entry states what it
left unsaid: `base` stood still while a host's one worker held a run, and the rule above ties the bound to the
take-in.

## What a take-in beside a run changes for that run

- The cursor's row moves by one version with a new last good check where nothing is new, and by one more for each
  chunk of arrivals that the take-in stores.
- A completion or a due deadline of one of the running task's own waits is settled: the wait reads `Completed` or
  `TimedOut`, and the settlement sets the task's bit (#174). The task's state, holder, token and expiry stand, and
  the run's next read is served as before. Its park passes while another wait of the task stands `Open`: it then
  stores the task `Pending`, and the worker claims it in its next seeking pass through the kept list of #272. That
  is one more wake of a run behind a settlement it may already have read, the cost that #174's entry names.
- **One relayed verb can now be refused where it passed.** Where the take-in settled the task's last open wait, the
  run's park is refused as `IllegalTransition` and replied `Invalid`, by the landed rule that a park needs an open
  wait (#174's entry: "A park judges its refusals as before, so the bit turns no refusal into `Ok`"). Before this
  entry that park stored `Waiting`, and the settlement came behind it. The same holds where the take-in stores a
  completion ahead of the wait's registration, so that the wait is born `Completed`. A run that reads its waits
  again behind the refusal finds its wait settled and goes on with its work; a peer that ends on the refused park
  leaves its task `Running`, listed one millisecond past its expiry. A caller's own take-in beside a run, which the
  specification allows, had the same effect before this entry.
- The relay's wait rule reloads each wait of the run's set by its key, so a take-in that settles the last open wait
  of the run's set ends the run's read-and-plan state during the run (#72's decision 15), where before it took a
  park or a caller's take-in.
- New arrivals are stored and bound to new tasks, which this worker claims only after its run ends.
- The take-in beside a run replaces the list that `Worker::take_lost` returns, as each take-in does: the list then
  holds the keys of the last take-in beside the run in place of those of the claiming pass's take-in. A caller that
  calls `take_lost` behind every pass reads every key.

## The sentences this entry narrows

Each landed entry and the specification's body keep their bytes; each sentence below holds with the change stated
beside it.

- The specification's decision 4 (#72): "A running pass judges the deadline, renews where a third of the lease term
  has passed on the store's clock since the grant or the last renewal, then relays at most one request." The pass
  now also takes in at the bound, between the renewal and the relay, and a pass that takes in judges the deadline
  once more by a second reading of the store's clock ahead of its poll.
- #82's text: "A waking or running pass never calls it." A running pass calls the take-in at the bound; a waking
  pass still never does.
- The specification's named limits (#72): "A run sees its own tool result or answer only after it parks or after
  the caller runs the take-in." Or after a pass of the run takes in: at most 1,000 ms of store time and one step
  behind the result's arrival.
- `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`: "A pass reads the store's clock once, at its
  top, and judges the deadline and the renewal by that reading". It judges the take-in's turn by that reading too,
  and a running pass that takes in reads the clock once more behind the take-in to judge the deadline ahead of its
  poll.
- `82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`: "In addition to the phase, lease, run ID,
  deadline and unknown-submit count, intake needs each distinct source's page key and remaining page budget (or a
  count still to retry), and retry state for known completions. These survive passes; tallies and replies do not."
  The reading of the last take-in is one more item that survives. The same entry's "renewal and deadline checks
  happen in passes" gains the take-in beside a run.

The sentence that the worker "does one bounded piece of work in a pass" (#72's decision 4 and
`82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`) stands: a pass at the bound makes one take-in
of at most one page a source and one relay, as a seeking pass makes its bounded rounds of intake and claims (#418).

## The forms weighed

Three forms were weighed. (1) The worker's running pass takes in: at every pass, which turned 32 landed cases red in
the ticket's trial, each of which holds a relayed pass to its commits, and costs a take-in's port calls in every
pass; in the pass that renews, which keeps every landed case and gives a bound of a third of the lease term, too
long for the run that found the defect (a run of 8,000 ms holds no renewal); or at a bound of 1,000 ms, which is
taken. (2) The host steps a second worker that seeks while the first holds a run: it holds only until the second
worker claims a task, and then both hold runs; it also changes the records of #216, which fix one worker behind one
step function, and it leaves every other host of a worker unrepaired. (3) The host's step function calls the
worker's take-in beside a held run, which the specification allows: it needs no kernel line, but every host must
carry the timer itself, and no kernel check holds the duty.

The second reading of the clock keeps the specification's P5-END whole: a take-in that carries the store's time to
the deadline is followed by no poll and no relay at or past it. A pass that takes nothing in makes no added port
call.

## The limits that stay

1. The bound holds for a pass, not for a host: a caller whose step is longer than 1,000 ms takes in once a step at
   most, and not in a waking pass or in a pass that ends the run. At the slowest step the specification allows, the
   cursor's check can be 30,000 ms old and more.
2. A pass that blocks inside one port call, a model call or a dispatch among them, holds the take-in for that call's
   length; a second thread or a second worker covers it. The take-in's own time lies between the pass's judgments
   and its relay, under the run's lease, where before this entry the worker held no run while it took in; one
   take-in is at most one page a source. `taken_at` takes the pass's top reading, so a take-in that lasts 1,000 ms
   of store time or more is followed by a take-in in each later pass, one a pass.
3. One take-in stores at most one page of arrivals a source, so a burst behind a held run drains at one page for
   each bound. The due waits and the walk of open calls drain at one page a take-in too, and a completion search
   that resumes leaves the rest of the due page to a later take-in.
4. A park behind a take-in that settled the run's last open wait is refused, as the section above states. A rule
   that would let such a park store `Pending` changes a landed decision of #174 and is no part of this entry.
5. A cursor whose staleness bound lies under the time between two take-ins still reads stale for a live host, and
   nothing clears a stored alert's note: the note records an onset, and the operator's read prints no line for it
   once the condition has ended.
6. The old-work alert: a delivery behind a held run now counts as pending from its take-in, so with one worker its
   old-work onset can fall inside the run, which is true to the fact that its task waits behind the run. A run that
   leaves its own trigger pending for longer than the old-work bound is named old work before and after this entry.
7. Two workers on one store that both hold runs each take in at their own bound; the cursor's version guard and the
   intake's lookup by delivery keep each delivery stored once, as they do for two seeking workers.
8. In a pass that takes nothing in, the renewal's commit attempts between the top judgment and the poll keep their
   gap, as before this entry: the deadline is judged by the top reading alone in that pass.
