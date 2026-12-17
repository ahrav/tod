# A stored tool call whose job is gone is served again
Area: Kernel verbs

Ticket 288, an addition under package 5 of the specification of the host's side (#72), behind the landed units
#77, #81, #82 and #84. `run_tool` commits the task's row, the call's open wait and its call note, and then submits
the job to the sandbox. Two states leave that wait open with no job to serve it. A host can die between the
commit and the submit, and the next holder's waking pass reads the job `Gone`, stores that probe in the run's
checkpoint and acts on none. A task can park while the sandbox holds no job for its call: the workspace ships the
compute and sandbox ports in memory alone, so a host restart loses each job and each instance, and a first submit
answered with an unknown outcome that accepted nothing leaves the same state with no restart. A `Waiting` task
holds no entry of the work queue, and the take-in visits an open wait only at its deadline. In both states the
task was held until the wait's deadline, one sandbox term of 3,600,000 ms, since a finish beside an open wait is
refused. From this change the kernel serves such a call again, in the waking pass and in a walk of the take-in.
No port gains a method, no record's stored form changes, no verb's signature changes and no public item is added.

**The rule.** One rule serves again an open tool call whose job a probe has just read `Gone`. It reads
`Compute::held` of the wait's task and looks for the instance whose limit equals the wait's deadline, which is the
limit of the call's own instance, since `run_tool` stores that limit as the deadline.

| What the rule finds | What it does |
|---|---|
| such an instance stands, its limit lies after the store's clock, and the blob store of the wait's compartment holds the call's command under the hash its call note holds | one submit of that command to that instance under the wait's correlation id; whatever the sandbox answers, the wait stays `Open` |
| such an instance stands at or past its limit by the store's clock, or the blob store holds no command | nothing: no submit, and the wait stays `Open` for the timeout at its deadline |
| the task holds no instance whose limit is the wait's deadline, and no stored completion of the wait stands pending | the wait is cancelled; nothing is submitted |
| the task holds no such instance, and a stored completion of the wait stands pending | nothing: the take-in settles the wait with that completion |
| a read of the instances, of the command, of the clock or of the stored completions fails | the error is returned; nothing is submitted and nothing is cancelled |

- Behind `New` the job runs and its result settles the wait. Behind `Duplicate` a submit of an earlier holder was
  accepted first. Behind `Refused`, `Unavailable`, an unknown outcome or a kind the kernel does not know, a later
  pass serves the call again where its job still reads `Gone`.
- The repeat keeps the stored id and the stored command, and names the task's instance of the wait's limit. The
  sandbox accepts an id once across instances, so a repeat starts no second job, and a job that an earlier submit
  started answers `Duplicate`. That holds where every worker submits and probes through one sandbox authority with
  one history of accepted ids, and reads one compute authority's `held`, as limit 10 states; the port's repeat rule
  holds within the acceptance history of one adapter value.
- The rule cancels in one state only, the one in which the sandbox can accept no later submit of the call. With
  no instance of the wait's limit, the call's instance was released or has ended, and the sandbox refuses a submit
  to such an instance where its id was never accepted. So a cancel cannot race a first submit that a stalled
  earlier holder still has under way: that submit names the lost instance and is refused. Where the id was
  accepted before the instance was lost, the job was lost with it.
- The search for a stored completion is the one the due walk makes ahead of a timeout: the wait's stored pending
  events, read to their end through the kernel's search `completion_of`. A failed read of the instances is never
  read as no instance, and it cancels nothing.
- A cancelled wait is `Cancelled`, the state a run already reads behind a refused first submit. A run may make the
  call again as a new call with a new id, which finds or provisions an instance as every call does.

**In the waking pass.** Behind its read of the task's jobs, where a report reads `Gone`, the waking pass calls the
crate-private `Kernel::serve_gone` under its lease and then reads the jobs again, so the run's checkpoint holds the
probes behind the repeat. With no `Gone` report the pass makes no added call.

- For each `Gone` report `serve_gone` loads the wait and goes on only where it reads `Open`, then applies the rule.
  Its cancel is `run_tool`'s own `cancel_call`, which judges the lease as `renew` does and commits under the lease's
  fence; that function keeps its bytes.
