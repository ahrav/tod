# The walk of open calls cancels a gone call only behind every delivery that stood unread at its first sight
Area: Worker loop

This entry amends the walk's cancel of `288-a-stored-tool-call-whose-job-is-gone-is-served-again.md` and extends the notes
of `480-a-due-wait-is-timed-out-only-behind-every-delivery-that-stoo.md`. A parked tool call waits for its completion, a
delivery of the intake. Under entry 288 the walk cancelled the wait of a call whose job was gone, whose instance no longer
stood and whose completion was not among the stored events. The completion could stand in the intake at that moment, behind
deliveries that the pass had not taken in: a seeking pass runs its walk behind one chunk of 30 deliveries a source. The
task's next run then read a cancelled call and made the call again, so the work of a finished call was done twice.

An outside measurement of 22 December (the fixed head of entry 480's draft and the default branch, the in-memory stores, one
host, made cases of one run) read the wait `Cancelled` with its answer unread in each made cell where 30 or more deliveries
stood ahead of the completion and the call's instance was released. The state arises at the first pass behind a restart
with a backlog, over a sandbox and a compute that keep no job across it, and where an instance ends beside a backlog.

A source's *take* is its latest chunk in a seeking pass and its one call of `intake_into` in a take-in. A *gone sight* of a
wait is the point of `walk_open_calls` at which `serve_parked` asks the worker's closure: the job is gone, no instance of the
wait's limit is live and no completion of the wait stands among the events. A pass is *clear* where every source of the
worker has an entry in `reached` at or past the position that `Intake::last` answers for it. A *kept* wait is one whose note
the walk took.

## The rule

Ahead of a wait's deadline `walk_open_calls` cancels a parked call at a gone sight only once every source that the worker
reads has taken in each delivery that stood in it at the walk's first gone sight of that wait.

1. *The first sight.* At a gone sight of a row of its page the walk asks `last` for each source that the pass has read, in
   the row's own turn, behind the probe and the search for a completion. This holds for a row whose wait's deadline is later
   than the walk's own reading of the clock and whose completion the take did not defer. A row whose wait is kept already
   asks nothing and stays `Open`. Where the pass is clear, the cancel goes on in that pass, with the record store calls of
   entry 480's form. Else the wait stays `Open` with no attempt of the cancel. The worker drops whatever note stands for the
   wait, takes a new one from those answers by `reached_note` and marks it as the walk's: the wait is kept.
2. *A failed call of `last`* takes no note. The wait stays `Open`, a later walk meets it as at a first sight, and the
   failure is told on the source's cursor, as entry 480 states.
3. *A row at or past its deadline*, by the walk's reading, and a row whose completion the take deferred go on as before.
   `cancel_parked` leaves the first `Open`, and the deferral leaves the second `Open`.
4. *Every call of `walk_open_calls` serves the kept waits first*, also between two walks. With none kept and no walk due it
   returns behind its clock reading, as before. Else it reads the store's scope row, asks `last` once for all kept waits and
   calls `reached_note` for each. A source that did not read at the first sight joins the note there, at the first later
   call in which it has read.
   Where every source has an entry in `reached` and has reached its noted position, the worker loads the wait, drops the
   note and serves the wait as the page serves a row. So the cancel is stored only where the call is still gone, the take
   deferred no completion of it and the clock stands ahead of the deadline. The note stays for the next call where a source is
   unread, a noted position is not reached, the call of `last` fails or the load of the wait fails. The ticket's item 1.3 does
   not name the failed load: its case is this entry's.
5. *A later round of a pass runs no walk*, as entry 461 has it. A kept wait is served in the first round of the next pass or
   in the next take-in.
6. *A missing payload.* A kept wait whose serve answers `PayloadMissing` puts its key on the lost list, as a row of the page
   does.

**The change against the published ticket.** Its Scope item 1.1 orders the ask "once in a call of `walk_open_calls`", and its
item 7 states that cost. Its item 1 promises the wait each delivery that stood in a source at the walk's first gone sight of
that wait. With two gone calls on one page the two part: the second row was judged by answers asked ahead of its own sight,
so an answer appended in between was not waited for. The lead ruled on 24 December that item 1 is kept whole and that item 1.1
reads as once for each wait's first gone sight. The due walk of entry 480 keeps its one sample for each read of the due page.
There the wait's deadline has passed, so an answer that arrives behind the sample arrived behind the deadline. Here the wait
stands ahead of its deadline, and a cancel with the answer unread is the loss that this entry removes.

Its Scope item 8 orders the sentence that the walk meets no note of the hold ahead of a deadline, and its items 1.1 and 2 order
no drop of such a note. A write that moves a wait's stored deadline makes that sentence false. The lead ruled on 24 December,
behind review round 1, that the walk drops the note at its first gone sight. Review round 2 found the same state in the due
walk, which drops the note as well. Both stand under "The notes".

## The notes

