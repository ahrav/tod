# The waking pass cancels a gone call only where the worker has nothing unread
Area: Worker loop

This entry amends the waking pass's cancel of `288-a-stored-tool-call-whose-job-is-gone-is-served-again.md`. It puts the test
that `492-the-walk-of-open-calls-cancels-a-gone-call-only-behind-every.md` gave the walk of open calls at a second place. A
tool call waits for its result, a delivery of the intake. Since entry 492 the walk cancels the wait of a gone call only behind
every delivery that stood unread at its first sight of the call. The waking pass of the call's task still cancelled at once.
So a result that stood unread in a source when the worker claimed the task was lost: the wait was cancelled, a later take-in
stored the result against the cancelled wait, and the run could make the call again.

An outside measurement of 24 December 2026 read that loss in runs with no fault. It ran a scratch case of the deterministic
simulation on its in-memory ports, on the default branch at `e1aab2901b0c` with the kernel change of entry 492 laid as a diff:
one run a seed over seeds 0 to 65,535, at a page of 1. Pages of 2, 4 and 8 were not run. 6,388 of the 65,536 runs lose a
delivered result. 8,652 of the runs hold no fault word, and 1,152 of those lose a delivered result, each by the waking pass's
cancel alone. The count of jobs and of sources in a run is not recorded.

The *waking pass* is `Worker::prepare` in `crates/tod-kernel/src/worker/mod.rs`. A *gone call* is an open tool call whose job a
probe reads `Gone`. Its cancel is *in question* where `serve_call` in `crates/tod-kernel/src/tools/mod.rs` calls its cancel
closure: no instance of the wait's limit stands, and no stored completion answers the wait. The worker is *clear* where
`is_clear` holds over `last_positions`, both in `crates/tod-kernel/src/worker/inbox.rs`: every source of the worker has an entry
in `reached` at or past the position that `Intake::last` answers for it.

## The rule

1. *The cancel.* Where a gone call's cancel is in question in a waking pass, `serve_gone` cancels only where the worker is clear
   at that point. Else it attempts no cancel: the wait stays `Open`, `serve_gone` answers `true` as before, and the run begins
   with the job reported `Gone` beside its open wait. The walk makes the same test for a row that it has not kept, through the
   same two functions, so no second way to ask a source's newest position is added.
2. *Where the ask is made.* The ask is made only where the cancel is in question, at most once for each such call. A wake that
   finds an instance of the wait's limit or a stored completion of the wait asks nothing for that call. The tools module reads no
   state of the worker: `prepare` hands `serve_gone` a closure, and the sources are asked when `serve_gone` calls it. The
   cancels of `run_tool` and of the walk stay as they are.
3. *A failed ask and a source not yet read each hold the cancel.* An error of `Intake::last` reads as not clear, and so does a
   source with no entry in `reached`. A failed ask holds the due walk's timeout and the walk's cancel in the same way (entries
   480 and 492). A worker with no source is clear, as read from the code.
4. *No note is kept.* `noted` gains no entry at a wake. A kept wait is served for a parked task alone (`serve_parked`), and the
   task of a waking pass runs.
5. *What ends the call then.* Three of the four ends are landed rules.
   - Its result, taken in by a later take-in, settles the wait `Completed`.
   - With no result, the walk cancels it under its own hold once the run has parked, outside the states that "The limits" names in
     the bullets on the store's pause and on a failing ask. By a note that it took ahead of the wake, the walk can also cancel a
     call whose result stands unread, as the bullet on a kept wait has it.
   - At its deadline the due walk times it out, as entry 480 has it, outside the two states named under "The limits", in the
     bullet on a failing ask.
   - A later wake cancels it where the worker is then clear. This end is the rule of this entry at a later pass.

A call whose instance ended at its limit, the instant of the wait's deadline, can so end `TimedOut` where the waking pass
before this entry cancelled it. Which of the two it met already rested on which pass came first.

## What a run sees

A run that begins beside the open wait of a gone call is a state that entry 288 names, in its limit 13 and under "What a run and
a caller see". The run "reads the job `Gone`" and its wait `Open`. It can park, and "its finish is refused while the first stands
open". This entry adds runs to that state and adds no state. At each end of the call the run sees what entry 288 has:

- `Completed`: a parked run "is woken by the result", and it reads the wait `Completed`.
- `Cancelled`, by the walk: the parked task "becomes `Pending` and is run again". By a later wake, the run begins beside the
  cancelled call. In both the run "reads the wait `Cancelled` and decides: the landed rule lets it make the call again as a new
  call".
- `TimedOut`: "the wait times out, the call is made again and the task ends `Done`", as entry 288 quotes the specification.

