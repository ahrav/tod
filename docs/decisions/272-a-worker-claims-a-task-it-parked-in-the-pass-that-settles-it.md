# A worker claims a task it parked in the pass that settles its wait
Area: Worker loop

Ticket 272, an addition under package 5 of the specification of the host's side (#72). Before this change a
task that parked behind a wait ran again only once the lease its park kept had expired. The park stores the task
with its holder, expiry and token as read; a settlement stores it `Pending` with those fields as read; the work
queue `ClaimableFrom` lists a `Pending` task that holds an expiry from one millisecond past it; and the seeking
pass found work through that queue alone. So a worker over a store under the system clock claimed a task whose
wait settled 74 ms behind its park about 30 s behind the park, though `claim` grants the holder's own claim
under its live lease.

**The kept list.** The worker holds one private field beside its claim cursor: the ids of the tasks whose runs
it ended with a committed park, oldest first.

- A task enters the list in the pass whose run ends `EndCause::Parked`, the end of a `Park` step that committed.
  No other end adds a task: a run that ends `Unsettled` adds none, whether its commit applied or not.
- The list holds at most `RunLimits::page` tasks. Where it is full, the task parked first leaves before the new
  one enters, so one seeking pass reads at most one page of kept rows.
- The list is the worker's own memory, as its claim cursor is: a new worker starts with an empty list, nothing
  of it is stored, and it is no parameter of `Worker::new`, of `RunLimits` or of any method.
- A task that this worker parks again while an earlier entry of it still stands is entered twice. That can follow a
  claim of the task through the work queue's page in a pass whose walk kept it, since a grant of the page removes
  no entry. Each grant of the walk removes one entry, and an entry whose row fits the third row of the table below
  leaves at the next seeking pass whose walk reaches it. The list stays within its bound because an entry joins
  only behind the eviction of the oldest one from a full list, and no task is granted twice in one pass because
  the walk and the page each end the pass at their first grant.

**The claim of a kept task.** A seeking pass runs the take-in as before, takes its claim cursor out of the
worker, walks the kept list in its order, and then reads the work queue's page as before. For each kept task the
walk reads the task's row through the kernel's own load and judges it by the pass's one reading of the store's
clock. The worker's identity is the id it minted at `Worker::new`, which its kernel handle carries, and a lease
is live at its expiry, as in `claim`.

| The row | What the walk does |
|---|---|
| holds this worker as `lease_holder`, an expiry at or after the pass's reading, and state `Waiting` | keeps the task and goes on |
| holds this worker as `lease_holder`, an expiry at or after the pass's reading, and state `Pending` | calls `claim`: on a grant the task leaves the list, the walk ends and the pass answers `Claimed` with the worker in the waking phase under the new lease; on `Unavailable` the task stays and the pass ends `Idle`; on any other refusal the task stays and the walk goes on |
| anything else: absent, `Running`, `Done` or `Cancelled`, another holder or none, or an expiry before the pass's reading | removes the task from the list and goes on |
| cannot be read (the load fails) | keeps the task and ends the pass `Idle` |

- The walk calls `claim` only for a row it read as `Pending` under this worker's live lease. `claim` itself
  grants a `Waiting` task to its holder, since the task machine holds the edge from `Waiting` to `Running`, so
  the state check stands in the worker: the walk calls `claim` for no row it read `Waiting`, and a row that left
  `Pending` inside the pass is judged by `claim`'s own read.
- A grant here is the grant of `claim` as it stands: one commit that raises the fencing token, sets a new expiry
  one term ahead and stores the task `Running`. The waking pass that follows is the landed one, so the run starts
  behind `claim`, `reconcile_task` and `wake_context`, in that order, with a fresh wait rule and a fresh run id.
- The seek takes its claim cursor out ahead of the walk. A pass that claims a kept task reads no page and leaves
  no cursor, and a pass that a failed read or an `Unavailable` claim of the walk ends does the same: the next
  seeking pass starts at the first page. That is the landed rule of
  `82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md`, under which a grant, a failed read and a claim
  answered `Unavailable` each end the walk of the cursor.
- An entry leaves for good when it is removed; a later park of the task adds a new one. A `Pending` task whose kept
  lease expired is listed by the work queue from the next millisecond, so a page read of the same or a later pass
  can claim it.
- The cost in port calls: each seeking pass makes one point read of the task's row for each entry its walk
  reaches, ahead of its page read, beside the reads of each `claim` it makes. The walk reaches at most
  `RunLimits::page` entries, and it calls `claim` only for an entry whose row it read `Pending` under this
  worker's live lease; each `claim` makes at most eight plans, and each plan makes one read of the row, at most one
  reading of the store's clock and at most one commit attempt, since a plan that the row's state or lease fields
  refuse ends ahead of both. A grant, a failed read or an `Unavailable` claim ends the walk early. These are
  counts of calls to the record store and state no time.