The notes are entry 480's: one map, `noted`, and one bound, `NOTED_WAITS`. Each note carries a flag that the walk sets, and
the walk serves flagged notes alone. The walk adds two comparisons. The clear pass compares the answers of `last` with
`reached` and needs no note. The test that every source has an entry in `reached` stands in the clear pass and in the
service of a kept wait. Marking a note tells the worker that the map may hold kept waits. Without that indication the walk
skips the scan. A resting walk that scans and finds no marked entries clears the indication, so removing the last marked
entry costs at most one empty scan during the rest period.

*At a due row the due walk drops a flagged note first*, ahead of the roads of a stale row and of a deferred completion. The
hold then takes its own note at that due sight, so entry 480's rule holds for a kept wait as for any other. The second leg
of case G5 is the reason for the flag: the walk notes the wait behind 40 repeats, then 64 repeats and the answer arrive ahead
of the deadline. With the walk's note in the place of the hold's, the first pass at the deadline finds the note reached and
stores the timeout with the answer unread. An outside measurement of 23 December read the same on a scratch form with one
map and no drop: the wait was timed out in the first pass past the deadline, with its answer unread behind 30 or 40 repeats.

The hold notes a wait at or past its deadline, so a note of the hold could stand ahead of a deadline by two roads.

- *The store's clock goes back.* The contract of the record store port, `crates/tod-core/src/ports/record_store.rs`, closes
  this road: "Readings of `now` on one handle form a nondecreasing sequence." No case is built for it. The walk's drop, below,
  does not ask by which road a note came.
- *A write moves the wait's stored deadline to a later time.* No verb of the kernel makes that write today. Each case of this
  state lays it by a peer's write.

The worker drops the older note at two places, so its positions, of a due sight of the older deadline, decide neither the walk's
cancel nor the timeout at the new deadline.

- *The walk, at the first gone sight ahead of the deadline*, where the pass is not clear and `last` answers. It then notes the wait
  anew. With the older note marked in its place, the cancel comes once the take is at the older positions, with an answer above
  them unread. Where the call of `last` fails, or the pass is clear and its cancel does not commit, the hold's note stays,
  unmarked.
- *The due walk, at a due row.* A note of the hold keeps the deadline that the row held when the note was taken, in the field
  `due`. The due walk drops a note whose deadline differs from the row's and notes the wait anew. This covers a clock that goes
  straight to the new deadline, a call of `last` that failed in the walk, and a walk at rest. With the older note in place the
  timeout is stored in the first take at the new deadline, with an answer that came ahead of it unread. A note of the walk holds
  no deadline, so the one comparison drops it as well. A note taken for the deadline that stands keeps its positions, as entry
  480 has it. The comparison reads the row of the due page. A write that moves the deadline later behind that read is met by the
  settlement's own reading: it stores no timeout ahead of the deadline that it loads.

A failed call of `last` at a due row takes no note, and that read of the due page stores no timeout.

Where the bound's clear drops the note of a kept wait, the next page of the walk that lists the wait meets the call as at a
first sight. That is a page of the walk under way where the wait stands ahead of the walk's cursor, and else a page of the
next period. A worker built anew holds no note.

## The store's pause

No serve of the walk starts where the store's scope reads paused at the call's one read of its row, so no cancel is stored
there. The service of the kept waits stands behind that read. Under such a pause the call returns and keeps its notes, and
the first call behind the resume serves them. A pause that commits behind the read does not stop the call, since the cancel's
commit does not read the scope row: see the limits.

## What stays

`crates/tod-kernel/src/tools/mod.rs`, every port, every record type and every stored form stay as they are. The waking pass
still cancels a gone call at once, through `serve_gone`.

## What the rule costs

Each row of this section and the next is read from the code, and no figure stands behind it, unless the row says that it is
measured. A measured row is an outside seat's read of its own scratch build of the rule over the fixed head of entry 480's
draft: the in-memory stores, one host, made cases of one run.

- *The calls.* Each gone wait asks `last` once a source that read, at its first sight ahead of its deadline, also where
  nothing stands unread. A call of `walk_open_calls` with kept waits reads the store's scope row once and asks `last` once a
  source that read, for all of them. A take with a due sight of entry 480 beside it asks once more. The service of a kept
  wait costs one read of its row and one more serve. A pass with neither a gone sight nor a kept wait makes the calls it
  made before.
- *A later cancel.* A gone call with no answer, with deliveries unread at its first sight, is cancelled at a later pass: the
  first whose first round finds the take at the note. The walk runs in a pass's first round alone, so a pass that reaches
  the note in a later round does not cancel. Through the service, behind a drained intake, the next pass comes with the next
  wake or one idle period on, where the walk before cancelled in the pass of the first sight.
- *A failing `last` beside a page.* Each gone wait of the page asks in its own turn, also behind a call that failed for an
  earlier row, since the calls judge different waits and a later one can succeed. A page of 64 gone waits ahead of their
  deadlines can so make 64 failing calls for one source. Each can move that source's cursor by one, where no newer check or
  failure stands on it and the store takes the write. A failed call takes no note, so the next period repeats them.