A take-in beside the run can store `Completed` or `TimedOut` while the run is under way. The run's next read shows it. Where it
was the task's last open wait, "the run's park is refused as `IllegalTransition` and replied `Invalid`", as
`276-a-held-run-s-pass-takes-in-at-a-bound-of-1-000-ms.md` has it. Behind a wake that cancelled the call, the park of a task with
no other open wait was refused as well.

## The form weighed first

The form weighed first kept a note at the wake, as the walk does at its first gone sight. It does not fit, for three reasons.

- The service of kept waits serves a parked task alone, and it drops the note ahead of its serve. The task of a waking pass
  runs, so a note that the take reaches while the run is under way would leave with nothing done.
- Where the walk holds no note of the call from before the wake, a note kept at the wake moves the time of the cancel and changes
  no end of the call: behind a park the walk meets the call and takes its own note. Where the walk holds one, it serves the call
  by that note.
- `Worker::wake` and `Worker::prepare` take `&self`. A note would change both landed signatures to `&mut self`.

## What the rule costs

Each row of this section and the next is read from the code, and no figure stands behind it, unless the row says that it is
measured. A measured row is an outside measurement of 24 December 2026. It names its tree and its setting, it shows what its own
runs read, and it bounds nothing beyond them.

- *The calls.* An ask calls `Intake::last` once for each source with an entry in `reached`. A failed call also reads the store's
  clock and stores its failure on the source's cursor where no newer check or failure stands there. No waking pass wrote that
  row before. `intake_health`, and the kernel's `status` through it, read the failure until the source's next good check, as
  limit (b) of entry 480 has it.
- *Measured, on a scratch form of the rule:* with no result, the cancel moves from the waking pass to the walk at 0.99 port
  calls more a job in the mean. The runs are the deterministic simulation on its in-memory ports, on the default branch at
  `98e5ea07f21d` with the kernel change of entry 492 laid as a diff, without and with the scratch form: one run a seed over
  seeds 0 to 65,535, at a page of 1. The scene is a gone call with no result. The figure is the mean difference of the
  simulation's count of port calls over the whole run, all ports together, a job, over the 63,954 runs that pass on both trees
  with an equal count of dropped jobs (154,090 jobs). Beside it stand 0.05 passes more a job. A split by port and the count of
  sources are not recorded.
- *A held call's second reads.* `serve_gone` answers `true`, so `prepare` reads the task's jobs again, as before this entry. The
  wait of a held call is still `Open`, so that read loads the call's note again and, where the note matches the wait, probes the
  sandbox for the call once more. The run's checkpoint then reads the wait and the note again. A cancelled call was in neither
  read. A held cancel makes none of the reads of `cancel_call` and no commit.
- *A later cancel.* Where the wake holds the cancel and no result comes, the cancel moves to the walk, which serves a parked task
  alone. The task makes one run more, up to its park. The walk reads one page of open waits a take-in. A walk under way that has
  passed the call's wait first reads its remaining pages. The next walk starts once one period has passed since the clock reading
  of the last of them, and it reaches the call in as many take-ins as it has pages up to it. Each take-in can come one idle
  period later where the service's loop rests. This bounds the take-in whose page lists the call. The cancel comes there where
  the worker is clear, and else at a later take-in. For such a call the walk reads the task, the note, the wait, the instances and
  the stored completions, probes the sandbox and asks `last`. The walk listed no call that a wake had cancelled.
- *Measured, through the service's entry* with a child-process runner and both stores on disk. The trees are the default branch
  at `7ca134c7b9d6`, the base, and the same commit with this entry's production change as it stood at `7328ccc0`. The production
  statements that land with this entry equal that change. The rows ran on one host beside other load, so no figure is a time.
  - *The result unread at the task's wake:* five trials a tree. The base cancels the call in 5 of 5, and the change ends it
    `Completed` in 5 of 5. This row reports the stored wait state. It does not report what the task's next run read.
  - *No result:* two trials at one host wait and one at the service's own period. The change cancels the call one period of the
    walk behind the wake, 30.0 s of store time, about 59 minutes ahead of the wait's deadline.
  - *A sweep:* 18 rows over 10,400 seeds read equal lines on both trees, with 0 failing seeds.
  - *A pause told between the claim and the waking pass:* three trials a tree with the result unread. The base cancels the call
    under the pause in 3 of 3. The change leaves it `Open`, and the run behind the resume reads it `Completed`, in 3 of 3. With
    no result, two trials: the change cancels at the walk's lap. The row as it reached this entry does not say on which side of
    the resume that lap stood. The limit "The store's pause" below is read from the code: the walk visits no call under a pause.
  - *A pause that stands before the task is claimed,* on a scratch form of the rule in place of this entry's change: three
    trials a tree, and nothing differs. No waking pass runs, and the call ends `Completed` on both.
  - *A result that arrives behind the wake,* on a scratch form of the rule: at 3.5 s behind the wake, three trials a tree,
    `Cancelled` on the base and `Completed` on the scratch form in 3 of 3. At 35.5 s, behind the walk's lap of 30 s of store
    time, two trials a tree, `Cancelled` on both.
  - *Unmeasured:* a pause told inside the waking pass, and a feed that keeps deliveries unread at the walk's lap.