- An entry leaves the list at the first seeking pass whose walk reads its row in the table's third row: another
  state, another holder or none, or an expiry before the pass's reading, where the expiry is the one that row
  holds. A grant or renewal of the task stores a new expiry, which a park keeps as it read it, so the walk judges
  each entry by the lease its row holds now; until that lease expires the walk calls `claim` for the entry only
  while the pass's reading stands at or before its expiry. A full list still drops its oldest entry, whatever its
  row holds, and a grant of the walk removes the entry it granted.

**What a caller sees.** `Worker::pass` answers `Claimed` in the seeking pass that takes the settling arrival in,
where before it answered `Idle` until the store's clock passed the kept lease's expiry. Behind a completion that
another handle's take-in settled, it answers `Claimed` in the worker's next seeking pass. `WorkerPass`,
`PassKind` and `EndCause` keep their variants, no record, verb or port changes, a park stores what it stored,
and the worker gains no option: every worker claims this way. A caller that steps one worker over one store sees
a parked task's next run start within the passes of one take-in and one wake, not one lease term later, where the
walk reaches its entry and the claim grants it. The walk grants one task a pass, its first entry that a claim
grants: where one take-in settles the waits of two kept tasks, the second waits for the first one's run to end,
as limit 4 states, and an earlier entry's failed read or `Unavailable` claim ends the walk ahead of it, as limit 6
states. A grant starts no run by itself: the waking pass that follows it can still end without one.

**The landed sentences this entry narrows.** Each landed entry and the specification's body keep their bytes.

- `174-one-stored-bit-on-the-task-turns-a-park-behind-a-settlement.md`: "The task is `Pending` at once, so its
  holder may claim it at once, and it is eligible for `next_work` from one millisecond past the stored expiry,
which the park keeps: up to 30,001 ms behind the park". The worker that parked the task now makes the holder's
claim once its walk reaches the task's entry and reads it `Pending` under this worker's live lease, which is the
seeking pass that takes the settlement in or a later one, as the limits below say; the second half stands for
every other worker.
- The specification's named limits (#72): "each park costs the rest of the parker's term". For the worker that
  parked the task a park now costs the passes until the settlement is taken in, and one claim; the rest of the
  term stays the cost in the cases of the limits below, and a grant of the walk whose answer is lost costs a
  fresh term, as limit 6 states.
- `82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`, its list of what survives passes: "In addition
  to the phase, lease, run ID, deadline and unknown-submit count, intake needs each distinct source's page key and
  remaining page budget (or a count still to retry), and retry state for known completions."
  `82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md` added the claim cursor to that list, and the
  kept list is one more item.
- `82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md`: "Each seeking pass reads one page of
  claimable tasks and stops at its first grant." A pass that claims a kept task, or that a kept task's failed read
  or `Unavailable` claim ends, reads no page.

**The limits that stay.**

1. A task parked by a worker that is gone, or that is not stepped, waits for one millisecond past the kept lease's
   expiry, as before. No verb releases a lease.
2. A task that left a full list waits the same way.
3. A park whose step answered `Unavailable` and whose commit applied enters no list and waits the same way. The
   worker cannot tell whether that step committed; adding the task would be safe, since the walk judges the
   stored row, but the list holds the tasks of committed parks. An earlier entry of the same task that still
   stands is judged by its row as every entry is, so the walk can claim such a task under the new lease.
4. A settlement reaches the walk once it is stored, whoever stored it: this worker's take-in, a verb this worker
   relays for a run, or another handle. While the worker holds another run it seeks nothing, so a kept task waits
   for that run's end or for the expiry.
5. The claim is made in the worker's order: a kept task is claimed ahead of the work queue's page, whatever that
   page lists. Nothing here bounds it: a task whose run parks and whose wait settles ahead of each seeking pass is
   claimed at every such pass, and older listed work waits for as long as that goes on. A fairness rule would
   bound it, for one by a count of claims from the kept list in a row behind which a pass claims from the page
   first, or by a claim of a kept task only where its park is older than the page's first listed time. Neither is
   built, and a workload of two tasks, one that parks and wakes in a loop and one that is queued, is the evidence
   that would size it.
6. Under a failed store the walk and the page end the pass at their first failed read or `Unavailable` claim. A
   failed read inside the take-in ends no pass: a failed source page leaves that source for the next take-in and
   the take-in goes on to the next source, and a failed page of due waits ends the take-in's walk of due waits. A
   kept row that cannot be read ends `Idle` each seeking pass whose walk reaches it, until it reads again or the
   worker is replaced, as a first claim page that fails its contract does. A grant of the walk whose answer is
   lost leaves the task `Running` under the new lease and the pass `Idle`; the first seeking pass whose walk reaches
   that row reads it in the table's third row and removes the entry, or a full list drops it first, and the task
   waits for one millisecond past the new lease's expiry.