- *A failed serve.* In the service of a kept wait the note leaves ahead of the serve, so the service gives each note one serve, as
  a row of the page gets one. A kept wait that the page lists is served there with its note in place, and it stays kept. The note is
  no promise to try until a cancel commits: a serve can answer `Unavailable` for a cause that stays, such as a stored command
  whose bytes do not match their hash, and a kept note would repeat it in each pass. A failed load of the wait keeps the
  note, since no serve has begun. The note is gone as well behind a serve that ends with nothing done, as where the sandbox
  is out of reach or the take deferred the wait's completion. A clear pass whose cancel fails takes no note either. In each
  of these states the wait stays `Open`, and the next page of the walk that lists it meets it as at a first sight: the page
  of the same call where a walk is due or under way and lists the wait, a later page of that walk, or a page of the next. A
  note taken there holds later positions.

## The limits

- *An answer appended behind the first sight is not waited for.* Measured with 30 and with 40 deliveries ahead of it: the
  wait reads `Cancelled` in the next pass, with the answer unread. With 0 and with 29 it reads `Completed`. The note holds
  the positions of the first sight, so a call with no answer is cancelled inside a bounded count of passes.
- *The window of the ask.* The note holds what `last` answered in the row's own turn. An answer appended between that ask and
  the note, or between that ask and the commit of a cancel in a clear pass, is not waited for.
- *A source that does not read, a failing `last`, and a take that ends ahead of its commit pass after pass* (limit (d) of
  entry 480) each hold every cancel of the walk ahead of a deadline. The wait then falls due. The due walk times it out
  behind a source that does not read, and holds it `Open` in the other two states, where the walk before cancelled within
  one period.
- *A waking pass of the task* still cancels a kept wait with its answer unread. Workers of one store that read other sources
  stay the limit that entry 480 states.
- *The notes.* A kept wait that its answer settles, or that a waking pass or another worker ends, keeps its note until a call
  in which every source has read, the take is at the note, `last` answers and the load of the wait succeeds. A pause of the
  store keeps the note as well. While it stays, each call of `walk_open_calls` reads the store's scope row and, with no
  pause, asks `last` once a source that read, also between two walks.
- *The work of one call.* One call serves every kept wait whose note is reached, and `NOTED_WAITS`, 4,096, is its one bound. A
  take-in beside a held run makes those serves ahead of the run's next renewal, where a walk's page before was at most
  `RunLimits::page` rows. Each serve probes the sandbox at most once, and submits at most once: where the job is gone, an instance
  of the wait's limit stands again, and the checks of the task, its scopes, the stored command and the clock pass. A serve whose
  task is no longer parked does neither. The 4,096 counts kept waits, and no sandbox call and no time.
- *A pause behind the read.* A pause that commits behind the call's read of the scope row stops neither the service of the
  kept waits, up to 4,096 of them, nor the walk's page behind it. Before, it was the page alone. This bounds waits, and no
  time.

## The form tried first

The first form noted only the sources that read in the pass, and the outside seat measured it. It stored a cancel under a
paused scope. It also cancelled a call whose answer lay in a source whose read failed at the first sight. So the service
stands behind the pause check, and both comparisons ask that every source has an entry in `reached`.

## The landed sentences this entry makes false or narrows

Each entry named here keeps its bytes. Each sentence is quoted whole, with what holds now beside it. The line is the one it
begins on at this ticket's base.

**Of `288-a-stored-tool-call-whose-job-is-gone-is-served-again.md`.** "The walk's cancel waits" stands below for: ahead of the
deadline the walk's cancel waits until every source of the worker has taken in each delivery that stood in it at the walk's
first gone sight of the wait.

- Line 40, a row of its table: "| the task holds no instance whose limit is the wait's deadline, the search finds no pending
  completion of the wait and, in the walk, the same take-in deferred no completion of it | the wait is cancelled; nothing is
  submitted |". Now the walk's cancel waits.
- Line 45: "The third row reads no command: a call whose task holds no instance of the wait's limit is cancelled whatever
  the blob store holds, and the second row's clause on a blob store that holds no command is for a call whose instance still
  stands." Now the walk's cancel waits, and it still reads no command.
- Line 85: "The search and the cancel's commit are separate operations, so a result stored from the search's first read to the
  cancel's commit does not hold it (limit 8)." Now a result that another worker stores behind the search and ahead of the
  row's ask of `last` holds the walk's cancel, since this worker's take has not reached it.
- Line 91, its second sentence: "This covers the completions that take-in observed: a stored result that the search misses and
  that no source page of the take-in showed does not hold the cancel." Now, ahead of the deadline, such a result holds the
  walk's cancel where its delivery stood above the position that this worker's take had reached when the row asked `last` at
  the wait's first gone sight. A result appended behind that ask still does not, and the waking pass's cancel stays as it is.
- Line 175, its second sentence: "In a take-in whose walk is due or under way, behind the period's check and ahead of the
  page read, the walk reads the store's scope row as `claim` does, through `Kernel::load_store_scope`." Now a take-in between
  two walks reads that row too where a wait is kept.