## The limits

- *The restart bound.* The grant of a held wake counts until a step commits, as each grant did before. Runs that commit no step
  can so reach the bound by held wakes alone. This is read from the code and was not run.
- *A result appended behind the ask* can still lose its wait, as entry 492 states for the walk. The ask and the cancel's commit
  are separate calls.
- *A source that gains a delivery between each claiming chunk and its ask* holds every wake. The walk then ends the call of a
  parked task, since its note fixes the positions of its first sight. The deadline ends the call of a task that is not parked.
- *The store's pause.* The walk visits no call under it. So with no result, a call whose cancel a wake held and whose task parks
  under a pause stays `Open` until the resume or its deadline. The waking pass reads no pause, so before this entry its cancel
  came at once.
- *A kept wait at its task's wake.* The waking pass reads and drops no note, and its ask changes no position of a note. Where the
  wake holds the cancel of a call that the walk has noted, two orders follow.
  - The take reaches the note while the run is under way. The service of the kept waits drops the note with nothing done, and the
    walk then meets the call of the parked task as at a first sight.
  - The run parks first. The note still holds the positions of its first sight. A source that the note lacks can join it, and a
    position that it holds stays. Once the take reaches the note, the service of the kept waits can cancel the wait ahead of its
    deadline, where no instance of its limit stands and no stored or deferred completion answers it. A result at or below a noted
    position is still waited for. A result appended behind the first sight can lose its wait here, also where it stood unread
    when the waking pass asked. Entry 492 states that limit for the walk, and this entry leaves the note as it is.
- *A source that does not read, a failing ask, and a take that ends ahead of its commit pass after pass* each hold the cancel
  wake after wake, as each holds the walk's (entry 492). The due walk times the call out behind the first. It holds the call in
  the other two, by limits (b) and (d) of entry 480: there nothing ends a call with no result, ahead of its deadline or behind
  it, while the state lasts, where the wake before this entry ended it. In the last state a result that stands in that source
  binds to no wait either, since nothing of the source is taken in. Of limit (b) entry 480 says: "Over the shipped spool the
  state cannot stand".
- *A run that makes the call again* beside the open wait gets a second wait, as entry 288 has it. Workers of one store that read
  other sources stay the limit that entry 480 states.

## The landed sentences this entry makes false or narrows

Each entry named here keeps its bytes. Each sentence is quoted whole, with what holds now beside it. The line is the one it
begins on at this ticket's base.

**Of `288-a-stored-tool-call-whose-job-is-gone-is-served-again.md`.** "The waking pass's cancel waits" stands below for: the
waking pass cancels only where the worker is clear when the cancel is in question, and else leaves the wait `Open`.

- Line 40, a row of its table: "| the task holds no instance whose limit is the wait's deadline, the search finds no pending
  completion of the wait and, in the walk, the same take-in deferred no completion of it | the wait is cancelled; nothing is
  submitted |". Now the waking pass's cancel waits.
- Line 45: "The third row reads no command: a call whose task holds no instance of the wait's limit is cancelled whatever
  the blob store holds, and the second row's clause on a blob store that holds no command is for a call whose instance still
  stands." Now the waking pass's cancel waits, and it still reads no command.
- Line 85: "The search and the cancel's commit are separate operations, so a result stored from the search's first read to the
  cancel's commit does not hold it (limit 8)." Now a result that another worker stores behind the search from a source of this
  worker holds the waking pass's cancel where it was appended ahead of the ask, since this worker's take has not reached it.
- Line 227: "This change closes the two states that sent a run there: behind a waking pass, a call whose job read gone has its
  job accepted or its wait cancelled, wherever the sandbox took the repeat." Now a call with no instance of its wait's limit
  can have neither behind a waking pass: where the cancel is held, its wait stays `Open`.
- Line 228: "A run still wakes beside an open wait with no job in the states of limits 1, 2, 4 and 5 below." Now it also does
  so behind a held cancel.
