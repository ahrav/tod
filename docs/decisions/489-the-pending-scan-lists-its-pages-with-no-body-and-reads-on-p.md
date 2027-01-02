# The pending scan lists its pages with no body and reads on past held tasks' goal events
Area: Worker loop

This entry amends the pending scan of `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md` and of
`472-a-seeking-worker-passes-by-the-tasks-it-knows-to-rest-at-the.md`, and the page's check of
`82-the-take-in-refuses-a-page-outside-the-port-s-contract.md`. Under entry 472 each page of a source's pending events
came with every event's whole record, and a page that held a row the scan takes ended the scan for that call. "The two
limits of entry 472 that this entry closes", below, holds what an outside measurement of 22 December 2026 read of both.

A *listed row* is a `PendingEvent`: an event's id, its task, its correlation id and its compartment. A *goal event of a
task* is a listed row with a task and no correlation id. The scan *passes by* a goal event whose task the worker's
resting set holds, and it *takes* every other row. A *held* event is a goal event whose task is `Running` under another
worker's live lease.

## The form

1. *The listing.* `take` of `crates/tod-kernel/src/worker/inbox.rs` asks `RecordStore::pending_of` for each page of a
   source's pending events and makes no `records_with` call. The order of a take-in's indexed reads stays: the pending
   summary where a scan starts, a listing, also behind a summary of 0, and the due page behind the sources. By the port's
   contract (`363-the-record-store-port-lists-a-source-s-pending-events.md`) a listed row holds four fields of an event
   that read `Pending` in that source at the listing, with neither its body nor its version. `take` refuses a page with
   more rows than its limit, or with an id that does not rise strictly above the cursor and above the row ahead of it.
   The source's scan then ends for the call and keeps its cursor, as behind a failed read. That each row is a pending
    event of the source is the port's own answer. A take offers the listed correlation id: intake copies it from the
    arrival when it creates the event, and every kernel verb preserves it.
2. *A taken row is read ahead of each write.* A listed row decides three things with no read of its event: that the scan
   passes it by; that a goal event stays as it is, where the task that the row names does not read `Cancelled` and well
    formed; and what the deferred list below holds back. Binding and retirement use the event record read at that step;
    settlement checks the event against the wait named by the listed correlation id.
   - *A goal event of a task* goes to `retire` with its listed task. Each attempt reads the task's row first and goes on
     only where it reads `Cancelled` and well formed, so beside any other task no event is read. It then reads the event,
     and it ends with no commit unless the event reads `Pending`, names that task and carries no correlation id. The
     commit is the one of entry 82: the event's put under the version read, beside a check of the task's version.
   - *Any other row* is bound by `bind_event`, which reads the event itself. A row with a correlation id is then offered
     to its wait. Where its event is gone, `bind_event` answers that it found none, and the row is not offered, deferred or
     lost.
   - *The deferred list* holds listed rows. A wait is judged against a row by the row's correlation id, its compartment
     and its task, which is none or the wait's. As before, a row that counts for a wait withholds the wait's timeout,
     drops the wait's saved search position where the row sorts at or before it, and holds back the cancel of a parked
     call. The due walk offers no event that stands in the list.
3. *The read-on.* Behind a page `take` lists the source's next page in the same call where every row that it took from
   the page is a goal event of a task, and where the take of the page changed none of the counts `bound`, `offered`,
   `retired` and `settled` and not the length of `lost`. The counts are read ahead of the page's rows and behind them. The
   read-on of entry 472, past a page passed whole, is this rule with no row taken. It ends at
   - (a) a page with a taken row that is no goal event of a task,
   - (b) a page whose take changed a count,
   - (c) a page on which the retire of a row answered an error: a failed read of the task's row or of the event, a commit
     that fails for another reason than a conflict, and eight conflicts in a row,
   - (d) a listing that failed or that item 1 refused,
   - (e) the 64th page listed for the source in the call, `READ_ON_PAGES`,
   - (f) the scan's last page: its last counted one, or one shorter than the limit,
   - (g) in a seeking pass's take, a page on which the retire read a task that is `Pending` or *run out*. A run-out task
     reads `Running` under a well-formed lease whose expiry stands before the pass's reading of the store's clock, and it
     does not rest at the restart bound. The retire reads that row for its own test, and it takes the reading that the pass
     stored ahead of its take, so this end costs no call. `take_in` reads on past such a page.

   An *ending page* below is one of kind (a), (b), (c) or (g). The rest of its rows are taken as before. A pass whose claim
   ends with no grant, no pause and no failed call reads mid-way behind an ending page and behind (e) where the cursor
   stands. Behind (d) it does not, and behind (f) only another cursor makes it so. So a pass that lists 64 pages of held
   events with more counted behind them reads mid-way, and the service's loop steps again with no wait. Two bounds stay.
   Ending pages move the scan one page a pass, as before. The count of `MIDWAY_PASSES`, 64, stays too, so beyond 64 passes
   of 64 pages one idle wait stands.