- Line 184: "The read holds for a pause that stands when the walk reads the row: a pause that commits behind the read does not
  stop that take-in's page, at most one page of calls, and a submit that the sandbox took is not taken back." Now such a pause
  does not stop the service of the kept waits either, which stands ahead of the page and is bounded by `NOTED_WAITS`.
- Line 189: "A call whose serve fails (a read of its rows, of the instances, of the task's chain, of the command, of the clock or
  of the stored completions, the repeat's read denial, or the cancel's commit) is passed: the error is dropped, the cursor moves
  behind its row, and the walk goes on, as the due walk goes on behind a failed settle." Now the service of a kept wait drops the
  error as well, and there no cursor moves.
- Line 192: "The next walk meets the call again." Now the page of the same call, or a later page of the walk under way, can meet
  a kept wait whose serve failed.
- Line 202: "On the other paths (a repeat, a walk of the parker itself, a cancel behind an expired kept lease) the period is
  the added delay itself." Now a cancel that waits comes one or more passes behind the walk that first sees the call.
- Line 204: "A take-in in which no walk is due makes one read of the store's clock more than before and no other call." Now
  that holds where no wait is kept.
- Line 205: "A take-in in which a walk is due or under way makes one point read of the store's scope row, and under a pause no
  further call of the walk." Now a take-in with a kept wait makes the same one read, also between two walks.
- Line 209, its second sentence: "Where no such instance stands it costs one search of the wait's stored pending events and,
  where the wait is cancelled, two point reads and one commit; a plan of the cancel that judges again costs one read of the
  instances and one search more." Now, ahead of the deadline, the walk also asks `last` once for each source that read, at
  the wait's first gone sight.
- Line 211: "Walks start at least one period apart and read one page a take-in, so each worker probes each parked tool call
  once a walk, and the gap between two probes of one call is one period and the take-ins of the walk that reaches it; a
  repeat costs one submit." Now a kept wait's call is probed once more when its note is reached, between two walks or beside
  one, and submitted once more there where an instance of the wait's limit stands again and the checks pass.
- Line 213: "A call that the sandbox does not take is submitted once a walk, by each worker, until its deadline." Now the service
  of a kept wait can submit it once more for each note that is reached, on the same conditions, between two walks or in a take-in
  whose page submits it again. Each such submit carries the same job id.
- Line 241: "The kernel submits it again under its own id where its probe reads `Gone`, and cancels its wait where the task
  holds no instance of the wait's limit and the search finds no pending completion." Now the walk's cancel waits.
- Line 285: "A call that the sandbox refuses every time, as one whose stored command it does not accept, is submitted once a walk by
  each worker until its deadline." Now the service of a kept wait can submit it once more for each note that is reached, as at
  line 213.
- Line 290: "A call whose serve failed in a walk, and a call made behind a walk's first page on a new instance, wait for the next
  walk as well." Now a kept wait whose serve failed in the service can be met by a page of the walk under way, as at line 192.
- Line 299, its second sentence: "An instance that has ended at its limit and that `held` no longer lists is a lost instance
  to the rule: its call's wait is cancelled where a walk or a waking pass meets it ahead of the due walk's timeout, so a wait
  at or past its deadline ends `Cancelled` or `TimedOut` by which pass comes first." Now a walk that meets it ahead of the
  deadline can leave it `Open`, and the wait can then end `Completed` or `TimedOut`.
- Line 303: "Each worker walks on its own count of store time, so two workers each probe a parked call once in each of their
  walks." Now each also probes its own kept waits when it serves them.
- Line 314: "The rule's cancel is held behind a stored completion that its search finds and, in the walk, behind one that the
  same take-in deferred." Now it is held, in the walk and ahead of the deadline, behind the unread deliveries as well.
- Line 315: "A result that the intake has not stored yet, as one that stands in the source behind a backlog, does not hold it:
  its wait is cancelled, the result then ends `Handled` with no row changed, and the run makes the call a second time." Now a
  result that stood in a source when the walk asked `last` at the wait's first gone sight ends the wait `Completed`. One
  appended behind that ask can still lose its wait, and a waking pass still cancels beside either.
- Line 317: "This needs the call's instance to be lost while the result is still under way to the store." Now the walk needs
  more: the result was appended behind that ask.
- Line 318: "The same holds for a result that another worker stores from the rule's search's first read to its cancel's
  commit." Now it holds for one stored behind that ask, as at line 85.
- Line 320: "Over adapters that lose every job and instance at a restart, as the workspace's in-memory ones do, the restarted
  host's first walk cancels one lost call of each parked task that it reaches ahead of the call's timeout, one page of open
  waits a take-in, and stores the task `Pending`; the task's other open calls, and the calls of each task that was running,
  are cancelled at its next wake." Now that first walk cancels them where its pass is clear, and else keeps their waits.