- Any error of `serve_gone` ends the wake as an error of the jobs read does: `NotStarted`, with no run submitted
  and no checkpoint stored. `serve_gone` checks no lease ahead of a repeat. A holder whose lease was taken over
  cancels nothing, since the cancel refuses its lease, and starts no run, since `begin_run` refuses it; a repeat it
  makes keeps the call's id and starts no second job.
- A report that reads `Live` or `Unknown` is left as it is.

**The walk over the open calls of parked tasks.** The take-in gains one step behind its due walk. While a walk is
under way, each take-in reads one page (`RunLimits::page`) of the open waits whose deadline lies at most one
sandbox term past the store's clock, in deadline order, through the due index that the due walk reads
(`records_due` of `DueIndex::OpenWaitDeadline` with the later bound). Every open tool wait lies inside that bound,
since its deadline is its instance's limit. The worker keeps the walk's cursor and the store time from which the
next walk may start; a new worker starts its first walk in its first take-in. A page shorter than the page limit
ends a walk, and the next walk starts once one period has passed since that page's clock reading.

- For each wait of a page, in order, the crate-private `Kernel::serve_parked` reads the wait's task row and goes on
  only where it reads `Waiting`; it derives the tool-call note's id and goes on only where that note stands; it
  probes the job; where the probe reads `Gone` it reads the wait again and goes on only where it reads `Open`; and
  it then applies the rule with the note's command hash. A wait of a task in another state, a wait with no
  tool-call note, a job that reads `Live` or `Unknown` and a wait that left `Open` are left as they are, and of these
  only a parked tool call is probed.
- A task that is `Running` or `Pending` is left to its own next waking pass. A call between its commit and its
  submit belongs to a task that is `Running` under the calling holder's lease, so the walk meets such a call only
  where that holder stalled past its lease and a later holder parked the task. There the rule's repeat makes the
  stalled submit a duplicate, and its cancel is made only where that submit is refused. A task that woke behind the
  walk's probe may still get the walk's repeat, which keeps the call's id. It gets the walk's cancel only where it
  stands `Waiting` again when the cancel plans, as behind a run that parked once more, and there the call's
  instance stays lost, since an ended or released instance does not come back. A wait
  that leaves `Open` behind the walk's second read, as by its task's cancel, may still get the repeat: the job runs
  under the call's id and its result settles nothing, as behind `run_tool`'s own submit.
- The walk holds no lease. Its cancel is the crate-private `Kernel::cancel_parked` beside `run_tool`'s: one commit
  with no fence that puts the wait `Cancelled` under the version read and the task `Pending` under the version
  read, as a completion and a timeout put a parked task. It is made only where, in its own plan, the wait still
  reads `Open` and the task's row still reads `Waiting`; a task that woke meanwhile ends it with no commit, and a row
  that moved makes it plan again.