4. *Why a `Pending` or a run-out task ends it.* The rule passes goal events that stand for long: those of tasks under
   another worker's lease and those of tasks at rest. A `Pending` task waits for a claim alone, and so does a run-out one. A
   seeking pass makes its take ahead of its claim, so without end (g) each claim would first read the rows of up to 4,096
   tasks that wait for theirs. With it a pass beside such tasks reads one page of them a source, as before, and ends in a
   claim where its walk reaches one.
   - *No held or resting task reads `Pending`*, by the code. `claim` stores `Running` in the commit that sets the lease and
     raises `grants_since_step`, and nothing else raises that count. A task becomes `Pending` as `bind_event` makes it, with
     a count of 0, or out of `Waiting`. It enters `Waiting` by a step's park alone, and each step stores the count as 0. So a
     task whose count stands at the restart bound is `Running` until a step or a cancel ends its stand.
   - *A run-out task* is one whose wake ended with neither a park nor a finish, such as behind a runner that refuses its
     submit, and whose lease then ran out. Two outside measurements of 23 December, on this draft's production code ahead of
     the rule, are its reason. A pass that claimed one of 4,000 such tasks made about 4,080 record store calls where this
     ticket's base makes 144, and all 4,000 were done behind 53.5 s where the base takes 26.5 s. Through the service's entry,
     with a runner that refuses every submit beside 4,000 goals, a claiming pass made 4,079 calls where the base makes 143,
     and no task came to stand at the restart bound inside 323 s where the base brings all 4,000 there in 247 s. The loop took
     one idle wait and then none for 293 s, so a stop that it reads at an idle wait did not return inside 15 s, where the base
     returns in 124 ms. An outside measurement of 24 December read the code that holds the rule. The rule brings every refused
     task to the restart bound in the base's time, and a claiming pass beside run-out leases back to the base's cost. It does
     not bring back the loop's idle waits in that state: beside 4,000 refused tasks the loop takes 0 to 2 idle passes in each
     30 s and beside 6,000 none for 240 s, so a stop laid there is still read late. "The limits" hold the rows, the rule's
     own price and that stop.
   - *What reads on as before*: a task whose lease still runs at the pass's reading, one whose lease stands exactly at its
     expiry, one that rests at the bound, a `Waiting` one, and one with half a lease, which `claim` refuses. A later round's
     take judges by the same reading as the first, so a lease that runs out inside a pass ends a read-on from the next pass
     on.
   - *A task that this worker cannot claim yet* is one that parked and was settled while its last holder's lease still runs,
     or any `Pending` or run-out task under the store's pause. In a seeking pass a page with such a task's pending goal event
     ends the read-on too, and the pass can then end with no claim, one page further, as before this entry. Where its claim
     answers `Paused`, the pass reads not mid-way.
   - *The end holds for a seeking pass's take alone*, since the claim that follows it is the reason. A later round's take
     holds it too, though that round can find no ground for a claim. `take_in` has no claim behind it: it runs beside a held
     run once per 1,000 ms at most, and at each step of the service that finds the store paused. There a completion or an
     arrival behind 100 pages of `Pending` tasks' goal events is reached in the second take-in, where one page a take-in
     would need about 100. An outside measurement of 23 December on this draft's production code read both sides of it. A
     completion behind 6,400 such events settled at the second take-in, where the same code with the end on every take needed
     74. A take-in beside 4,000 such events and a held run then made 4,073 to 4,078 record store calls and took 15.1 to 24.9
     ms on disk, where that code made 74 to 79 calls in 2.4 to 13.0 ms. It comes at most once a second while such a backlog
     stands beside a held run, and it runs under the run's lease.

The rule of the resting set, the claim walk, the type of the scan's cursor and `Kernel::pending_events` stay, and so does
the hold of `480-a-due-wait-is-timed-out-only-behind-every-delivery-that-stoo.md`. The deferred test repeats the two
comparisons of `completes` in `crates/tod-kernel/src/tasks/mod.rs`, which takes a whole event: this change moves one
production file.

## The stores

`SqliteStore` answers `pending_of` by a statement of its own that reads four columns and no body, and the service
hands the worker that adapter with no wrapper. The in-memory adapter and the simulation rig's wrapper take the port's
default body, which calls their own `records_with` and reads each whole record. So the listing reads no body over the SQLite
store. The cases of this entry stand over the in-memory store, and they judge the calls and their order, not the bytes
read. Two listed cases of the simulation rig step this worker, by
`473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md` and
`481-what-a-worker-owes-between-the-two-marks-of-a-pass-is-judged.md`. The rig's wrapper gains no forwarding line, so the
seed set runs this form over whole records and says nothing on the bytes that a listing reads. An outside measurement of
22 December read 4.0 s a step over a wrapper of the record store that takes the default body; it states no setting for
that figure.

## The two limits of entry 472 that this entry closes

Entry 472 states the slow point of a lap and large event bodies under "Three limits by outside measurement". Each row
below is an outside measurement of 22 December through the service's entry. The first column of figures stands in entry
472. The second was read on a scratch build of this form over the draft of ticket 472, with no line of entry 480 beneath
it and with no end of kind (c) or (g). No case of this entry holds a row. An outside measurement of 24 December read rows
of this table again on this head's production code; the pull request's description holds its figures with the setting of
each.

| Setting | Entry 472 | The scratch build of this form |
|---|---|---|
| a lone arrival that sorts last, sent behind the scan's last page, beside 10,000 held events: its run's start | 10.3 to 10.7 s, two idle waits | 68 to 86 ms, no idle wait |
| the same beside 5,000 held events | 5.1 to 5.4 s, one idle wait | 46 to 115 ms, no idle wait |
| an idle pass beside 1,023 tasks at the restart bound whose goal events hold about 1.04 MB each | 3.1 to 4.1 s | 2.6 to 9.0 ms, over both settings of large bodies |
| the same with the tasks under another worker's lease | 504 ms | in the row above |
| a stop beside those large bodies | 5.3 s at the bound, 8.1 s under the other lease | no figure stands here |

By count, on this code over the in-memory adapters at a page of 64, in a scratch case that no commit holds:

| Held events | Pages | Passes of a quiet lap | Record store calls of each | Passes up to the pass that claims the lone arrival | Idle waits on its way |
|---|---|---|---|---|---|
| 10,000 | 157 | 3 | 4,173, 4,170 and 1,847 | 3 | 0 |
| 5,000 | 79 | 2 | 4,173 and 929 | 2 | 0 |

An outside measurement of 23 December on this draft's production code read the rows of entry 472 at 512 and 768 standing
tasks as on this ticket's base, one run a row.

## The limits

**The pass grows.** Beside 10,000 held events a lap is three passes of up to 64 listings and 4,096 reads of a task's row
each, where under entry 472 it was 157 passes of about 140 calls. A lap makes about half the calls it made. A wake at rest
now makes a whole lap: the loop steps with no wait until the scan ends at its last page.

The calls at rest do not halve, since a quiet lap now ends in one idle wait where it had three beside 10,000 held events and
two beside 5,000. An estimate divides the counted calls of a lap by its idle waits of 5,000 ms: beside 10,000 about 2,040
record store calls a second, where entry 472's form gives about 1,470, and beside 5,000 about 1,020, where it gives about
1,100. It takes a page of 64, held events that stand unchanged and no new arrival, and it leaves out the time of the passes
and all other work of the service. It is a count of calls and says nothing on their time, since a listing over the SQLite
store reads no body.

**A backlog of `Pending` tasks costs a pass one page a source.** By count on this code over the in-memory adapters, beside
4,000 such tasks at a page of 64 a pass that claims one makes 79 to 82 record store calls, where it made 143 to 146 before
this entry. The first build of this form held no end (g) and made 4,076 to 4,080. The pull request's description holds the
times that were read of all three. `take_in` reads on past such pages, as item 4 says, and makes no claim.