- Line 324, its second sentence: "A worker whose adapters are another backend, as a second process over the workspace's
  in-memory adapters is, reads every other worker's parked call as gone with no instance and cancels its wait, one call a
  parked task in each of its walks, the first starting at its first take-in; in its waking pass it does the same for a task
  it took over." Now such a worker's walk cancels behind the unread deliveries of its own sources.
- Line 373: "A call whose instance is gone is cancelled at once: the form that leaves its wait open until its deadline, up to
  a sandbox term, holds a wait that nothing can complete, and over the in-memory adapters every restart is that state." Now
  the walk cancels it at once where its pass is clear. Else the wait stays `Open` for the passes that its note needs, since a
  delivery that stood unread can complete it.

**Of `461-a-later-round-of-a-seeking-pass-runs-only-what-it-has-to-act.md`.**

- Line 80: "No chunk changes the sandbox's report that the walk reads (`serve_parked`), and a stored completion is settled by
  its round's pending page." Now a later round's chunk can bring the take to a kept wait's note, and the cancel then waits
  for the next pass.
- Line 81: "The skip matters in a later round that has a ground beside open calls: without it such a round probes a page of
  open calls." Now the skip also puts off the service of a kept wait whose note that round reaches.

**Of `276-a-held-run-s-pass-takes-in-at-a-bound-of-1-000-ms.md`.**