- Line 241: "The kernel submits it again under its own id where its probe reads `Gone`, and cancels its wait where the task
  holds no instance of the wait's limit and the search finds no pending completion." Now the waking pass's cancel waits.
- Line 296: "Three calls are left to the timeout at the wait's deadline: one whose command the blob store no longer holds; one
  whose instance stands at or past its limit; and one whose id the sandbox accepted on an instance that has ended while the task
  holds another instance of the same limit, so that every repeat answers `Duplicate` and the job reads gone." Now a gone call
  whose cancel is held until the deadline is left to it as well.
- Line 299, its second sentence: "An instance that has ended at its limit and that `held` no longer lists is a lost instance
  to the rule: its call's wait is cancelled where a walk or a waking pass meets it ahead of the due walk's timeout, so a wait
  at or past its deadline ends `Cancelled` or `TimedOut` by which pass comes first." Now a waking pass that meets it cancels it
  only where the worker is clear. Else the wait can end `Completed` or `TimedOut` as well.
- Line 314: "The rule's cancel is held behind a stored completion that its search finds and, in the walk, behind one that the
  same take-in deferred." Now it is held in the waking pass behind the worker's unread deliveries as well.
- Line 315: "A result that the intake has not stored yet, as one that stands in the source behind a backlog, does not hold it:
  its wait is cancelled, the result then ends `Handled` with no row changed, and the run makes the call a second time." Now a
  result that stands in a source of the worker when the waking pass asks holds that pass's cancel. The take-in that reaches the
  result settles the wait `Completed` where the wait is still `Open`. The walk can cancel it first by an older note, as the limit
  on a kept wait has it. A result appended behind the ask can still lose its wait.
- Line 317: "This needs the call's instance to be lost while the result is still under way to the store." Now the waking pass
  needs more: the result was appended behind the ask, or it stands in a source that this worker does not read.
- Line 318: "The same holds for a result that another worker stores from the rule's search's first read to its cancel's
  commit." Now it holds for a result as at line 317 alone.
- Line 320: "Over adapters that lose every job and instance at a restart, as the workspace's in-memory ones do, the restarted
  host's first walk cancels one lost call of each parked task that it reaches ahead of the call's timeout, one page of open
  waits a take-in, and stores the task `Pending`; the task's other open calls, and the calls of each task that was running,
  are cancelled at its next wake." Now that wake cancels them where the worker is clear, and else leaves their waits `Open`.
- Line 323: "The run reads the cancel; what it loses is the work of the job that was running." Now a run that begins behind a
  held cancel reads the wait `Open` and the job `Gone`, and that wake cancels no wait whose result stood unread in a source of the
  worker when it asked.
- Line 324, its second sentence: "A worker whose adapters are another backend, as a second process over the workspace's
  in-memory adapters is, reads every other worker's parked call as gone with no instance and cancels its wait, one call a
  parked task in each of its walks, the first starting at its first take-in; in its waking pass it does the same for a task
  it took over." Now such a worker's waking pass cancels only behind the unread deliveries of its own sources.
- Line 363: "What a store's pause stops under a held lease: the walk reads the pause and visits no call under it, and the
  waking pass reads none, as `run_tool` reads none under a held lease
  (`82-either-worker-entry-point-requires-pause-enforcement.md`, `215-claim-refuses-under-the-store-s-pause.md`), so a holder
  whose claim was granted ahead of a pause still submits a stored call again and cancels a lost call's wait in its waking
  pass." Now that holder cancels it there only where the worker is clear. The waking pass still reads no pause.
- Line 373: "A call whose instance is gone is cancelled at once: the form that leaves its wait open until its deadline, up to
  a sandbox term, holds a wait that nothing can complete, and over the in-memory adapters every restart is that state." Now
  the waking pass cancels it at once only where the worker is clear. Else a delivery that stands unread can complete the wait.

**Of `274-the-waking-pass-repeats-a-contended-read.md`**, line 49: "Past the bound the wake ends `NotStarted`, as every failed
step of the waking pass does: the worker leaves the task `Running` under its lease, and while no cancel and no claim of another
handle moves it, the task is listed one millisecond past its expiry." Now a failed `last` in the waking pass holds a cancel and
ends no wake: the run begins.

**Of `480-a-due-wait-is-timed-out-only-behind-every-delivery-that-stoo.md`.**

- Line 72: "A pass with no due sight makes the port calls it made before, in their order, with one exception: a walk that
  reaches the cancel of a parked call reads the store's clock once more for each attempt of that cancel that reaches the
  deadline's check." Now a waking pass with a cancel in question also calls `last` once for each source with an entry in
  `reached`, for each such call. Where it holds the cancel it also makes the second reads named under "What the rule costs".