**Tasks whose leases still run do not end the read-on.** Behind a runner that refuses every submit each wake leaves its task
under this worker's lease for one term, and a claiming pass reads the rows of those tasks up to the first page with a task
to claim. An outside measurement of 24 December read this price of the rule of item 4 on this head's production code over
the default branch, through the service's entry: plain children, a release build, the store on a local volume, one run a row
unless the row says more. *Head* is that code, and *base* is the default branch. The *phase* is the time in which the loop
still claims refused tasks, up to the last claim. In each run every task came to stand at the restart bound.

| Refused goals | What was read | Head | Base |
|---|---|---|---|
| 4,000, two runs | the last claim | 250 and 244 s | 245 and 246 s |
| the same | record store calls of a claiming pass, in the mean | 552 to 615, and 904 to 922 | 143 |
| the same | record store calls of the logged steps | 18.5 and 27.4 million | 4.67 and 4.68 million |
| the same | idle passes in each 30 s of the phase | 0 to 2 | 88 to 95, once 32 and once 69 |
| the same | seconds with no step in each 30 s of the phase | 6 to 9, and 3 to 4 | 10 to 12 |
| the same | a new goal's first grant | 1,856 ms | 1,845 ms |
| 6,000, four services side by side on the volume | the last claim | 265 s | 271 s |
| the same | record store calls of the logged steps | 27.2 million | 7.1 million |
| the same | idle passes | none for 240 s | 43 to 110 in each 30 s behind the first |
| 8,000, six services side by side on the volume | the last claim | 398 s | 384 s |
| the same | record store calls of the logged steps | 14.9 million | 10.3 million |
| the same | idle passes inside the phase | none | none |

The loop's pace sets which state holds: a lap of N such tasks needs 2N steps in 30 s. At 482 steps a second the base holds
that up to about 7,200 tasks, and the head at 361 to 381 up to about 5,400 to 5,700. Between the two the base idles and the
head does not, and past them neither does. With six services on the volume both fall to about 310 steps a second, and
neither idles at 6,000. Where the head runs behind the leases its claiming pass is cheaper, 136 to 324 calls, since the
first rows it meets have run out. A cold reading of a new goal's first grant beside 6,000 and 8,000 is an estimate and no
row: about 9 s on the head and 11 s on the base beside 6,000, and 13 s on both beside 8,000.

On a scratch form of the rule, read on 23 December beside 4,000 such tasks, the stop returned in 145 ms. That stop was
laid behind the phase. The next paragraph holds the stops laid inside it.

**A stop is not read while the loop claims with no idle step.** Read from the code: `run` of `crates/tod/src/serve/run.rs`
returns for a stop only where its wait answers one, and it waits only behind an idle step that is not mid-way. On the
default branch and on this head no host under `crates/tod/src` answers a stop from that wait. The binary holds no word for
the service yet, by `216-the-service-s-entry-is-library-code-of-the-package-tod.md`, and it ends by its process's death. So
no landed stop is delayed.

The outside measurement of 24 December laid the measuring harness's own stop through the service's entry, on the head and
the base of the rows above:

| Refused goals | Where the stop was laid | Head: it returned in | Base: it returned in |
|---|---|---|---|
| 4,000 | 106 s into the phase, first run, with four services side by side on the volume | 13,590 ms | 561 ms |
| 4,000 | the same, second and third run, each with one pair of services alone on the volume | 13,570 and 13,456 ms | 11,275 and 11,009 ms |
| 4,000 | at 221 s, near the phase's end | 851 ms | 224 ms |
| 4,000 | behind the phase | 102 to 134 ms | 102 to 145 ms |
| 6,000 | 106 s into the phase, first run, with four services side by side on the volume | not inside 90 s | 8,840 ms |
| 6,000 | the same, second and third run, each with one pair of services alone on the volume | not inside 90 s in either | 24,740 and 136 ms |
| 6,000 | behind the phase | 102 ms | 840 ms |
| 8,000 | 106 s into the phase | not inside 90 s | not inside 90 s |
| 8,000 | behind the phase | 687 ms | 1,007 ms |

The outside measurement reads its rows so. The loop reads the harness's stop at the idle wait between two laps of its work,
where a lap is the 2N steps of the pace above. A stop that falls into a lap's work waits for the lap's end, and one that
falls into the rest returns at once. So the time read is the place of the stop in the lap. Beside 4,000 refused goals a lap
is about 8,000 steps. The base makes them at 482 steps a second in about 17 s and rests for the remainder of the 30 s. The
head makes them at about 380 a second in 21 to 24 s and rests 5 to 9 s. The base's three runs read 0.6, 11.3 and 11.0 s and
the head's 13.6, 13.6 and 13.5 s: at the same place of a lap the head reads the stop 2 to 3 s later. Beside 6,000 the base's
lap works about 25 s and rests about 5 s. The head's lap fills the 30 s and has no rest: none of its three runs returned
inside 90 s, and it took no idle pass in 240 s. By this reading the head's rest ends at about 5,400 to 5,700 refused goals
on that disk and the base's at about 7,200. Between the two the base has a rest in each lap and the head has none. Counts
between 4,000 and 6,000 were not run.

Owed, with the lead as holder: the loop reads a stop at a step. It comes with the first ticket that gives the binary a stop
which the loop reads. This ticket changes no line of the service.

**Other starts end their two walks apart.** Under answer (c) of entry 472 the claim walk and the scan can end their laps in
different passes, and the loop then steps 65 passes in a row with no wait. Which counts of standing tasks stand in that
state changes, since a start's scan no longer waits for the set. By count on this code, a start beside 5,000 tasks at the
bound leaves the state. A start beside 4,160, 65 pages, enters it: of its first 150 passes the 65th and the 130th alone
read not mid-way, where before this entry each second pass did from the 17th on. The bound of 64 passes holds for both.
The load at rest rises for a start that enters the state: entry 472 read about 1,600 calls a second in it beside 5,000
tasks, against two passes every 5 s while the walks end together. No rate was read beside 4,160.