- Line 179: "The sentence that the worker "does one bounded piece of work in a pass" (#72's decision 4 and
  `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`) stands: a pass at the bound makes one take-in of at most one
  page a source and one relay, as a seeking pass makes its bounded rounds of intake and claims (#418)." Now the one take-in also
  serves each kept wait of the worker whose note is reached, beside the walk's page and ahead of the relay. The work stays bounded:
  `NOTED_WAITS`, 4,096, bounds the count of those waits. The arrivals that a take-in takes from a source do not change.
- Line 208: "The take-in's own time lies between the pass's judgments and its relay, under the run's
  lease, where before this entry the worker held no run while it took in; one take-in is at most one page a source." Now that
  time holds the service of the kept waits as well, up to `NOTED_WAITS` of them.
- Line 213: "The due waits and the walk of open calls drain at one page a take-in too, and a completion search that resumes
  leaves the rest of the due page to a later take-in." Now a take-in also serves every kept wait whose note is reached, beside
  the walk's page.

**Of `384-what-the-mutation-runs-of-ticket-384-added.md`.**

- Line 20: "This entry reads it as equivalent over the ports, with no case, since one take-in meets no key twice:". Now one take-in
  can meet the key of a kept wait twice. Where an instance of the wait's limit stands again and the stored command reads absent,
  the service of the kept wait puts the key on the lost list and drops the note, and the walk's page of the same call can serve the
  wait again. The test of `contains` in `lose` then keeps the key once, and a case holds it.
- Line 28, one of the grounds for it: "The walk reads one page in a take-in and names a wait by its own key." Now the walk also
  serves the kept waits in a take-in, ahead of its page, and can name one wait in both.

**Of `418-a-seeking-pass-claims-behind-each-chunk-of-its-take-in.md`**, line 109: "Of
`384-what-the-mutation-runs-of-ticket-384-added.md`, which reads the test of `contains` in `lose` as equivalent "since one
take-in meets no key twice": one take-in still meets no key twice, but a pass of several rests meets a pending event whose
payload is lost at each of them, and `lose` keeps its key once." Now one take-in can meet a kept wait's key twice, as above.

**Of `480-a-due-wait-is-timed-out-only-behind-every-delivery-that-stoo.md`**, by the first words of each sentence.

- "A due wait's timeout is stored once each source that is not unread has reached the position that `last` answered for it at
  the wait's first due sight at which that source was not unread." Now the first due sight is that of the deadline which the row
  holds: behind a write that moved the deadline, the due walk notes the wait anew.
- "2. *The note.*": "In `noted`, in memory alone, the worker keeps for each wait a last position of each source." Now it
  keeps two fields beside them: a flag, which says that the walk took the note, and the deadline of the row for which the hold took
  it.
- "It takes a source's position at the first due sight of the wait at which that source is not unread, so a source that was
  unread at the wait's first due sight joins the note at the first due sight behind a take that reads it." Now the walk of
  open calls takes positions as well, at its first gone sight ahead of the deadline and at each later service of the kept
  wait.
- "Each position is taken once: later appends and later answers do not move it." Now that holds within one note. The hold's
  first due sight drops the walk's note and takes the positions anew, and the walk's first gone sight does the same with a
  note of the hold. So does the due walk with a note that the hold took for another deadline.
- "The note leaves when the wait's timeout is stored, and where the settlement answers that the wait is settled already." Now
  the walk's note also leaves at the wait's first due row and at the service of the kept wait. A note of the hold also leaves at
  the walk's first gone sight ahead of a deadline, where the pass is not clear and `last` answers, and at a due row that holds
  another deadline.
- Line 121, in limit (c): "Each source joins once while the note stands: the clear of limit (e) and the new worker of limit (f) note
  the wait again at later positions." Now the walk's first gone sight and a due row of a moved deadline note it again at later
  positions as well.
- "A pass with no due sight makes the port calls it made before, in their order, with one exception: a walk that reaches the
  cancel of a parked call reads the store's clock once more for each attempt of that cancel that reaches the deadline's
  check." Now a pass with a gone sight ahead of the deadline or with a kept wait makes the calls named under "What the rule
  costs" as well.
- "6. *The bound.*": "A note whose wait a completion settles is met at no later sight, so `NOTED_WAITS`, 4,096, bounds the
  notes." Now the walk meets the note of such a wait in each of its calls where the note is its own, and drops it in the
  first in which every source has read, the take is at the note, `last` answers and the load of the wait succeeds.
- "Where a new note would pass it the worker drops them all, and each dropped wait is noted anew at its next due sight." Now a
  kept wait dropped there is noted anew at the walk's next gone sight.
- "With more than 4,096 notes under a feed that outruns the take, each overflow notes every held wait anew at a later
  position, so a wait's timeout has no bound in that schedule." Now the walk's notes count toward the bound, and the cancel
  of a kept wait has no bound in that schedule either, ahead of its deadline.
- "No case reads the bound through a pass, and none reads a note that stays behind a stored timeout." Now case G7 reads that
  the stored timeout takes the note away, and a unit case reads the bound through one call of the walk's page and one of the due
  page. No case reads it through a whole pass.
- "Where the backend's clock reads later, the instance ends while the store still reads ahead of the deadline, and a walk in
  that window cancels the wait with its answer unread, as `288-a-stored-tool-call-whose-job-is-gone-is-served-again.md` has it
  for a lost instance." Now a walk in that window cancels the wait only behind the deliveries that stood unread.
- "The control leg of case N8 holds that end at 1 ms ahead of the deadline." Now that leg has nothing unread, and it holds
  the cancel in the pass of the first sight.
- "A later ticket of the kernel's list changes what the walk does ahead of the deadline, and it will move that leg by name."
  This is that ticket.
- "- N8, `a_held_wait_of_a_gone_call_is_left_open_by_the_walk_of_open_calls`: a parked tool call's wait, due and held, its
  instance ended at its limit, the walk's period over, and the answer behind 64 repeats." Now that describes the legs at the
  deadline and 1 ms past it. The four legs 1 ms ahead of it push nothing ahead of the first pass.
- "A second leg starts the walk 1 ms ahead of the deadline: the clock passes the deadline behind the walk's first reading, or
  behind a conflict of the cancel's first commit, or fails at the cancel." Now each of these pushes the answer behind its
  first pass.
- "Against a pass whose walk lists no row, the first pass of each leg reads the store's clock once more for each attempt of
  the cancel." Now the legs 1 ms ahead of the deadline are compared with such a pass of their own fixture.
- "A control leg leaves the clock 1 ms ahead of the deadline for the whole first pass: the wait reads `Cancelled`, so the
  fixture reaches the cancel." Now it does so with no answer pushed and nothing unread.
- Line 253: "Now a failed `last` beside a due wait moves it by one more." Now a failed `last` at a gone sight ahead of a
  deadline or beside a kept wait moves the cursor's row by one more as well.
- Line 211, its second sentence, on the case that was named
  `a_due_wait_times_out_at_the_first_rest_ahead_of_its_completion_in_the_next_chunk`: "It keeps its name." Now it is
  `a_due_wait_is_held_at_the_first_rest_and_ends_completed_by_its_completion_in_the_next_chunk`, which says what the case
  asserts. No line of its body changes.
- Line 332: "It is `a_due_wait_times_out_at_the_first_rest_ahead_of_its_completion_in_the_next_chunk`." Now that case stands
  under the same new name.

## The cases

One landed case changes what it plays, `a_held_wait_of_a_gone_call_is_left_open_by_the_walk_of_open_calls` (N8 of entry 480).
A second one changes its name alone, to
`a_due_wait_is_held_at_the_first_rest_and_ends_completed_by_its_completion_in_the_next_chunk`: its body and its verdict stay.
The ticket's Scope item 5 lets no second case change. The lead ruled the rename on 23 December, since the old name says the
opposite of what the case asserts since entry 480.

The four legs of N8 that start 1 ms ahead of the deadline are laid anew on a fixture that pushes nothing ahead of the first
pass, and each keeps the expression it pinned. The control leg reads `(WaitState::Cancelled, [2, 2, 1])`: a call with no
answer and nothing unread is cancelled in the pass of its first sight. Under the rule, over the fixture as it stood, that leg
reads `(WaitState::Open, [1, 2, 1])`. The three legs that move or fail the clock push the answer behind that pass and end
`Completed`.

Two legs of landed cases in `crates/tod-kernel/tests/acceptance_p5_takeover.rs` keep their bytes and reach less, since each
lays a delivery inside the probe and the hold then keeps the wait `Open`.

- The leg "woken" of `walk_serves_nothing_for_a_task_or_a_wait_that_moved_behind_the_probe` no longer reaches the cancel's own
  read of the task. The task machine refuses that cancel's move of a woken task as well.
- The first leg of `walk_leaves_a_lost_call_whose_completion_stands_stored` no longer tells the order of the probe and the
  search apart. Its third leg holds the search.

The new cases G1 to G6 stand in `claim_behind_each_chunk` of `crates/tod-kernel/tests/acceptance_p5_loop.rs`. Each parks a tool
call, ends its instance and starts 1 ms ahead of the call's deadline with the walk's period over. A repeat is a delivery of a
handled key.

- G1, `a_gone_call_s_wait_stays_open_for_its_answer_behind_two_chunks`: the answer behind 64 repeats. The first pass reads the
  wait's row once and attempts no cancel, by the clock reads of a pass whose walk lists no row. The second ends the wait
  `Completed` with the answer `Handled`. A take-in behind it reads the store's scope row 0 times, so the note is gone.
- G2, `a_gone_call_with_no_answer_is_cancelled_once_the_take_reaches_its_note`: behind 40 repeats the wait reads `Open` and then
  `Cancelled`, with three reads of its row and one of the due index in the second pass. With nothing unread and the one call
  of `last` failing it reads `Open`, the source reads `Unreadable`, and the next pass asks no `last`, so no note was taken.
  Two take-ins over 100 repeats read `Open` and `Cancelled`. Two gone calls behind 40 repeats are both `Open` and then both
  `Cancelled`, with two calls of `last` in the first pass, one for each wait, and one in the second.
- G3, `a_kept_wait_is_cancelled_behind_the_store_s_pause_and_its_note_leaves`: under the pause the wait stays `Open` and the pass
  reads the store's scope row once. Behind the resume it is `Cancelled`. A paused take-in then reads that row 0 times, so no
  note is left.
- G4, `a_gone_call_s_wait_stays_open_for_each_source_of_two`: the answer behind 95 repeats beside a source read to a higher
  position, `Open` and `Completed`; then, for each of the two sources, the answer at the one whose read fails twice, `Open`,
  `Open` and `Completed`, no answer with 40 repeats at the one whose read fails once, `Open`, `Open` and `Cancelled`, and the
  answer behind 64 repeats at the one that reads in the first pass and fails in the second, `Open`, `Open` and `Completed`.
- G5, `a_kept_wait_that_falls_due_is_held_from_its_due_sight`: 40 repeats, then the clock at the deadline. With no answer the
  wait reads `Open` and `TimedOut`. With 64 repeats and the answer pushed ahead of the deadline, behind the first pass, it
  reads `Open`, `Open` and `Completed`.
- G6, `an_answer_pushed_behind_the_first_sight_does_not_hold_the_cancel`: the first limit above. The wait reads `Open` and then
  `Cancelled`, with the answer unread.
- G7, `a_stored_timeout_takes_the_note_of_its_wait_away`, in the test module of `crates/tod-kernel/src/worker/inbox.rs`: a due wait
  is held with its note, and behind the source's read to that position it is `TimedOut` with its note gone and the note
  of another wait in place. Review round 1 added that second note to the case. Its counts of the notes read 2 while the wait is
  held and 1 behind the timeout, where they read 1 and 0 before, and one more assertion finds the second note by its id. No
  assertion left the case.

Eighteen cases beside them hold parts of the rule that G1 to G7 leave open.

- `an_answer_appended_behind_the_ask_for_another_row_is_waited_for`: two gone calls on one page, and the second call's answer
  appended right behind the first row's ask. The second wait reads `Open` and then `Completed`. With one ask a call of the walk
  it reads `Cancelled`, with its answer unread.
- `a_kept_wait_outlasts_a_failed_read_of_its_row_and_a_deferred_completion`: where the load of the kept wait fails, its note
  stays, and the next pass cancels the wait. Where the take deferred the wait's completion and a peer moves that event to
  another task ahead of the search, the wait stays `Open`.
- `a_kept_wait_keeps_the_positions_of_its_first_sight_across_a_period_of_the_walk` starts 40,000 ms ahead of the deadline. A
  wait kept behind 100 repeats is met again by a second walk beside 64 later ones, whose row of it asks no `last`, and the
  next pass cancels it by the first note. A wait whose first call of `last` failed is cancelled by the next period's walk.
- `a_later_round_that_reaches_the_note_leaves_the_cancel_to_the_next_pass`: the pass's second round stores an event and reaches
  the note, the wait stays `Open`, and the next pass cancels it.
- `a_failed_last_at_the_first_sight_flags_no_note_of_the_hold`: a due wait is held with its note, a peer moves its deadline
  60,000 ms on, and the walk's one call of `last` fails. The wait stays `Open` with its answer unread and ends `Completed`, and no
  later take-in asks `last`, so no note is served. Under a form that hands the failed answer on to the note and the flag, the
  hold's note is marked as the walk's and the wait reads `Cancelled`.
- `the_walk_notes_anew_a_wait_that_the_hold_has_noted`: the same state, laid by a write that no verb of the kernel makes today,
  with `last` answering in the walk's one call. The wait reads `Open`, `Open` and `Completed`, and with no answer pushed `Open`,
  `Open` and `Cancelled`, which only a new note of the walk can store there. With the hold's note marked in its place it reads
  `Cancelled` in the second take-in, with its answer unread.
- `a_wait_whose_deadline_moved_is_held_from_its_new_due_sight`: the same state with the clock at the new deadline, moved there
  straight, or behind a take-in whose walk's one call of `last` failed. The wait reads `Open`, `Open` and `Completed`, and with no
  answer `Open`, `Open` and `TimedOut`. With the older note in place it reads `TimedOut` in the first take-in at the new deadline,
  with its answer unread.
- `a_kept_wait_that_falls_due_behind_its_note_is_held_from_its_due_sight`: the walk notes a wait behind 200 repeats, 70 more and
  the answer arrive ahead of the deadline, and the wait falls due with the take short of the walk's note. From there it reads
  `Open` in three take-ins and `Completed` in the fourth. With a second source that is unread at the walk's sight, so that the
  note lacks it, and 40 repeats in the first, it reads `Open` and `Completed`. With no answer each ends `TimedOut` in the same
  take-in. Each leg plays with no failed call of `last`, with one at the walk's sight and with one at the due sight. With the
  walk's note kept at the due row while the take is short of it, or while it lacks a source, the wait reads `TimedOut` with its
  answer unread.
- `a_note_of_the_hold_that_the_take_has_not_reached_leaves_where_the_deadline_moved`: a due wait is held behind 300 repeats, and
  with the take short of the hold's note a peer moves its deadline 60,000 ms on, a write that no verb of the kernel makes today.
  70 repeats and the answer follow. The walk meets the wait ahead of the new deadline, or the clock goes straight to it, each with
  no failed call of `last` and with one. The wait reads `Open` in four take-ins and `Completed` in the fifth. With no answer the
  fifth reads `Cancelled` on the walk's road, `Open` there behind the failed call, and `TimedOut` on the due walk's. With the
  hold's note kept while the take is short of it, the wait reads `Cancelled` or `TimedOut` in the fourth, with its answer unread.
- `a_row_that_is_clear_deferred_or_due_leaves_no_note_of_the_walk`: four states in which the walk's page takes no note. Each is
  read by its calls of `last` and by the next take-in, which reads the scope row 0 times: a clear pass that cancels, a clear pass
  whose cancel fails, a row whose completion the take deferred, and a row at its deadline.
- `a_note_taken_with_no_source_read_fills_once_the_source_reads`: the one source does not read at the first gone sight, so no
  source is asked. The source joins the note in the next take-in, and the one behind it cancels the wait.
- `a_failed_read_ahead_of_the_kept_waits_serves_none_and_keeps_each_note`: the take-in in which the walk's read of the scope row
  or of the clock fails loads no kept wait, and the next one cancels it.
- `a_page_of_the_walk_and_a_due_page_at_4_096_notes_each_drop_every_note`, beside G7: with 4,096 notes, half of them the walk's, the
  walk's page notes a new wait alone, the next page notes a wait anew whose dropped note is reached, and at 4,096 notes again the
  due page notes a wait alone.
- `each_kept_wait_is_served_by_its_own_note`: two gone calls whose notes stand 64 deliveries apart, in both orders of their
  ids. The take between the two notes cancels the first alone, and the second ends `Completed`. Two further legs: the first
  wait falls due while the second is kept, and the load of the first fails while the second is served.
- `a_failed_last_holds_the_row_or_the_service_that_asked`: of two gone calls on one page the first one's ask fails and the
  second is cancelled in that take-in, and with both failing both stay `Open`, with one move of the cursor for each failure.
  Beside a second source that read late, a failed `last` in the service of a kept wait holds its cancel, and the wait ends
  `Completed` in the next take-in.
- `a_kept_wait_whose_serve_fails_is_met_anew_by_the_walk_s_next_period`: with an instance of the wait's limit standing again
  and its command read as absent, the service of the kept wait puts its key on the lost list, and beside a walk that is due
  the page serves it again and the key stands there once. Where the read of the task fails behind the load of the wait, the
  wait stays `Open` with no note, and the next period cancels it.
- `the_note_of_an_answered_wait_stays_until_every_source_has_read`: a kept wait ends `Completed` beside a source that does not
  read. The next take-in reads the scope row once and asks `last` of the one source that read, the one in which both read asks
  both, and the one behind it does neither.
- `one_take_in_serves_every_reached_wait_past_a_page_and_past_a_later_pause`: 65 kept waits at one note, and a pause that
  commits behind the call's read of the scope row. One take-in cancels all 65. It holds two stated limits.

## What waits

Each of these is outside this entry: a wait for an answer appended behind the first sight; a wake of the idle wait for a kept
call; a holder behind its lease's loss and the release at a clean stop; and the rule through the service's entry under a
unit.