- Line 173: "A waking pass of the task still cancels such a wait, with its answer unread." Now a waking pass leaves the wait
  `Open` while an answer stands unread in a source of the worker.
- Line 279: "A waking pass still cancels it." Now it does so only where the worker is clear.

**Of `492-the-walk-of-open-calls-cancels-a-gone-call-only-behind-every.md`.**

- Line 118, its second sentence: "The waking pass still cancels a gone call at once, through `serve_gone`." Now it cancels one
  only where the worker is clear.
- Line 130: "A pass with neither a gone sight nor a kept wait makes the calls it made before." Now a waking pass with a cancel
  in question also makes the calls named under "What the rule costs".
- Line 161: "*A waking pass of the task* still cancels a kept wait with its answer unread." Now it leaves a kept wait `Open`
  while its answer stands unread in a source of the worker.
- Line 203: "A result appended behind that ask still does not, and the waking pass's cancel stays as it is." Now a result that
  stands above the position of this worker's take when the waking pass asks holds the waking pass's cancel.
- Line 250: "One appended behind that ask can still lose its wait, and a waking pass still cancels beside either." Now a result
  that stands unread in a source of the worker when the waking pass asks holds that pass's cancel, on whichever side of the
  walk's ask it was appended.

## The cases

The new cases stand in `claim_behind_each_chunk` of `crates/tod-kernel/tests/acceptance_p5_loop.rs`. In each a task leased by the
fixture's own kernel makes its tool call and commits no park, its instance is ended, and the clock moves 1 ms past that lease.
The worker's seeking pass claims the task after attempting to read one chunk of `COMMIT_BOUND` deliveries from each source.
In W3 the only source's read fails, so the worker claims the task without consuming a chunk. Its next pass is the waking pass.
A repeat is a delivery of a handled key.

- W1, `a_waking_pass_leaves_a_gone_call_s_wait_open_for_its_answer_behind_one_chunk`: the result behind one chunk of repeats. The
  wake reads `Started` and the wait `Open`, with one call of `last` and the result unread. Behind one take-in the wait reads
  `Completed`. The second leg starts the seeking pass at the wait's deadline and the third 1 ms past it, and both read the same.
  Before this entry the wake reads `Cancelled`.
- W2, `a_failed_last_at_the_wake_holds_the_cancel_and_is_told_by_the_source_s_health`: nothing stands unread, and the wake's one
  call of `last` fails. The wake reads `Started` and the wait `Open`, the armed failure is used up, and the source reads
  `Unreadable`.
- W3, `a_waking_pass_whose_one_source_is_not_yet_read_holds_the_cancel`: the one source's read fails in the claiming pass, so
  `reached` is empty and the claim stands behind no chunk. The wake reads `Started` and the wait `Open`, with no call of `last`.
- W4, `a_stored_completion_ends_the_wake_s_judgment_with_no_call_of_last`: the fixture's own kernel takes the result in behind the
  claim. The wake makes no call of `last`, and the wait reads `Open`.
- W5, `a_held_call_leaves_the_second_gone_call_to_its_repeat`: the task also makes a second call, on an instance of its own that
  stands. The sandbox accepts nothing of that submit, so both jobs read `Gone` at the wake. The wake holds the first call's
  cancel with one call of `last` and submits the second call again. The run begins with the first job `Gone` and the second
  `Live`. A `serve_gone` that answers `false` behind a held cancel is an equal build only in a wake that serves no other gone
  call. In this wake that build begins the run with both jobs `Gone`.
- W6, `a_waking_pass_beside_a_second_source_not_yet_read_holds_the_cancel`: the worker reads a second source, and the result
  stands there. That source's read fails in the claiming pass, and the first source is read to its end. The wake reads `Started`
  and the wait `Open`, and behind one take-in the wait reads `Completed`. A wake that tests the reached positions alone where one
  source has read cancels here.

- W7, `a_clear_wake_cancels_without_a_second_check_of_the_source`: the source has nothing unread. Its first `last` succeeds
  and arms a failure for the next call. The wake reads `Started` and the wait `Cancelled`, with one call of `last` and the
  failure still armed. A wake that requires a second successful check leaves the wait `Open`.

No landed case changes. `stored_call_with_no_live_instance_of_its_limit_is_cancelled` of
`crates/tod-kernel/tests/acceptance_p5_takeover.rs` holds the cancel of a clear worker's wake. No case pins how many asks a wake
with several such calls makes.

## What waits

Each of these is outside this entry: a wait for a result appended behind the ask; a kept wait's note at its task's wake; the
word that a pass is owed behind a held settlement; and a bound on the kept waits of one take-in.