**Read from the code.** The retire reads a cancelled task's event once an attempt, body and all, since the put needs the
record. Over the SQLite store a pending event whose body is damaged is listed, where the page's read of entry 472 failed
and quarantined the handle at once, so that the service ended at status 1. A held or passed event is now left with no read
of it, and its damage shows at the first read of its record. An arrival with a damaged body fails at its bind, and that
read quarantines the handle as the page's read did. An arrival whose body stands above this binary's form level fails at
its own bind alone, where the page's read failed with its whole page.

**Three readings were measured with that scratch build, and two of them were read again on this head.** The sweeps of
one worker under seeded faults, and those with a second worker on the store, read the judged figures of the draft of
ticket 472 on the scratch build. An outside measurement of 24 December on this head's production code over the default
branch, which holds entry 480, read them again: no wait lost of 109,357, no failing seed, and each row equal to the
base's. A mixed page has each event to take handled, none later than on that draft, and the same measurement read the
same lines on this head. A cold cache, with 1,023 tasks and 1,017 MB, costs about 0.2 s at the first pass on the scratch
build. It was not read again on this head.

## The landed sentences this entry makes false or narrows

Each entry named here keeps its bytes. Each sentence is quoted whole, by its entry and the line it begins on at the
default branch's commit `49f0b125`, with what holds now beside it. The entry of ticket 364 holds none. The list is what a
search of `docs/decisions/` found.

**Of `363-the-record-store-port-lists-a-source-s-pending-events.md`.**

- Line 31: "The kernel's take-in lists a source's pending events on every pass through `records_with` under the entry
  `PendingSource`, which hands back each event's whole record, and of most rows it uses four small facts: the id, the
  task, the correlation id and the compartment." Now it lists them through `pending_of`, whose rows are those four facts.
- Line 97: "No caller changes with this entry: the take-in and the host verb `pending_events` list by `records_with` until
  the kernel's own ticket moves them." Now the take-in lists by `pending_of`. The verb still lists by `records_with`.
- Line 98: "The in-memory adapter, the SQLite adapter and the simulator's wrapper answer by the default body, and so does
  every test store but two: the suite's wrapper `Faulty` answers its wrong stores by a body of its own, and `GetOnly` of the
  kernel's test support fails the case that calls the read." Now `Clocked` of `crates/tod-kernel/tests/acceptance_p5_loop.rs`
  is a third such test store: its body counts the call and forwards it to the store beneath, which answers by the default
  body. Entry 364 already amends the clause on the SQLite adapter.

**Of `418-a-seeking-pass-claims-behind-each-chunk-of-its-take-in.md`**, with what entries 461 and 472 already narrow.

- Line 181: "What a seeking pass does with pending events that are already bound, a page of up to 64 and two row reads for
  each at every rest, now runs once a round." Now it is up to 64 pages and, for each goal event whose task the set does
  not hold, one read of the task's row. The event's row is read where that task is `Cancelled` alone.

**Of `461-a-later-round-of-a-seeking-pass-runs-only-what-it-has-to-act.md`.**

- Line 69: "The first round of the next seeking pass reads one pending page per source and one due page." Now it reads up
  to 64 pending pages a source, by the rule of item 3, and one due page.

**Of `276-a-held-run-s-pass-takes-in-at-a-bound-of-1-000-ms.md`.**

- Line 63: "Counted for the record store's port over in-memory adapters, with a page of 16 rows and the held run's own
  trigger pending in the source's page: a relayed read below the bound makes 7 calls, as before; a relayed read at the
  bound over one source where nothing is new makes 19, the cursor's commit and the second clock reading among them; each
  further source where nothing is new adds 6, and an arrival that the take-in stores and binds adds 10." Now the read at
  the bound makes 18, since the trigger's row is not read. The 7 and the 6 stand by a count on this code. The 10 stands
  by reading: the bind reads the arrival's event as before.
- Line 67: "Derived by reading the code, and counted at one such event alone: each bound pending event with no correlation
  id in the page that the take-in visits adds 2 reads (its event row and its task row) to every take-in while it stays
  pending, at most one page of pending rows a source a take-in." Now each adds one read, its task's row, unless the set
  holds its task or the task is `Cancelled`, and a take-in visits up to 64 such pages a source, by the rule of item 3.
- Line 70: "The held run's own trigger is one such event, so for the same relayed read with no new arrival and no other
  work of the take-in the 19 stands as 17 + 2k at k = 1; an arrival that a take-in beside the run stores and binds adds to
  k while it stays pending, and a saved scan remainder, a renewal, a walk of open calls, a settlement or a retry changes
  the total." Now the 18 stands as 17 + k at k = 1, and each further page that the take-in lists by the rule of item 3 adds
  its listing. An arrival that a take-in beside the run binds ends the read-on at its page. The next take-ins read on past
  its event, whose task is `Pending`, at one read of that task's row.
