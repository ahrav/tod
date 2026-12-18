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

**The rule.** One rule serves again an open tool call whose job a probe has just read `Gone`. It acts on the wait
as it reads it again behind the probe, and only where that wait is `Open`, belongs to the task the pass serves (the
lease's task in the waking pass, the parked task whose row the walk read), stands in that task's compartment and
holds a deadline after its creation. A wait whose deadline lies at or before its creation gets no submit and no
cancel and is left to the settlement of due waits, since the walk runs even in a take-in whose due page failed.
The probe itself is made only for a call whose note stands in its wait's compartment, as the checkpoint's reader
`probed_wait_stands` requires, and holds that wait's key as its one source, the list `run_tool` writes. A note of
the same compartment that cites another wait, a further key beside the wait's or no source gets no report, so
neither the waking pass nor the walk probes, repeats or cancels its call; the check reads the note already loaded
and no further row. `jobs` answers `Unavailable` for a page row that is no `Open` wait of the
task it reads, so the wake ends ahead of any probe of that row. The rule reads `Compute::held` of the wait's task and looks for the instance whose
limit equals the wait's deadline, which is the limit of the call's own instance, since `run_tool` stores that limit
as the deadline. Among several instances of that limit it takes the greatest handle, as `run_tool`'s own choice of
an instance does, so the repeat names the call's instance while that instance is still held and is the greatest
handle of its limit. The deadline selects a candidate and identifies no instance: where the call's instance was
lost beside a sibling of the same limit, the repeat names the sibling, and an id the sandbox never accepted starts
its job there.

| What the rule finds | What it does |
|---|---|
| such an instance stands at the read of the instances; the task's row, read behind it, is not `Cancelled` and stands in the wait's compartment; the task's scope chain, read behind that row, grants a read of the wait's compartment; the scope rows and the task's row still hold the versions of those reads at a check ahead of the command's read; the command's bytes match the stored hash and fit `MAX_FRAME_BODY_LEN`; the clock, read behind the command, lies before the instance's limit; and the scope rows and then the task's row still hold those versions at a second check, whose reads are the last ahead of the submit | one submit of that command to that instance under the wait's correlation id; whatever the sandbox answers, the wait stays `Open` |
| such an instance stands at or past its limit by the store's clock, or the blob store holds no command | nothing: no submit, and the wait stays `Open` for the timeout at its deadline |
| such an instance stands, and the task's row reads `Cancelled` or stands in another compartment than the wait, or a row of the task or of its chain holds another version at either check than at its read | nothing: no denial and no submit, and the wait stays `Open`; the command is not read where the task's row or the first check ends the repeat |
| such an instance stands, and the task's chain as the first check confirmed it grants no read of the wait's compartment, or is no chain: a scope absent or ill formed, a cycle, or the store's own scope | `KernelError::Denied(DenialKind::Read)` is returned; the command is not read, nothing is submitted and nothing is cancelled |
| the task holds no instance whose limit is the wait's deadline, the search finds no pending completion of the wait and, in the walk, the same take-in deferred no completion of it | the wait is cancelled; nothing is submitted |
| the task holds no such instance, and the search finds a pending completion of the wait or, in the walk, the same take-in deferred one | nothing: the take-in settles the wait with that completion |
| a read of the instances, of the task's row, of a scope row, of the command, of the clock or of the stored completions fails | the error is returned; nothing is submitted and nothing is cancelled |
| the command's read answers bytes whose `ContentHash::of` differs from the call note's hash, or answers that the stored blob is longer than `MAX_FRAME_BODY_LEN` bytes | `Unavailable` is returned; nothing is submitted and nothing is cancelled |

- The third row reads no command: a call whose task holds no instance of the wait's limit is cancelled whatever the
  blob store holds, and the second row's clause on a blob store that holds no command is for a call whose instance
  still stands.
- Beside a standing instance the repeat judges the task's read authority at the moment it acts, in this order of port calls: the task's row; each scope row of the task's chain, from the task's scope to the root; a first check, which reads each scope row and then the task's row again by key and compares versions; the command; the clock; a second check in the first's order; the submit. The first read of the task's row judges a cancelled task: a row that reads `Cancelled`, or that stands in another compartment than the wait, ends the repeat there, ahead of every read of the chain and of the command.
- The first check judges whether the rows the repeat read are one state. Each row is read in a port call of its own, so a policy edit that commits between two of them hands the repeat rows of different committed states. A child read under its old parent beside that parent's new row reads as a chain without the grant, though the edit moved the child to another granting parent in the commit that took the old parent's grant, and the reverse mix reads as a grant that no committed state held. Store versions only rise, so equal versions at the check show that the rows stood together as read, and only then is the judgment used, for a denial or for the command's read, as `Kernel::read` confirms a read decision before it serves or denies. `Kernel::read` plans again on a miss; the repeat ends, since a later wake or walk meets the call again.
- A denial and a version miss are different answers. A chain that the first check confirmed and that grants no read of the wait's compartment answers `KernelError::Denied(DenialKind::Read)`. A version miss at either check answers no error: the repeat ends with no submit, and at the first check with no read of the command. The waking pass ends its wake on the denial, as on every error of `serve_gone`: `NotStarted`, with no second read of the jobs, no run and no checkpoint. It meets the denial only where the grant left behind its wake context's read, since `wake_context` denies a task whose chain does not read the task's compartment. The walk drops the denial as it drops every failed serve: it passes the call, and its next walk meets the call again. Behind a version miss the waking pass goes on to its second read of the jobs and to `begin_run`, and a run that starts reads the job `Gone`; the walk goes on to its next row (limit 13).
- The second check judges a change inside the command's read and the clock's. It reads the scope rows first and the task's row last, so the task's read is the last port call ahead of the submit: a cancel of the task that commits ahead of that read, even behind the check's reads of the scope rows, makes no submit. The instance is judged by other reads. The read of the instances, ahead of the task's row, names the instance of the wait's limit, and the clock's read behind the command judges that limit; neither check reads the instances again. A change that commits behind the check's read of its row meets the submit, since the check and the submit are separate port calls (limit 14).
- Behind `New` the job runs and its result settles the wait. Behind `Duplicate` a submit of an earlier holder was
  accepted first. Behind `Refused`, `Unavailable`, an unknown outcome or a kind the kernel does not know, a later
  pass serves the call again where its job still reads `Gone`.
- The repeat hashes the bytes it read before it submits them: the in-memory blob store hashes at a put alone, and
  `run_tool`'s first submit sends the request's own bytes with no read, so the repeat is the one submit that rests
  on a read.
- The repeat reads the command through the blob store's bounded read, `BlobStore::get_within`, and its bound is
  the bound of one runner frame's body, the core's `tod_core::run::MAX_FRAME_BODY_LEN`, since a command reaches
  the kernel in one frame of the runner. The port answers a blob longer than the bound with its stored length
  before it copies a byte. That answer joins the table's last row, beside the bytes of another hash: the rule
  returns `Unavailable`, submits nothing, cancels nothing, makes no read of the whole blob and no second read
  under a wider bound. The walk passes such a call as it passes each call whose serve fails, and a waking pass
  that meets it ends `NotStarted` (limit 11). `run_tool` refuses a command longer than that bound with `Refused`,
  behind its lease check and ahead of every write, as it refuses a command of another version, so the first put
  and the repeat's read hold one bound. The relay hands it a command that arrived in one frame, so no command of a
  run meets that refusal. The read's refusal stays in the rule for a store that holds a longer blob under a call
  note's hash, as a store written ahead of this change can.
- The repeat keeps the stored id and the stored command, and names the task's instance of the wait's limit. The
  sandbox accepts an id once across instances, so a repeat starts no second job, and a job that an earlier submit
  started answers `Duplicate`. That holds where every worker submits and probes through one sandbox authority with
  one history of accepted ids, and reads one compute authority's `held`, as limit 10 states; the port's repeat rule
  holds within the acceptance history of one adapter value.
- The rule cancels in one state only, the one in which, at its read of the instances, the sandbox can accept no
  later submit of the call to the call's own instance. With
  no instance of the wait's limit, the call's instance was released or has ended, and the sandbox refuses a submit
  to such an instance where its id was never accepted. So a cancel cannot race a first submit that a stalled
  earlier holder still has under way: that submit names the lost instance and is refused. Where the id was
  accepted before the instance was lost, the job was lost with it. The state is judged at the read of the
  instances, so an instance of the wait's limit that is provisioned for the task behind that read can take another
  worker's repeat ahead of the cancel's commit (limit 6).
- The search for a stored completion is the one the due walk makes ahead of a timeout: the wait's stored pending
  events, read to their end through the kernel's search `completion_of` within the one pass, where the due walk
  resumes its search across passes; a correlation bucket of many pages costs its pages in that pass. A completion
  that the search finds holds the cancel. The search and the cancel's commit are separate operations, so a result
  stored from the search's first read to the cancel's commit does not hold it (limit 8). A failed read of the instances is never read as no instance, and it cancels nothing.
- In the walk a completion that the same take-in saw on a source page and deferred, since its bind or its
  settlement answered `Contended` or `Unavailable`, holds the cancel as well, even where the search answers none.
  The take-in hands its deferred events to the walk, and the walk makes no cancel where one of them carries the
  wait's correlation id and passes `completes` against the wait as the rule read it again, the match by which the
  due walk holds its timeout. The repeat on a standing instance is made as before. This covers the completions that
  take-in observed: a stored result that the search misses and that no source page of the take-in showed does not
  hold the cancel.
- A cancelled wait is `Cancelled`, the state a run already reads behind a refused first submit. A run may make the
  call again as a new call with a new id, which finds or provisions an instance as every call does.

**In the waking pass.** Behind its read of the task's jobs the waking pass calls the crate-private
`Kernel::serve_gone` with the task row of its wake context; where a report reads `Gone`, `serve_gone` serves the
calls under the lease and the pass reads the jobs again, so the run's checkpoint holds the probes behind the repeat.
With no `Gone` report `serve_gone` returns at once and the pass makes no added port call.

- For each `Gone` report `serve_gone` loads the wait and goes on only where it reads `Open` and stands as the rule
  asks, then applies the rule. Its cancel is `run_tool`'s own `cancel_call`, which judges the lease as `renew` does
  and commits under the lease's fence; that function keeps its bytes.
- Any error of `serve_gone` ends the wake as an error of the jobs read does: `NotStarted`, with no run submitted
  and no checkpoint stored. Behind the read of the jobs and ahead of the first repeat, `serve_gone` reads the task's
  lease as `renew` judges it (`lease_held`): a holder whose token is no longer the lease's, or whose task reads
  `Cancelled`, makes no repeat, and the wake ends `NotStarted`. This replaces, for this change, the sentence of
  #288's Scope item 2 "The method checks no lease ahead of a repeat". The reason that sentence gave, that a repeat
  keeps the call's id and starts no second job, holds for the holder's own calls and fails for one state: a stale
  holder that repeats a successor's call between the successor's refused submit and its cancel leaves a running job
  with no open wait. A token that still reads the holder's behind the jobs' read shows that no wait of that batch is
  a successor's, so one read closes that state; `cancel_call` keeps its bytes and no row gains a field. A takeover
  that commits behind that read still meets the cancel's own lease judgment and `begin_run`'s. With no `Gone`
  report the pass makes no added call. The walk holds no lease and makes no such read.
- A report that reads `Live` or `Unknown` is left as it is.

**The walk over the open calls of parked tasks.** The take-in gains one step behind its due walk. While a walk is
under way and the store holds no pause, each take-in reads one page (`RunLimits::page`) of the open waits whose deadline lies at most one
sandbox term past the clock reading of the walk's first page, in deadline order, through the due index that the due
walk reads (`records_due` of `DueIndex::OpenWaitDeadline` with the later bound). The bound stands for the whole
walk. A call on an instance that `run_tool` provisions has its deadline one sandbox term past the call's clock
reading, and a call on a held instance takes that instance's limit, so every open tool wait on such instances that
stands when a walk starts lies inside its bound. A wait whose deadline lies further out, as on an instance that
another caller of `Compute::provision` gave a later limit, is eligible for the first walk that starts within one
sandbox term of its deadline. Eligibility is no promise of a visit ahead of the deadline: a take-in settles its due
waits ahead of the walk, and the walk reads one page a take-in, so one worker can time such a call out inside that
window before its walk reaches the call's page. Such a call then gets the timeout's answer, as before this change. A call made behind the first page on a new instance has its deadline past the bound and waits
for the next walk. Any open wait whose deadline lies inside the bound and sorts behind the cursor joins the walk, a call made
meanwhile on a held instance and a wait a run registers alike, so a walk ends only once fewer than a page of such
waits arrive between two take-ins or once the store's clock passes the bound; a call the walk has passed meanwhile
can reach its timeout before the next walk.
The worker keeps the walk's cursor, its bound and the clock reading of the page that ended the last walk; a new
worker starts its first walk in its first take-in. A page shorter than the page limit ends a walk, and the next walk
starts once one period has passed since that page's clock reading.

- For each wait of a page, in order, the crate-private `Kernel::serve_parked` reads the wait's task row and goes on
  only where it reads `Waiting` and is well formed, both lease fields stored or neither (`Task::is_well_formed`, the
  guard of the take-in's retire); it derives the tool-call note's id and goes on only where that note stands in the
  wait's compartment and cites that wait alone; it probes the job; where the probe reads `Gone` it reads the wait again and goes on only where
  it reads `Open` and stands as the rule asks; and it then applies the rule with the note's command hash. A wait of a
  task in another state, a wait with no tool-call note, a job that reads `Live` or `Unknown` and a wait that left
  `Open` are left as they are, and of these only a parked tool call is probed.
- A task that is `Running` or `Pending` is left to its own next waking pass. A call between its commit and its
  submit belongs to a task that is `Running` under the calling holder's lease, so the walk meets such a call only
  where that holder stalled past its lease and a later holder parked the task. There the rule's repeat makes the
  stalled submit a duplicate, and its cancel is made only where that submit is refused. A task that woke behind the
  walk's probe and ahead of the repeat's first read of its row may still get the walk's repeat, which keeps the
  call's id; one that wakes between that read and either check moves its row and ends the repeat (limit 13). Such
  a task gets the walk's cancel only where it
  stands `Waiting` again when the cancel plans, as behind a run that parked once more, and only where the cancel
  then finds again no instance of the wait's limit and no pending completion: a plan that meets the task's row at
  another version than the walk read judges both anew, so no cancel commits on evidence read under an earlier
  park. A wait
  that leaves `Open` behind the walk's second read of it, as by a completion or a timeout, may still get the repeat:
  the job runs under the call's id and its result settles nothing, as behind `run_tool`'s own submit. A cancel of
  the wait's task is judged by the repeat's two reads of the task's row: one that commits ahead of the first ends
  the repeat ahead of the command's read, even where its sweep has not closed the wait; one that commits behind it
  and ahead of the second check's read of that row fails a check; and one that commits behind that read meets the
  submit (limit 14).
- The walk holds no lease. Its cancel is the crate-private `Kernel::cancel_parked` beside `run_tool`'s: one commit
  with no fence that puts the wait `Cancelled` under the version read and the task `Pending` under the version
  read, as a completion and a timeout put a parked task. It is made only where the take-in deferred no completion
  of the wait and where, in each of its plans, the wait still
  reads equal to the wait the rule judged (its owner, compartment, deadline and state alike) and that task's row
  still reads `Waiting` and well formed; a task that woke meanwhile and a wait that moved end it with no commit, and
  a task row that moved makes it plan again. The cancel judges again what the rule judged whenever it plans again,
  and in its first plan where the task's row stands at another version than the walk read: it reads the instances
  for one of the wait's limit and makes the search for a pending completion, behind its reads of the wait and the
  task and ahead of its commit, and ends with no commit where either now holds. The commit expects the task's
  version of that plan, so the evidence a cancel commits on was read while the task's row stood at the version it
  commits against; an instance provisioned or a result stored behind those reads is still unseen (limits 6 and 8).
  The waking pass's cancel is `cancel_call`, whose bytes stand: it judges
  the wait's task and state again and the lease, and no other field of the wait.
- The walk visits no call under the store's pause. In a take-in whose walk is due or under way, behind the period's
  check and ahead of the page read, the walk reads the store's scope row as `claim` does, through
  `Kernel::load_store_scope`. Where the row holds a pause time, that take-in reads no page of the walk and probes,
  submits and cancels nothing; a failed read of the row and a row out of the store's shape do the same, and an
  absent row is no pause. The cursor, the bound and the clock reading of the last walk's end stand as they were, so
  the first take-in behind the resume goes on where the walk stood. The service's step calls `Worker::take_in` alone
  while the store is paused (`216-how-each-part-of-72-s-blocking-condition-is-met.md`), and the take-in ends in the
  walk, so with no such read a paused service would start a sandbox job for a parked task with no claim. The
  take-in's other steps run under the pause as before: the intake, the binds and offers of completions and the due
  walk's timeouts. The read holds for a pause that stands when the walk reads the row: a pause that commits behind
  the read does not stop that take-in's page, at most one page of calls, and a submit that the sandbox took is not
  taken back. For the pause the walk reads the store's scope row alone, as `claim` does, and no scope of a task's
  chain. The walk reads a task's chain in one place, the rule's repeat beside a standing instance, which reads the
  parked task's row and each scope row of its chain to judge that task's read of the wait's compartment.
- A call whose serve fails (a read of its rows, of the instances, of the task's chain, of the command, of the clock
  or of the stored completions, the repeat's read denial, or the cancel's commit) is passed: the error is dropped,
  the cursor moves behind its row, and the
  walk goes on, as the due walk goes on behind a failed settle. The next walk meets the call again. A failed read
  of a page, or of the clock, ends that take-in's part of the walk with the cursor where it stood, and the next
  take-in reads that page again.
- The task of a cancelled wait is `Pending` under the lease that its park kept. It is claimed as any such task: by
  the worker that parked it, in its next seeking pass, or by another worker one millisecond past that lease's
  expiry.

**The period and what a walk costs.** The period is one named constant of the worker, `WALK_PERIOD_MS`, equal to
the lease term: 30,000 ms of store time. A parked task whose call another worker's walk cancels inside the kept
lease is run again only once that lease has expired or its parker claims it, so on that path a shorter period would
find the call sooner than another worker can wake its task. On the other paths (a repeat, a walk of the parker
itself, a cancel behind an expired kept lease) the period is the added delay itself. No measurement stands behind
the figure. A take-in in which no walk is due makes one read of the store's clock more than before and no other
call. A take-in in which a walk is due or under way makes one point read of the store's scope row, and under a
pause no further call of the walk. A walk makes one page read of the due index for each page of open waits inside the bound; for each of those
waits one point read of its task's row; for each wait of a parked task one point read of a note; and for each
parked tool call whose note stands in its wait's compartment and cites it alone one probe of the sandbox. A call that reads `Gone`
costs one point read of its wait and one read of the instances. Where an instance of its limit stands, a repeat costs one point read of the task's row and one of each scope row of its chain, and one more of each of those rows for the first check; where the confirmed chain grants the read, one blob read within the bound of one frame's body; where its bytes hash to the note's command, one clock read; where the limit lies after the clock, one more point read of each scope row and of the task's row; and where those rows hold their versions, one submit. Where no such instance stands it costs one search of the wait's stored pending events and, where the wait is cancelled,
two point reads and one commit; a plan of the cancel that judges again costs one read of the instances and one
search more. Walks start at least one period apart and read one page a take-in, so each worker
probes each parked tool call once a walk, and the gap between two probes of one call is one period and the
take-ins of the walk that reaches it; a repeat costs one submit. A call that the sandbox does not take is submitted
once a walk, by each worker, until its deadline.

**What a run and a caller see.** A run that wakes beside a call the waking pass served again reads the call's wait
`Open` and its job as the second read of the jobs probed it: `Live` where the sandbox took the repeat and that
probe reached it, `Unknown` where the probe did not reach the sandbox (limit 1), and `Gone` where the sandbox took
nothing (limit 2). Behind `Live` it parks and is woken by the result. The repeat of a stored command answers
`Denied(Read)` in the waking pass where the task's chain no longer reads the wait's compartment, and that wake ends
`NotStarted`; it ends quietly where the rows it read changed under it, and a run that starts then reads the job
`Gone` (limit 13). A run that wakes beside a cancelled
call reads the wait `Cancelled` and decides: the landed rule lets it make the call again as a new call. A parked
task whose call the walk cancelled becomes `Pending` and is run again. `Worker::pass`, `WorkerPass`, `PassKind`,
`EndCause` and `TakeIn` keep their variants and fields. A run's own second call stays what it is: a run that makes
its tool call again beside an open first wait gets a second wait, and its finish is refused while the first stands
open. This change closes the two states that sent a run there: behind a waking pass, a call whose job read gone has
its job accepted or its wait cancelled, wherever the sandbox took the repeat. A run still wakes beside an open wait
with no job in the states of limits 1, 2, 4 and 5 below.

**The landed sentences this entry narrows.** Each landed entry and the specification's body keep their bytes.

- `81-a-tool-request-s-input-is-the-sandbox-s-command-of-encoding.md`: "`run_tool` refuses an input that is empty
  or whose byte 0 is not 1 with `KernelError::Refused`, before it reads the store's clock, and stores nothing. The
  kernel reads byte 0 alone", and `81-kernelerror-gains-refused-for-a-call-the-sandbox-refuses.md`: "`run_tool`
  returns it for an input that is empty or whose byte 0 is not `COMMAND_V1`". `run_tool` also refuses, in the same
  place and with the same answer, an input longer than `MAX_FRAME_BODY_LEN` bytes, so the kernel reads byte 0 and
  the input's length.
- `81-run-tool-and-ask-person-have-bodies-and-jobs-and-job-log-joi.md`: "A report's presence is one probe's answer
  and settles no wait: a call whose wait is `Open` is not made again, whatever its probe reads". A run makes no
  such call again, as before. The kernel submits it again under its own id where its probe reads `Gone`, and
  cancels its wait where the task holds no instance of the wait's limit and the search finds no pending completion.
  The same entry's "It pages the task's `Open` waits to the end and reports, for each at whose derived tool-call id a
  note stands": `jobs` now reports a note that stands in its wait's compartment and cites that wait alone, and answers `Unavailable` for a page row
  that is no `Open` wait of its task.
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
- `274-the-waking-pass-repeats-a-contended-read.md`: "In the first waking pass of a wake the worker calls, in this
  order, `reconcile_task`, `wake_context`, the mint of the submit's id, the mint of the run's id, `jobs` and
  `begin_run`", and "`reconcile_task`, the two mints and `jobs` run once, as before". Where a report reads `Gone`,
  `serve_gone` and a second `jobs` stand between the first `jobs` and `begin_run`.
- `82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`, with the kept list of
  `272-a-worker-claims-a-task-it-parked-in-the-pass-that-settles-it.md`: what "survive[s] passes". The worker also
  keeps the walk's cursor, its bound and the clock reading of the page that ended the last walk, which survive
  passes as well.

**The limits that stay.**

1. A probe that reads `Unknown` serves nothing. While the sandbox is out of reach, an unserved call stays as it
   is, in the waking pass and in the walk.
2. A repeat that the sandbox did not take (refused, unavailable, or of unknown outcome with nothing accepted) leaves
   the wait open with no job. The next walk, or the task's next waking pass, submits it again; until then a run
   that wakes beside it reads the job `Gone`. A call that the sandbox refuses every time, as one whose stored
   command it does not accept, is submitted once a walk by each worker until its deadline.
3. A parked call is found by the next walk whose bound holds its deadline, which starts at least one period after the
   last one ended and reaches the call one page of open waits a take-in; a call on an instance of a later limit is
   eligible once a walk starts within one sandbox term of its deadline, and the timeout answers it where the due
   walk reaches it first. A call whose serve failed in a walk, and a call made behind a walk's
   first page on a new instance, wait for the next walk as well. Its task then runs once its kept lease has expired
   or its parker claims it. Under the store's pause no walk visits a call: a parked call waits for the first take-in
   behind the resume, and the due walk, which runs under the pause, times it out where its deadline comes first.
4. A call whose instance ends while its run is in flight is found by no pass of that run. The walk finds it once
   the task has parked, and the next waking pass otherwise.
5. Three calls are left to the timeout at the wait's deadline: one whose command the blob store no longer holds;
   one whose instance stands at or past its limit; and one whose id the sandbox accepted on an instance that has
   ended while the task holds another instance of the same limit, so that every repeat answers `Duplicate` and the
   job reads gone. The kernel reaches the last only where two instances of one task share a limit. An instance that
   has ended at its limit and that `held` no longer lists is a lost instance to the rule: its call's wait is
   cancelled where a walk or a waking pass meets it ahead of the due walk's timeout, so a wait at or past its
   deadline ends `Cancelled` or `TimedOut` by which pass comes first.
6. Each worker walks on its own count of store time, so two workers each probe a parked call once in each of their
   walks. Two
   walks that meet at one call submit twice, and the second submit answers `Duplicate`; two cancels of one wait
   commit once. The read of the instances is a snapshot: a cancel judged on one worker's read can commit beside one
   repeat that a second worker submitted, behind that read and ahead of the cancel's commit, to a replacement
   instance of the same limit. That replacement needs another caller of `Compute::provision` that supplies the
   wait's limit, or two of `run_tool`'s provisions for the task at one reading of the store's clock, since
   `run_tool` provisions at its call's clock reading plus one sandbox term. A guarded write of the wait ahead of the
   submit would order the two; it stands on the kernel's list for the ticket that admits a second worker on a store.
7. The walk cancels with no fence. It writes a parked task's row as a settlement does, and a row that moved makes
   it plan again, with the instances and the stored completions read anew.
8. The rule's cancel is held behind a stored completion that its search finds and, in the walk, behind one that
   the same take-in deferred. A result that the intake has not stored yet, as one
   that stands in the source behind a backlog, does not hold it: its wait is cancelled, the result then ends
   `Handled` with no row changed, and the run makes the call a second time. This needs the call's instance to be
   lost while the result is still under way to the store. The same holds for a result that another worker stores
   from the rule's search's first read to its cancel's commit.
9. Over adapters that lose every job and instance at a restart, as the workspace's in-memory ones do, the restarted
   host's first walk cancels one lost call of each parked task that it reaches ahead of the call's timeout, one page
   of open waits a take-in, and stores the task `Pending`; the task's other open calls, and the calls of each task that was running, are cancelled at its
   next wake. The run reads the cancel; what it loses is the work of the job that was running.
10. Every worker that takes in over one store must reach the same sandbox and compute authority. A worker whose
    adapters are another backend, as a second process over the workspace's in-memory adapters is, reads every
    other worker's parked call as gone with no instance and cancels its wait, one call a parked task in each of its
    walks, the first starting at its first take-in; in its waking pass it does the same for a task it took over. Before this change
    such a worker read the
    probes and acted on none. The first deployment runs one serving process for a store, and no code of this
    change guards the condition.
11. While the read of the instances keeps failing in a waking pass, a task with a gone call starts no run: one wake
    ends `NotStarted` for each lease term, until the read succeeds or the wait leaves `Open`. Before this change the
    run started and read the job `Gone`. Each such wake's claim counts toward the restart bound, since no step
    commits between the grants: after `RESTART_BOUND` grants `claim` answers `RestartBound`, as for a task whose
    wakes end `NotStarted` by any other cause, and the task then stands at the bound as
    `215-claim-refuses-a-task-at-the-restart-bound.md` states. The same holds, beside an instance of the wait's
    limit, while the read of a gone call's command answers bytes of another hash or a blob longer than the bound
    of one frame's body: each waking pass ends `NotStarted` until the wait leaves `Open`.
12. The kernel still releases no instance, and a call made again behind a cancel provisions anew where `held` lists
    none.
13. A version miss can leave a valid call unserved. Where a row of the task or of its chain moves between the
    repeat's read of it and either check, the repeat ends with no submit and no error, whatever the change and
    whoever wrote it: a settlement or a claim of a parked task, a fact that a read commits on the task's row, or an
    edit of a scope row that keeps the grant. The call stays as in limit 2: the next walk, or the task's next waking
    pass, serves it, and a run that wakes meanwhile reads the job `Gone`.
14. A change behind the last read can still race the submit. The second check reads each row once, the scope rows
    first and the task's row last, and the submit is the next port call. A cancel of the task that commits behind
    the check's read of the task's row, and a grant removed behind the check's read of its scope row, do not stop
    the submit: the job starts under the call's id with the command that the chain granted when the check read its
    rows. Behind a cancel its result completes the wait where the wait still reads `Open` when the result arrives,
    and settles nothing where the cancel's sweep of the waits came first, as behind `run_tool`'s own submit.

**What this change leaves.** A line of the status command for a task held behind an unserved call. Durable adapters
of the sandbox and compute ports, and what they must keep for the repeat to be safe across a restart: the accepted
ids, so that a submit under one answers `Duplicate` through any adapter value, and a `held` that lists every live
instance of a task at each read, since the rule reads a missing instance as a lost one. A probe of `Unknown` that
lasts. A second call by the run beside an open first wait, which stays refused at the finish. The walk's period as
a setting. A cancel of a call whose accepted id's job is gone beside a second instance of the same limit. Two
orders that need a change of `run_tool` or the relay: a `run_tool` whose cancel behind a refused or
unavailable submit spends its attempts answers `Contended` with its wait `Open` behind the wait's commit, the relay
answers the run `Busy`, and a run that then retries starts a second job beside the first call's repeat, which needs
eight foreign commits on the task's or the wait's row inside one cancel, and one worker on a root makes none; and a repeat and `run_tool`'s cancel of
the same call hold no order on the wait row. What a store's pause stops under a held lease: the walk reads the
pause and visits no call under it, and the waking pass reads none, as `run_tool` reads none under a held
lease (`82-either-worker-entry-point-requires-pause-enforcement.md`, `215-claim-refuses-under-the-store-s-pause.md`),
so a holder whose claim was granted ahead of a pause still submits a stored call again and cancels a lost call's
wait in its waking pass. The repeat reads its task's row twice: ahead of the chain's reads, where a row that reads
`Cancelled` ends it, and as the last read of the second check, where a row that a cancel moved fails the check. A
cancel that commits behind that last read still races the submit (limit 14).

**The forms weighed.** A run's own second call beside an open first wait cannot finish, and the sandbox port
already makes a repeat under one id safe, so the kernel repeats the stored call and every worker makes the repeat.
A call whose instance is gone is cancelled at once: the form that leaves its wait open until its deadline, up to a
sandbox term, holds a wait that nothing can complete, and over the in-memory adapters every restart is that state.
Two wider forms of the cancel were built first: one that also cancelled behind a refused or unavailable repeat and
for an instance at its limit, under which a stalled holder's late submit and the run's new call could run two jobs
for one call, and one that also cancelled behind a `Duplicate` whose job reads gone. The rule makes the due walk's
search ahead of its cancel, so a result that the search finds is not lost to a cancel. The walk stands in the take-in and
reads the due index with a later bound, since the take-in is the one path that reads open waits with no event and
the due index is the one index over all open waits; a form that claimed each parked task and let its waking pass
serve the call would start a run for every repeat and could act only once the kept lease had expired. The walk's
cancel is a function of its own, since a form in which `run_tool`'s cancel took an optional lease rewrote the
fenced branch that landed cases hold. A walk that stood at a row whose serve failed would probe it in every
take-in and reach no wait behind it. A lease check ahead of every repeat was weighed first and
judged to close no state; the stale holder's repeat of a successor's refused call is the state it closes when the
check reads the lease behind the jobs' read, which is the form this change takes.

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
commits at the walk's cancel and wins, and a failed read of the stored completions that cancels nothing; a repeat on
the greatest handle of two instances of the call's limit beside an instance of another limit, a missing command, an
instance past its limit and one that reaches its limit inside the command's read, a wait moved to another task
behind the probe in each pass and inside the walk's cancel, a claim and a park at the walk's cancel behind which the
cancel plans again and commits, a note and a wait outside the task's compartment, a walk's bound that holds calls
made behind its first page out of it, and a walk at the clock's ceiling. Four landed
cases hold rewritten expectations: the leg of a tool wait with no job in
`acceptance::p5::fresh_session_finishes_after_a_worker_kill`, whose fresh run's checkpoint lists the job `Live`
behind one repeat answered `New` and whose sandbox saw three submits in all; the leg of a failed claim page in
`acceptance::p5::poll_and_claim_faults_keep_or_end_the_work`, whose fault is armed for the third read of a due index
in the worker's first seeking pass, since the walk's page read stands between the due walk's and the claim page's;
and the store wrapper of `crates/tod-kernel/tests/worker_inbox.rs` that
`a_due_page_outside_the_ports_contract_settles_nothing_and_keeps_the_cursor` and
`a_failed_due_walk_keeps_the_observed_completion` share, which bends and logs the reads of the open waits' due index
whose bound is the store's clock, the due walk's, and passes the walk's reads on.
Further cases of the same file hold the changes that the decision panel asked behind review round 2.
`note_that_cites_another_wait_drives_no_recovery` holds a call note of the wait's compartment that cites another
wait, its wait beside another, or no source: no probe, no repeat and no cancel, in the waking pass and in the walk,
beside a standing instance and a lost one, and the walk reads the wait's row no further.
`walk_leaves_a_call_whose_completion_the_take_in_deferred` holds two lost calls of a restarted host in one walk: the
call whose stored completion the take-in deferred behind a failed bind, and whose search answers none, keeps its
wait `Open` and is settled by the next take-in, and the call that no deferred completion matches is cancelled.
`walk_cancel_judges_again_behind_a_re_park` holds a claim and a park of the task between the walk's reads and its
cancel, at the cancel's first read and at its commit, beside an instance of the wait's limit that came back and
beside a completion that arrived: each ends with no cancel and the second park's row as it stood, the next walk
repeats the call on the instance that came back, and the next take-in settles the wait with the result.
`walk_visits_no_call_under_the_stores_pause` holds a parked call whose job is gone under the store's pause, beside
a standing instance and a lost one: two take-ins read the store's scope row and no page of the walk, and probe,
submit and cancel nothing, and behind the resume the next take-in's walk repeats the one call and cancels the
other's wait; a failed read of the row serves nothing in its take-in; a pause that lands while a walk is under way
keeps its cursor, and the walk goes on at its second page behind the resume; and a take-in in which no walk is due
reads no scope row. The landed case `acceptance::p8::a_pause_changes_no_other_verb` keeps its table: it reads the
scope rows around each kernel verb and steps no take-in, so the walk's read stands outside it.
`stored_command_past_the_frame_bound_is_refused_by_its_length_alone` holds the bounded read of the command, which
the decision panel asked behind review round 1 and which rests on the bounded read of ticket 313. A blob one byte
past the bound, stored under the hash that a call's note is rewritten to name, ends two waking passes `NotStarted`,
each with one read within the bound that answers the stored length. In a walk that call is passed beside a parked
call whose command is exactly the bound long, which is read within the bound and repeated. No pass calls the blob
store's whole read, submits the longer blob or puts its wait.
`acceptance::p5::tool_command_past_the_frame_bound_is_refused_at_admission` in
`crates/tod-kernel/tests/acceptance_p5_tools.rs` holds the admission, which the lead ruled on the same finding: a
command of exactly the bound is admitted and submitted once with the request's bytes, and a command one byte past
it answers `Refused` with no wait, no note, no blob, no instance and no submit.
`repeat_judges_read_authority_on_one_state_of_the_chain` holds the repeat's first check. Its task's scope stands
under a parent beside a second parent, and one commit lands between the repeat's read of the child's row and its
read of the old parent's. Where the commit moves the child to the other granting parent and takes the old parent's
grant, the wake reads the jobs a second time and starts, with no denial. Where it takes the old parent's grant
alone, the wake ends `NotStarted` behind one probe. Where the old parent's grant left inside the probe and the
commit moves the child to a parent without the grant and returns the old parent's, the reverse mix, the command is
not read. No leg reads the command or submits. `wait_settled_behind_the_probe_is_not_submitted` gains a cancel
that commits between the second check's read of the scope row and its read of the task's row, which makes no
submit, and its two legs of a revoked grant count the probes: one where the grant leaves in the probe, since the
denial ends the wake ahead of the second read of the jobs, and two where it leaves inside the command's read.
`walk_serves_nothing_for_a_task_or_a_wait_that_moved_behind_the_probe` gains a parked call whose task's cancel
commits inside the probe while its sweep of the waits fails and the call's instance stands: the walk reads no
command and submits nothing.

**The mutation run's timeouts.** In the mutation run over the kernel's crate, two mutants of the loop end of
`Kernel::walk` (`crates/tod-kernel/src/tasks/wake.rs`, `<` read as `==` and as `>`) end by the run's time bound
and stand as timeouts, as the loop ends named in the mutation entries of tickets 70, 81, 190 and 215 do.