- A call whose serve fails (a read of its rows, of the instances, of the command, of the clock or of the stored
  completions, or the cancel's commit) is passed: the error is dropped, the cursor moves behind its row, and the
  walk goes on, as the due walk goes on behind a failed settle. The next walk meets the call again. A failed read
  of a page, or of the clock, ends that take-in's part of the walk with the cursor where it stood, and the next
  take-in reads that page again.
- The task of a cancelled wait is `Pending` under the lease that its park kept. It is claimed as any such task: by
  the worker that parked it, in its next seeking pass, or by another worker one millisecond past that lease's
  expiry.

**The period and what a walk costs.** The period is one named constant of the worker, `WALK_PERIOD_MS`, equal to
the lease term: 30,000 ms of store time. A parked task is run again only once its kept lease has expired or its
parker claims it, so a shorter period would find an unserved call sooner than another worker can wake its task; no
measurement stands behind the figure. A take-in in which no walk is due makes one read of the store's clock more
than before and no other call. A walk makes one page read of the due index for each page of open waits inside the
bound; for each of those waits one point read of its task's row; for each wait of a parked task one point read of
a note; and for each parked tool call one probe of the sandbox. A call that reads `Gone` costs one point read of its
wait and one read of the instances. Where an instance of its limit stands it then costs one clock read, and where
that limit lies after the clock one blob read and one submit. Where none stands it costs one search of the wait's
stored pending events and, where the wait is cancelled, two point reads and one commit. So the cost in calls of the
sandbox port is one probe for each parked tool call in each period and one submit for each repeat, for each worker
that takes in. A call that the sandbox does not take is submitted once in each period, by each worker, until its
deadline.

**What a run and a caller see.** A run that wakes beside a call the waking pass served again reads the call's wait
`Open` and its job `Live` in its checkpoint, parks, and is woken by the result. A run that wakes beside a cancelled
call reads the wait `Cancelled` and decides: the landed rule lets it make the call again as a new call. A parked
task whose call the walk cancelled becomes `Pending` and is run again. `Worker::pass`, `WorkerPass`, `PassKind`,
`EndCause` and `TakeIn` keep their variants and fields. A run's own second call stays what it is: a run that makes
its tool call again beside an open first wait gets a second wait, and its finish is refused while the first stands
open. This change closes the two states that sent a run there: behind a waking pass, a call whose job read gone has
its job accepted or its wait cancelled, wherever the sandbox took the repeat. A run still wakes beside an open wait
with no job in the states of limits 1, 2, 4 and 5 below.

**The landed sentences this entry narrows.** Each landed entry and the specification's body keep their bytes.

- `81-run-tool-and-ask-person-have-bodies-and-jobs-and-job-log-joi.md`: "A report's presence is one probe's answer
  and settles no wait: a call whose wait is `Open` is not made again, whatever its probe reads". A run makes no
  such call again, as before. The kernel submits it again under its own id where its probe reads `Gone`, and
  cancels its wait where the task holds no instance of the wait's limit and no stored completion stands pending.
- `81-a-refused-or-unavailable-submit-is-a-second-writer-of-cancel.md`: "Probes settle no wait: a call whose wait
  is `Open` is not made again, whatever the probe of its job reads", narrowed as the sentence above; and that
  entry's account of who calls the cancel and of its fence, "For an `Open` wait of the lease's task the cancel
  judges the lease as `renew` does and makes one commit that puts the wait `Cancelled` under the version its load
  returned". The waking pass is a further caller of that fenced cancel, and the walk is a writer of `Cancelled`
  with no fence, for a parked task alone.
- `77-the-sandbox-runs-jobs-on-compute-instances-and-declares-reco.md`: "a retry of a submit whose reply was lost
  or timed out keeps its id", and "once that instance was released or its backend ended it, the submit is refused
  where its id was never accepted, and an id accepted before answers `Duplicate` on any instance". Both stand. The
  first is the ground of the repeat, which the kernel now makes; the second is the ground of the cancel.
- The specification (#72): "no probe settles a wait" and "A run follows one rule: a call whose wait is `Open` is
  not made again" (#72:129). A probe still settles no wait by itself and a run still follows that rule; the kernel
  now submits a call again, or cancels its wait, behind a probe that reads `Gone`. P5-JOB's falsifier "a second
  submit for a wait that is `Open`" (#72:214) now reads: a second accepted submit for one stored call, or a submit
  of a stored call under an id other than its wait's. The first leg of a worker's death, "A tool wait with no job,
  shown by the sandbox's log: the finish is refused before the sandbox's limit, and after it the wait times out,
  the call is made again and the task ends `Done`" (#72:178), now shows the repeat ahead of the timeout: the fresh
  run's checkpoint lists the job `Live`, the waking pass made one repeat under the stored id, answered `New`, and
  behind the timeout and the new call the sandbox saw three submits.
- The take-in's steps, in the specification, "Then each due wait that `next_work` lists is settled with its listed
  offer, and with the timeout only where a completion offer answers that the event is absent, uncorrelated or
  another task's" (#72:114), and in `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md`, "Then the
  due walk reads one page of `DueIndex::OpenWaitDeadline` at the worker's page limit through `due_page` and settles
  each wait of it". The walk is one more step behind the due walk.

**The limits that stay.**

1. A probe that reads `Unknown` serves nothing. While the sandbox is out of reach, an unserved call stays as it
   is, in the waking pass and in the walk.
2. A repeat that the sandbox did not take (refused, unavailable, or of unknown outcome with nothing accepted) leaves
   the wait open with no job. The next walk, or the task's next waking pass, submits it again; until then a run
   that wakes beside it reads the job `Gone`. A call that the sandbox refuses every time, as one whose stored
   command it does not accept, is submitted once a period by each worker until its deadline.
3. A parked call is found by the next walk: up to one period, and one page of open waits for each take-in of a
   walk, after its job was lost. A call whose serve failed in a walk waits for the next walk as well. Its task then
   runs once its kept lease has expired or its parker claims it.
4. A call whose instance ends while its run is in flight is found by no pass of that run. The walk finds it once
   the task has parked, and the next waking pass otherwise.
5. Three calls are left to the timeout at the wait's deadline: one whose command the blob store no longer holds;
   one whose instance stands at or past its limit; and one whose id the sandbox accepted on an instance that has
   ended while the task holds another instance of the same limit, so that every repeat answers `Duplicate` and the
   job reads gone. The kernel reaches the last only where two instances of one task share a limit. An instance that
   has ended at its limit and that `held` no longer lists is a lost instance to the rule: its call's wait is
   cancelled where a walk or a waking pass meets it ahead of the due walk's timeout, so a wait at or past its
   deadline ends `Cancelled` or `TimedOut` by which pass comes first.
6. Each worker walks on its own count of store time, so two workers probe each parked call twice in a period. Two
   walks that meet at one call submit twice, and the second submit answers `Duplicate`; two cancels of one wait
   commit once.
7. The walk cancels with no fence. It writes a parked task's row as a settlement does, and a row that moved makes
   it plan again.
8. The rule's cancel is held behind a stored completion alone. A result that the intake has not stored yet, as one
   that stands in the source behind a backlog, does not hold it: its wait is cancelled, the result then ends
   `Handled` with no row changed, and the run makes the call a second time. This needs the call's instance to be
   lost while the result is still under way to the store. The same holds for a result that another worker stores
   between the rule's search and its cancel's commit.
9. Over adapters that lose every job and instance at a restart, as the workspace's in-memory ones do, the restarted
   host's first walk cancels each parked tool call, one page of open waits a take-in, and each task that was running
   has its calls cancelled at its next wake. The run reads the cancel; what it loses is the work of the job that was
   running.
10. Every worker that takes in over one store must reach the same sandbox and compute authority. A worker whose
    adapters are another backend, as a second process over the workspace's in-memory adapters is, reads every
    other worker's parked call as gone with no instance and cancels its wait, at its first take-in and in each
    period; in its waking pass it does the same for a task it took over. Before this change such a worker read the
    probes and acted on none. The first deployment runs one serving process for a store, and no code of this
    change guards the condition.
11. While the read of the instances keeps failing in a waking pass, a task with a gone call starts no run: one wake
    ends `NotStarted` for each lease term, until the read succeeds or the wait leaves `Open`. Before this change the
    run started and read the job `Gone`. Each such wake's claim counts toward the restart bound, since no step
    commits between the grants: after `RESTART_BOUND` grants `claim` answers `RestartBound`, as for a task whose
    wakes end `NotStarted` by any other cause, and the task then stands at the bound as
    `215-claim-refuses-a-task-at-the-restart-bound.md` states.
12. The kernel still releases no instance, and a call made again behind a cancel provisions anew where `held` lists
    none.

**What this change leaves.** A line of the status command for a task held behind an unserved call. Durable adapters
of the sandbox and compute ports, and what they must keep for the repeat to be safe across a restart: the accepted
ids, so that a submit under one answers `Duplicate` through any adapter value, and a `held` that lists every live
instance of a task at each read, since the rule reads a missing instance as a lost one. A probe of `Unknown` that
lasts. A second call by the run beside an open first wait, which stays refused at the finish. The walk's period as
a setting. A cancel of a call whose accepted id's job is gone beside a second instance of the same limit.

**The forms weighed.** A run's own second call beside an open first wait cannot finish, and the sandbox port
already makes a repeat under one id safe, so the kernel repeats the stored call and every worker makes the repeat.
A call whose instance is gone is cancelled at once: the form that leaves its wait open until its deadline, up to a
sandbox term, holds a wait that nothing can complete, and over the in-memory adapters every restart is that state.
Two wider forms of the cancel were built first: one that also cancelled behind a refused or unavailable repeat and
for an instance at its limit, under which a stalled holder's late submit and the run's new call could run two jobs
for one call, and one that also cancelled behind a `Duplicate` whose job reads gone. The rule makes the due walk's
search ahead of its cancel, so no result that stands stored is lost to a cancel. The walk stands in the take-in and
reads the due index with a later bound, since the take-in is the one path that reads open waits with no event and
the due index is the one index over all open waits; a form that claimed each parked task and let its waking pass
serve the call would start a run for every repeat and could act only once the kept lease had expired. The walk's
cancel is a function of its own, since a form in which `run_tool`'s cancel took an optional lease rewrote the
fenced branch that landed cases hold. A walk that stood at a row whose serve failed would probe it in every
take-in and reach no wait behind it. A lease check ahead of a repeat closed no state: the cancel judges the lease
itself, `begin_run` refuses a lease that was taken over, and a repeat keeps the call's id on either side of a
takeover.

**The cases.** Thirteen cases under `acceptance::p5::` in `crates/tod-kernel/tests/acceptance_p5_takeover.rs` hold
the change, over that file's fixture with the store's clock set by each case. Six start from a call whose commit
landed and whose submit failed behind a dead holder, and step a fresh worker through its claim and its waking pass:
`waking_pass_submits_a_stored_tool_call_whose_job_is_gone`, `repeat_answered_duplicate_starts_no_second_job`,
`repeat_that_the_sandbox_did_not_take_leaves_the_wait_open`,
`stored_call_with_no_live_instance_of_its_limit_is_cancelled`,
`failed_instance_read_ends_the_wake_with_no_submit_and_no_cancel` and
`wait_settled_behind_the_probe_is_not_submitted`. Seven start from a run that called its tool and parked, and step a
worker's take-in: `restarted_host_cancels_a_parked_call_and_the_task_finishes`,
`next_walk_submits_a_parked_call_whose_first_submit_was_lost`,
`walk_leaves_running_tasks_other_waits_and_live_jobs`,
`walk_serves_nothing_for_a_task_or_a_wait_that_moved_behind_the_probe`,
`walk_reads_a_page_a_take_in_and_reaches_a_call_behind_the_first`, `failed_instance_read_in_a_walk_cancels_nothing`
and `walk_leaves_a_lost_call_whose_completion_stands_stored`. Beside the legs of the ticket's table, the cases hold
a task with three calls whose two gone calls each get one repeat, a failed clock read and a failed read of the
command behind the instances, each of which ends the wake, a late submit of a stalled holder behind each cancel that
the sandbox refuses, a task that woke by the settlement of its other wait inside the walk's probe, a claim that
commits at the walk's cancel and wins, and a failed read of the stored completions that cancels nothing. Four landed
cases hold rewritten expectations: the leg of a tool wait with no job in
`acceptance::p5::fresh_session_finishes_after_a_worker_kill`, whose fresh run's checkpoint lists the job `Live`
behind one repeat answered `New` and whose sandbox saw three submits in all; the leg of a failed claim page in
`acceptance::p5::poll_and_claim_faults_keep_or_end_the_work`, whose fault is armed for the third read of a due index
in the worker's first seeking pass, since the walk's page read stands between the due walk's and the claim page's;
and the store wrapper of `crates/tod-kernel/tests/worker_inbox.rs` that
`a_due_page_outside_the_ports_contract_settles_nothing_and_keeps_the_cursor` and
`a_failed_due_walk_keeps_the_observed_completion` share, which bends and logs the reads of the open waits' due index
whose bound is the store's clock, the due walk's, and passes the walk's reads on.