- Line 179: "The sentence that the worker "does one bounded piece of work in a pass" (#72's decision 4 and
  `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`) stands: a pass at the bound makes one take-in of
  at most one page a source and one relay, as a seeking pass makes its bounded rounds of intake and claims (#418)." Now
  the work is still bounded: the take-in stores at most one page of arrivals a source, and it lists up to 64 pending pages
  a source with up to one read of a task's row for each row.
- Line 208: "The take-in's own time lies between the pass's judgments and its relay, under the run's lease, where before
  this entry the worker held no run while it took in; one take-in is at most one page a source." Now one page a source
  holds for the arrivals that it stores and for the arrivals and completions that it takes from the pending pages. The
  other pages add their listings and their reads of tasks' rows to that time. By the counts above, a take-in over 64 pages
  of held events makes about 4,170 record store calls, where one over a single page made about 140.

**Of `288-a-stored-tool-call-whose-job-is-gone-is-served-again.md`.**

- Line 89: "The take-in hands its deferred events to the walk, and the walk makes no cancel where one of them carries the
  wait's correlation id and passes `completes` against the wait as the rule read it again, the match by which the due walk
  holds its timeout." Now it hands their listed rows, and `deferrals_for` of the take-in makes the same comparisons on them.

**Of the entries of ticket 337.**

- `337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md`, line 41: "The one wait a page that stays is the take-in's,
  which `337-the-limits-of-a-stand-that-ends-by-time.md` states with its range by the phase of the take-in's cursor." Now
  that wait is gone for a page of goal events that is no ending page, its tasks known to rest or not.
- `337-the-limits-of-a-stand-that-ends-by-time.md`, line 33: "So the read-on ends the wait of a batch's later claims below
  four pages, and the first claim of a batch and a lone arrival still wait on the take-in's walk of such events." Now they
  wait on that walk only behind an ending page, behind more than 63 pages of such events, or where the scan's last counted
  page stands ahead of theirs.
- The same entry, line 35: "Derived from the code of `take_in` and no measurement, for k whole pages of such events that
  stand unchanged, a count of pages that the walk cached over them, a lone arrival whose key sorts last and one take-in a
  pass: an arrival that meets the walk at its start, as a batch meets a new worker, binds behind k idle passes, one that
  meets it part way binds behind between k and 2k - 1, and one behind a short last page can bind sooner." Now one take
  lists 64 pages of such events, so with k at most 63 an arrival that meets the walk at its start is bound in that pass.
- `337-the-sentences-that-a-stand-ending-by-time-ends-or-narrows.md`, line 52: "The limit "a task behind full pages of
  tasks at the restart bound waits one idle period a page", which `216-the-limits-of-the-service-and-its-loop.md` repeats,
  narrows to the take-in's wait of a batch's first claim and of a lone arrival, whose range by the phase of the take-in's
  cursor the limits' entry states, and to one idle pass for each four full pages behind more than three." Now the take-in's
  part of it narrows as the two sentences above do, with no refusal of those tasks needed ahead of it.

**Of the entries of ticket 82.**

- `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md`, line 5: "For each source in the worker's list it
  calls `intake(source, page)` and reads one page of the source's pending events through
  `records_with(&IndexEntry::PendingSource(source), after, page)`, where `after` is the last key of that source's previous
  page and a page shorter than the limit sets the cursor back to the start." Now it calls the intake once and lists up to
  64 such pages through `pending_of(source, after, page)`, where `after` is the id of the last row of the page before.
- The same entry, line 17: "It runs through the kernel's `attempt`, each plan from fresh reads: the event goes on only
  where it is `Pending`, bound and without a correlation id, and its task only where it is stored `Cancelled`." Now each
  plan reads the listed task's row first and the event behind it only where that task is `Cancelled` and well formed, and
  the event goes on only where it also names that task.
- `82-the-take-in-refuses-a-page-outside-the-port-s-contract.md`, line 4: "This narrows
  `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md`, which reads one page of a source's pending events
  and acts on each row: the take-in acts on a page only where the page keeps the contract of
  `RecordStore::records_with`." Now the contract is the one of `RecordStore::pending_of`, and the take-in judges of it the
  count of rows and the order of their ids.
- The same entry, line 10: "Each row holds the entry `PendingSource` of the source it was read for, by `index_entries`, so
  it is an event, `Pending`, whose delivery id names that source." Now a listed row carries neither its source nor its
  status, so the take-in cannot judge this. It is the port's own answer. The default body of `pending_of` fails a page
  that holds another row, and the case of that entry still meets its five kinds of page over that body.
- `82-due-waits-resume-their-completion-search.md`, line 35: "The take-in keeps each event whose binding or settlement
  failed with `Contended` or `Unavailable` on that pass, as the source page showed it." Now it keeps the event's listed row,
  four fields.
- The same entry, line 36: "Such an event counts for a wait where it carries the wait's correlation id and `completes` of
  `crates/tod-kernel/src/tasks/mod.rs` accepts it: it stands in the wait's compartment and is unbound or bound to the wait's
  task." Now `deferrals_for` of the take-in makes these comparisons on the listed row, with no call of `completes`. A unit
  case holds the two equal.

**Of `480-a-due-wait-is-timed-out-only-behind-every-delivery-that-stoo.md`**, at this ticket's base: "A pass with no due
sight makes the port calls it made before, in their order, with one exception: a walk that reaches the cancel of a parked
call reads the store's clock once more for each attempt of that cancel that reaches the deadline's check." Now the calls
of a pending scan are those of this entry, with or without a due sight. The sentence stands for what entry 480 adds.

**Of `472-a-seeking-worker-passes-by-the-tasks-it-knows-to-rest-at-the.md`, its form and its answers.**

- Line 20: "With an empty set a pass makes the port calls it made before, in their order." Now that holds for the claim
  walk. The pending scan lists by `pending_of`, and with an empty set too it reads on past goal events by the rule of item
  3.
- Line 35: "It takes every other event as before." Now it takes a goal event of a task by the task's row first, and it
  takes every other event by the event's own record as before. The next sentence of that step, on the read-on, holds as
  one part of the rule here.
- Line 79: "A task that two early ends dropped while the index lists it draws one claim call, whose `RestartBound` answer
  fills its entry again, and a take ahead of that call can read its goal event." Now such a take reads the task's row and
  no goal event.
- Line 87: "More than one page of pending events that the scan takes and that stay pending." Now this state needs more than
  64 pages of them, or an ending page with more behind it.
- Line 87, its second sentence: "Measured beside 5,000 of them (79 pages): 65 and 14 passes by turns between two waits, and
  about 1,100 record store calls a second at rest against 28 before." Now a lap over 5,000 held events is two passes with
  one wait behind the second, about 1,020 calls a second by the estimate under "The pass grows".
- Line 97: "It stands in this state only where more than one page of such events stands inside one term, and how often that
  is stands unmeasured." Now only where more than 64 pages do.
- Line 101: "Derived from the code, with the events in the tasks' order, one take a pass and no feed: a start beside 5,000
  such tasks stands in this state from its 21st pass on, as one beside 66 does at a page of one (N4), and nothing in a
  quiet service ends it." Now the scan no longer waits for the set, so the start beside 5,000 ends both walks together:
  by count on this code, each of passes 20 to 90 with an even number ends both and reads not mid-way. The start beside 66
  at a page of one still stands in the state, as N4 there holds, and one beside 4,160 enters it, as "The limits" say.
- Line 116: "An event behind more than 64 pages of events that the scan takes therefore waits one idle period for each 65
  passes on its way." Now that holds for ending pages behind which the pass makes no claim. Behind other pages of goal
  events a pass moves the scan by 64 pages.
- Line 117: "Derived from the code: beside 10,000 such events, 157 pages, a lone arrival that sorts last and wakes the loop
  from the wait behind the scan's last page is bound in the 157th pass, behind two idle waits." Now it is bound in the
  third pass, behind none.
- Line 123, a row of its table: "| 10,000 pending events of tasks under another worker's live lease | 157 | 157 | 2: the
  65th and the 130th | equal: two idle waits |". Now 157 pages, three passes and no idle pass behind which `midway` reads
  false.
- Line 124, the next row: "| 5,000 such events | 79 | 79 | 1: the 65th | equal: one idle wait |". Now 79 pages, two passes
  and none.
- Line 126: "In both rows the scan had ended at its last page in the pass ahead of the arrival's push, and each pass read
  one pending page." Now each pass lists up to 64.

**Of the same entry, the panel's reading and the outside measurement.** The figures quoted here stand as what was read on
that form.

- Line 157: "*The row of Scope item 7 at 5,000 and 10,000 pending events of tasks under another worker's lease* is read so:
  a lone arrival's run starts inside one idle period and a second at every point of a lap but the slow point, where it
  waits one idle period for each 65 passes of its lap, two at 10,000 and one at 5,000." Now the slow point waits none at
  either count.
- Line 159: "The row is met with this reading, and the slow point is a stated limit." Now the slow point is closed at these
  counts for goal events of held tasks and of tasks at rest. Ending pages still move the scan one page a take, and the bound
  of 64 passes of 64 pages stands.
- Line 162: "The slow point, as a window and no instant." and "A quiet lap beside 10,000 such events is 65, 65 and 27 passes
  with three idle waits, so about a third of lone arrivals in that state take the two waits." Now a quiet lap there is three
  passes with one idle wait behind it, and the calls at rest rise from about 1,470 to about 2,040 a second by the estimate
  under "The pass grows".
- Line 164: "Measured at the slow point, five trials each: 10.3 to 10.7 s at 10,000 and 5.1 to 5.4 s at 5,000." Now the
  scratch build of this form read 68 to 86 ms and 46 to 115 ms.
- Line 169: "Beside 1,023 tasks whose pending events hold about 1.04 MB each, an idle pass takes 3.1 to 4.1 s and a stop
  5,318 ms where the tasks stand at the bound, and a pass takes 504 ms and a stop 8,123 ms where they are under another
  worker's lease." Now the listing reads no body over the SQLite store, and the scratch build read 2.6 to 9.0 ms a pass.
- Line 184: "The count of 64 raised or dropped, or a scan that passes by events of held tasks, stands in the source of the
  kernel round's next ticket: the lead holds it, and the source is due by 24 December." Now this entry is that ticket's. The
  count of 64 stands, and the scan reads on past events of held tasks with one read of each task's row.
- Line 186: "A take-in that lists the pending pages with no body comes to the decision panel as a production change." Now
  this entry is that change.
- Line 194: "A take-in reads on past up to 64 pending pages, and each page comes whole through `records_with`, with the
  body of each event." Now each page comes through `pending_of` with no body.
- Line 195: "Beside 1,023 standing tasks whose pending goal events hold about 1.04 MB each, an idle pass takes 3.1 to 4.1 s
  where the default branch takes 0.49 s, a lone arrival is claimed 4.1 to 6.4 s behind its send, and a stop takes 5.3 s."
  Now the pass takes 2.6 to 9.0 ms by the scratch build, and the other two follow the pass.
- Line 197: "That is about 4 ms for each MiB of bodies passed by: 0.27 s a pass at bodies of 64 KiB and 1.0 s at 256 KiB."
  Now a body passed by costs no read.
- Line 199: "A take-in that lists the pending pages with no body is a ticket of the kernel's round behind this one." Now it
  is this one.
- Line 202: "Beside 10,000 pending events of tasks under another worker's lease, a lone arrival that sorts last and wakes
  the loop from the wait behind the scan's last page starts its run 10.3 to 10.7 s behind its send, behind two idle waits
  and 157 steps, in 5 of 5 trials." Now it is bound in the third pass, behind no idle wait.
- Line 204: "Beside 5,000 such events it starts 5.1 to 5.4 s behind its send, behind one idle wait." Now it is bound in the
  second pass, behind none.
- Line 206: "A stop laid at the first step behind an idle wait returns in 346 to 613 ms over 16 trials." Now a stop there
  meets a lap of three passes, each longer than one of that form. No figure of it stands here.
- Line 218: "It makes no call for a row it passes, and it reads on behind a page only where it passed every row, so it takes
  events from one page a source at most, as before." Now it makes no call for a row it passes, and it reads on by the rule
  of item 3. It takes arrivals and completions from one page a source at most.
- Line 220: "A passed event saves the reads of its own row and its task's." Now it saves the read of its task's row, since
  a taken goal event reads no event row beside a task that is not `Cancelled`.
- Line 220, its second sentence: "Its page still reads and decodes its whole record, since the page comes through
  `records_with`." Now its page holds the four fields of its listed row.

**Of the same entry, what it says of the sentences it narrows.**

- Line 266: "A page with an event that the scan takes still ends the scan's call, and the next pass follows with no idle
  wait where the scan stands between two pages, within the count of 64." Now that holds for an ending page.
- Line 289: "Now the first claim of a batch and a lone arrival wait on that walk only behind pages with an event that the
  scan takes, behind more than 63 pages of passed ones, or where the scan's last counted page stands ahead of theirs." Now
  the first of the three is an ending page. The second is more than 63 pages of goal events, passed or taken.
- Line 297: "The quoted counts of passes hold for pages with an event that the scan takes." Now they hold for ending pages
  behind which the pass makes no claim.
- Line 318: "Now both waits narrow again: the take-in's to pages with an event that the scan takes or behind the scan's last
  counted page, and the walk's to tasks that the worker has not refused at their tokens." Now the take-in's narrows to the
  three states of line 289.
- Line 364: "Now the pending scan reads up to 64 pages a source, with `take_event` for each event that it does not pass."
  Now `take_event` runs for each such row that is no goal event of a task, and `retire` for each that is one.
- Line 382: "Now the two row reads are made for each such event whose task the set does not hold." Now one read is, of the
  task's row, and the event's row is read behind a `Cancelled` task alone.
- Line 383: "An event that the scan passes costs its place on its page, which reads and decodes its whole record." Now it
  costs its place on its page, four fields.
- Line 406: "Now it reads up to 64 pending pages a source, reading on behind pages of passed events alone, and one due page."
  Now it reads on by the rule of item 3.
- Line 423: "Now it runs there for the bound events that the scan does not pass." Now one row read runs there for each goal
  event of a task that the scan does not pass, its task's row, on the pages that item 3 has it list. The event's row is read
  behind a `Cancelled` and well formed task alone.
- Line 436: "Now an event whose task the set holds adds neither read, and a take-in visits up to 64 pages a source where it
  passes every row of each page ahead of the last." Now it visits them where no page ahead of the last ends the read-on.
- Line 438: "The 2 reads stay for the other events, one page of them a source at most." Now one read stays for each goal
  event of another task, on up to 64 pages a source.
- Line 440: "Now one page a source holds for the arrivals and for the events that the scan takes." Now it holds for the
  arrivals stored and for the taken rows that are no goal event of a task.
- Line 441: "The pages of passed events add up to 63 page reads a source to that time, and up to 63 more tries of the pending
  count while that count fails to read." Now the pages of taken goal events do so too, up to the first ending page, with one
  read of a task's row for each such row.
- Line 445: "Now the work is still bounded: the take-in stores at most one page of arrivals a source and takes events from at
  most one pending page a source, and it reads up to 64 such pages." Now it takes arrivals and completions from at most one
  pending page a source and goal events from up to 64.
- Line 454: "Now it calls the intake once and reads up to 64 such pages, each behind the last key of the page before it." Now
  it reads them through `pending_of`.
- Line 462: "Now the take-in judges each of up to 64 pages a source by that contract ahead of its use, and it acts on each
  row that it does not pass." Now the contract is the one of `pending_of`, judged by the count of rows and their order.
- Line 606: "This entry adds no line for these: a kept place behind the pages of resting tasks; a port read that lists the
  tasks at the bound; a set that outlives the process; a scan that passes by an event whose task runs under a live lease,
  another worker's or this worker's behind a failed wake; a pending page that comes through a listing with no body; and the
  pass's enrollment in a formal lane." Now the pending page comes through such a listing. The scan reads on past an event
  whose task runs under a live lease, at one read of the task's row. The others still wait.

**Of the same entry, its cases.** The names N3 to N5 of these four are that entry's.

- Line 561: "N3, `a_take_reads_on_past_the_goal_events_of_resting_tasks_to_the_completion_behind_them`, at a page of one:
  the second pass reads three pending pages and settles the wait of a resting task." Now as the table below says, and the
  second pass still settles the wait.
- Line 563: "At a page of two, a take stops at a page of one event passed and one taken." Now that holds where the taken row
  ends the read-on, as the unmatched arrival of that leg does. Behind a taken goal event that the retire leaves as it is the
  take lists the next page by the rule of item 3, as N2 below holds with one row of a page passed and one taken.
- Line 565: "With two sources at a page of one, the second source's scan reads on past its two passed pages and binds the
  arrival behind them; the pass ahead reads mid-way by that source's scan alone." Now the pass ahead ends that scan and
  reads not mid-way, and the case `a_pass_reads_mid_way_by_the_scan_of_its_second_source_alone` holds the last clause.
- Line 580: "N5, `midway_reads_false_behind_a_failed_page_read_and_behind_a_quiet_pass`: seven passes over events of tasks
  under another worker's lease read true, false, true, false, true, false, true." Now they run over arrivals whose
  correlation id no wait holds, since a page of such a row still ends a call.
- Line 588: "With two sources, a take-in whose read fails behind a passed page of the first source still runs the second
  source's intake, and the next take-in reads the failed page again." Now it fails behind two passed pages.

## The landed cases that move

Six landed cases of `acceptance::p5` in `crates/tod-kernel/tests/acceptance_p5_loop.rs` change, each by an exact value or
by one row of its fixture laid anew. No other landed case of the workspace changes. An *unmatched* arrival carries a
correlation id that no wait holds.

| Case and leg | What changes | Old | New |
|---|---|---|---|
| `take_in_retires_a_cancelled_tasks_events`, the leg of a peer's put behind the first read of the task | the keys of the refused commits | the event's | none |
| the same, a leg more: the peer's put behind the first read of the event | the same | no such leg | the event's |
| `a_pass_that_ends_at_the_bound_keeps_the_place_of_its_pending_scan` | one of the page's 63 arrivals | names a task | unmatched |
| `a_pass_that_ends_at_the_bound_keeps_the_place_of_its_walk_of_open_calls` | the pending pages of each of its two passes | 1 and 1 | 2 and 2 |
| `a_take_reads_on_past_the_goal_events_of_resting_tasks_to_the_completion_behind_them`, page of one | the completion is stored behind the first pass; the pending pages of the two passes | 1 and 3 | 3 and 4 |
| the same, page of two | the second event of the first page | a goal event of a leased task | unmatched |
| the same, two sources | `midway` behind the pass; the take-in's stored and bound events; the next take-in's bound ones | true; (1, 0); 1 | false; (1, 1); 0 |
| `a_pass_reads_64_pages_of_resting_tasks_and_64_of_their_events_and_midway_ends_at_64`, 65 tasks | `midway` behind the 17th pass; a take-in behind that pass | false; none | true; one |
| the same, under the pause | the reads of a task or a note in the second paused pass | 1 | 0 |
| `midway_reads_false_behind_a_failed_page_read_and_behind_a_quiet_pass`, its first leg | the six stored events | goal events of leased tasks | unmatched |
| the same, two sources | the last arrival is stored behind the first pass; the failed read stands behind two passed pages; the pages of the take-in | 2 | 3 |

## The cases this entry adds

Each stands in `acceptance::p5` of the same file, over the in-memory adapters, and reads exact values. A pass's listings
are its pending pages by source.

- N1, `a_pass_lists_64_pages_of_held_goal_events_and_the_next_claims_the_arrival_behind_them`, at a page of one: 65 held
  events and an arrival behind them. The first pass makes 64 listings and no read of an event, and it reads mid-way with
  the arrival unbound. The second makes two and one, and it ends `Claimed` with the arrival's task `Running`.
- N2, `a_scan_past_goal_events_lists_its_pages_and_reads_no_event_s_record`, at a page of two: over three known tasks a
  pass calls `pending_of` twice and `records_with` for the pending entry not once, and it reads no event. Over one known
  task and two held events, so with a page of one row passed by and one taken, it reads the same.
- N3, `a_page_with_an_arrival_ends_the_read_on_of_its_source_alone`, at a page of two: with an arrival on the first
  source's second page, the pass lists two pages of it and both pages of the second source. Under the store's pause, where
  the arrival stays unbound and no count changes, it lists the same pages. Both hold with the arrival as its page's last
  row and as its first.
- N4, `a_pass_reads_mid_way_by_the_scan_of_its_second_source_alone`, at a page of one: two held events at the first source
  and 65 at the second. Three passes list 2 and 64, 2 and 1, 2 and 64, and they read mid-way, not, and mid-way.
- N6, `a_page_that_retires_an_event_ends_the_read_on`, at a page of two: seven held events, the third's task cancelled. The
  first pass lists two pages, retires that event and reads mid-way. The second lists the two behind.
- N7, `a_retire_leaves_an_event_whose_task_or_correlation_id_a_peer_changed`: a peer's put behind the first read of a
  cancelled task's row names another task on its event, or gives it a correlation id. The take-in reads the task once and
  the event once, retires nothing and leaves the event as the peer put it.
- N8, `a_retire_that_answers_an_error_ends_the_read_on_at_its_page`, at a page of one: over three held events the first
  task's read fails. The pass lists one page and reads mid-way, and the next lists the two behind. At a page of two the
  first task is cancelled, and the read of its event fails or its commit meets eight conflicts. The pass ends at that page
  too, and it takes the page's other row. A take-in ends at the page of a failed read as well. Each leg reads that its fault
  fired.
- N9, `a_page_with_a_claimable_task_s_goal_event_ends_the_read_on_and_the_pass_claims`, at a page of two: over five goal
  events of claimable tasks a pass lists one page and ends `Claimed`, and behind that task's run the next lists one more
  and ends `Claimed`. With three of the five held, the first pass lists two pages, since the second of them holds the first
  claimable task ahead of a held one, and the next lists one. Under the store's pause each of two passes over the five lists
  one page, ends `Idle` and reads not mid-way.
- N10, `a_pending_task_under_a_live_lease_ends_the_read_on_and_the_pass_reads_mid_way`, at a page of one: a task that parked
  and was settled reads `Pending` while its last holder's lease runs, with two held events behind its goal event. The first
  pass lists one page, ends `Idle` and reads mid-way. The next lists the two behind it and reads not mid-way.
- N11, `a_take_in_beside_a_held_run_reads_on_past_pending_tasks_goal_events_to_the_completion`, at a page of one: a worker
  holds a run, and behind the goal events of the run's task and of 65 `Pending` tasks stand those of a waiting task and its
  completion. The run's next two take-ins list 64 and four pages, and the second settles the wait.
- N12, `a_later_round_s_take_ends_its_read_on_at_a_pending_task_s_goal_event`, at a page of 31: two pages hold the goal
  event of a task that parked and was settled and 30 held events each, and 31 arrivals wait at the source. The pass stores
  30 arrivals and then one, so its second round takes again. It lists two pages, one a round, ends `Idle` and reads
  mid-way, and the next pass lists the arrivals' page.

- N13, `a_page_with_a_run_out_task_s_goal_event_ends_the_read_on_and_the_pass_claims`, at a page of two: two pages hold the
  goal events of four tasks that read `Running`, and behind them stands a claimable task's event. Over four run-out tasks the
  pass lists one page, ends `Claimed` with the task behind them and makes 20 record store calls, 7 of them clock readings.
  With the rule left out it lists three and makes 25, with the same 7. It reads one page too where the tasks' rest at the
  bound is over by 1 ms, and under the store's pause, where it ends `Idle` and not mid-way in 16 calls. It reads three pages
  in 25 calls, and claims, over tasks at the last millisecond of that rest, at their lease's expiry, 1 ms ahead of it, with
  no holder, and `Waiting`.
- N14, `a_later_round_s_take_ends_its_read_on_at_a_run_out_task_s_goal_event`, at a page of 31: as N12, with a run-out task
  on each of the two pages, whose claims in the first round meet eight conflicts each. The pass lists two pages, one a
  round, ends `Idle` and reads mid-way, and the next lists the arrivals' page and claims.
- N15, `a_take_in_beside_a_held_run_reads_on_past_run_out_tasks_goal_events`, at a page of two: behind the goal events of a
  held run's task and of four run-out tasks stands an arrival. The run's next take-in lists three pages and binds it.
- N16, `a_worker_whose_submits_are_refused_claims_each_run_out_task_once_and_then_waits`, at a page of two: four run-out
  tasks and a runner that refuses each submit. Four passes list 1, 1, 2 and 2 pages and claim one task each. The fifth lists
  two, ends `Idle` and reads not mid-way, where the service's loop takes its idle wait and reads a stop.

The ticket numbers the first seven so, and no N5 stands among them. N9 came with end (g), by the lead's ruling. N13 to N16
came with its rule on run-out tasks. N10 and N11 came with review round 1, as did the unit case `a_deferred_row_counts_for_a_wait_exactly_where_completes_accepts_its_event`
of `inbox.rs`: over each pair of a compartment and a task it reads the same answer of `deferrals_for` and `completes`. Three
landed cases of `crates/tod-kernel/tests/worker_inbox.rs` hold two more rules with no change:
`a_deferred_id_is_offered_the_completion_its_search_finds`
and `an_unread_event_of_another_task_withholds_no_timeout` the bind ahead of an offer, and
`a_page_outside_the_ports_contract_binds_nothing_and_keeps_the_cursor` the page's check.

N12 came with the mutation run. `cargo mutants` over the changed lines of `inbox.rs` left none of its 49 mutants that
compile alive, and of 21 hand plants one passed every case: end (g) held in a pass's first round alone. N12 is red under
it, with three listings where it expects two. The rule on run-out tasks came behind that run, which read none of its lines.
The pull request's description holds the runs and the plants on that rule.

## What waits

Each of these is outside this entry: the count of 64 mid-way passes raised or dropped; a scan that passes an event of a
held task with no read of its task; the host verb
`pending_events` over `pending_of`; a doc comment on `pending_of` in the port; a case that reads the bytes of a worker's pass
over the SQLite store; and a forwarding body of `pending_of` in the rig's wrapper of the record store. So is a service loop
that reads a stop at a step, which the lead holds: "The limits" state what a stop meets until then. The bench measures
build no worker, so none of them reads a line of this form.