7. The walk's read and `claim`'s own read are two reads of the task's row. A worker that stalls for more than a
   lease term between them can be granted a task that another worker took over and parked in between, once that
   worker's lease expired: `claim` grants a `Waiting` task whose lease has expired, the kernel's takeover of a
   parked task. The work queue's page holds the same window between its read and `claim`, and
   `27-the-role-steps-share-one-set-of-rules-and-the-pump-is-the-fi.md` records it: "Both halves are changes of
   the kernel's claim and no part of this unit; the kernel's takeover of a parked task stands as it is." A grant
   that requires what its caller read is a change of `claim` for both of its callers.

**The forms weighed.** A park that stores no expiry lets every worker claim at once and needs no memory, but it
changes what #174's entry says a park keeps ("every other field as read, its holder, expiry and token among
them") and what a parked task's lease means to `claim`; it is not taken. A walk that calls `claim` for every kept
task without a read would grant a `Waiting` task, and a walk that reads the store's clock once more costs one
port call a pass; the walk judges by the pass's reading, as the worker's renewal and deadline checks do. A refused
claim keeps the task: a claim of a row
that read `Pending` under this worker's live lease is refused where the row moved inside the pass (`Contended`
past the kernel's plans, or a cancel or a takeover that the next read shows), or where a token or an expiry
cannot rise, and keeping the task costs one read and at most one refused claim for each of its entries in each
seeking pass whose walk reaches it while its row stands `Pending` under this worker's live lease, and loses no
wake. No check removes a task's earlier entry before the task enters again.

**The cases.** Three cases of `crates/tod-kernel/tests/acceptance_p5_loop.rs` hold the change, each with the
store's clock moved by a step drawn from the seed ahead of each pass but the passes a leg places at an expiry or
one millisecond past it, so a count of passes is a count of store time. The fixture's store counts its `get`
calls since the last reading of its clock and panics when the count reaches 65,536, so a walk that reads a kept
row without end fails its case.
`worker_claims_a_task_it_parked_in_the_pass_that_settles_its_wait` counts one pass from a completion's
arrival to the claim, inside the kept lease, with the token raised by one and the passes behind the park `Idle`
while the wait is open; it parks a task `Pending` behind a settlement inside its run and claims it in the next
pass, with the park's answer to the run failed; and it claims a settled task at the kept lease's expiry, where the
work queue does not list it yet, once with the clock held there and once with the clock moved past it right after
the pass's reading. `worker_keeps_a_task_it_parked_across_a_busy_store` holds the failed read, the `Contended`
claim and the grant whose answer is lost, each walk-ended pass with no page read, the lost grant's fresh term, a
`Contended` claim of the task parked first, which holds the greater id, behind which the walk claims the task
parked next, and a full page of refused claims behind a `Waiting` entry, where the next pass reads behind that
page's cursor, and where a failed read, a grant whose answer is lost and a grant each end a pass, after which the
next seeking pass reads the first page; and three settled kept tasks, where the claim of the task parked first is
`Contended`, the pass claims the second, and the next seeking pass claims the first ahead of the third.
`task_outside_its_workers_kept_list_waits_for_the_expiry` holds a list of
one page with one
task more parked, where the task parked first is not the least id and a settled task kept behind a `Waiting` one
is claimed while that one stays kept; a kept task whose lease expired while it stood `Waiting`; a task that
another worker took over behind the expiry, which the walk reads once and claims by no call; and four kept tasks,
the first `Waiting`, the second cancelled, the last two settled, where the walk removes the cancelled entry and
reads it no more, and the `Waiting` one, once its wait settles, is claimed ahead of the task parked last; a park
whose commit applied and whose answer was lost, which enters no list and waits for one millisecond past its expiry;
runs that end `PeerGone`, `AnswerFailed`, `TurnCap` and `LeaseLost`, behind which the first seeking pass reads the
task's row as often as the next one; an entry whose lease expired ahead of a settled one, which the walk claims in
the same pass; and a task claimed through the page behind a `Contended` claim of the walk, with the clock moved
past the kept expiry inside the pass, whose next park enters it a second time: the walk reads its row twice a
pass, one grant removes one entry, and the entry left reads the row `Done` once and leaves; and a settled kept
task one millisecond past its kept expiry, which the page claims, and whose row the first seeking pass behind its
run reads no more.
The leg of a tool wait with no job in
`acceptance::p5::fresh_session_finishes_after_a_worker_kill` asserted that the pass behind the tool's result was
`Idle` while the parked run's lease stood; by the sentence of #174's entry quoted above it now asserts that the
pass claims the task, which stands `Running`.
