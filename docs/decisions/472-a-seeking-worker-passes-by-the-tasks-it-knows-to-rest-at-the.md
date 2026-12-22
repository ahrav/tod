# A seeking worker passes by the tasks it knows to rest at the restart bound
Area: Worker loop

This entry amends the read-on of `337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md`, the pending scan of
`82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md` and the wait of
`216-the-service-s-entry-is-library-code-of-the-package-tod.md`. A task whose grants since its last step reach the
restart bound, 8, rests for ten lease terms or more and stays in the claimable index ahead of every newer task. Under
entry 337 a seeking pass made one claim call for each such task it listed, over at most four pages of 64, so with N
of them the service claimed one new task for each floor(N/256) wakes of its loop.

A task *rests* at a reading of the store's clock as `resting` of `leases/mod.rs` judges its row. A *stand* runs from
the grant that brings a task's count to the bound to its next step or its cancel. *The claim walk* is the page loop of
`claim` in `worker/mod.rs` with its cursor `claim_after`. *The pending scan* of a source is the page read of `take` in
`worker/inbox.rs` with its cursor. Each of the two *stands between two pages* where its cursor is set.

## The form

1. *The resting set.* The worker keeps the map `resting_set` in memory alone. It maps a task to the fencing token that its
   listed row showed when a claim call of the claim walk for it answered `RestartBound`, and to the number of the claim
   walk that last refused or passed it. That answer alone fills the set. With an empty set a pass makes the port calls
   it made before, in their order.
2. *The claim walk* makes no claim call for a listed row where the row rests at the reading that this call of `claim`
   was handed, the set holds its task and the row shows the set's token. It notes its number on the entry. The rest and
   the token are the listed row's, so the test adds no read. A passed row counts as one at the bound where the walk
   reads on past a full page. Every other row gets its claim call, whose answer acts as before. A grant raises the
   token and a renewal keeps it, so a row is passed only while no grant has come since this worker's refusal.
3. *The pages of the walk.* In one call of `claim` a page with a claim call counts against `SEEK_PAGES`, 4, and a page
   with none against `READ_ON_PAGES`, 64. The walk reads on behind a full page with none. A pass of several rounds
   makes at most one call of `claim` a round, and `SEEK_BOUND_MS` bounds the rounds.
4. *Leaving.* A walk starts where a call of `claim` gets past the parked tasks with no cursor, and it runs through the
   calls that continue it. At its start the worker drops each task that neither of the two walks before it refused or
   passed.
5. *The pending scan* passes, with no call, an event with no correlation id whose task the set holds. It takes every
   other event as before. Behind a page whose every row it passed, with the scan still between two pages, `take` reads
   the source's next page in the same call, at most `READ_ON_PAGES` pages a source a call, the taken page among them.
   Each page read, passed or taken, counts against the scan's counted pages. In a take-in the source's intake runs
   once, ahead of the first page read.
6. *`Worker::midway`*, the one new public item, answers for the worker's last `pass`. It is true only where that pass
   sought and ended `Idle` at the end of its rounds, each pending page read of the pass answered in contract, and at
   its end the claim walk or a pending scan stands between two pages. A pass whose rounds `SEEK_BOUND_MS` ended is
   judged like any other. `midway` is false behind each of these ends: a failed claimable page read, a failed read of a
   parked task's row, `Unavailable` or `Paused` from a claim call of the walk or of a parked task, a grant, and a quiet
   pass. A failed read of the pending count leaves it as the pages decide. Each call of `pass` computes it anew, so a
   take between two passes carries no failed read into the next.
7. *The count.* `midway` reads true behind at most `MIDWAY_PASSES`, 64, passes in a row. It reads false behind the
   65th, and each pass that reads false starts the count again.
8. *The loop*, `run` of `crates/tod/src/serve/run.rs`, takes its idle wait behind an idle step unless `behind` holds, as
   before, or the step ran a pass (`Stepped::Passed`) and the worker reads mid-way. `Stepper` gains no field and no
   method.

Each bound of 64 pages is a call's and no pass's: a pass of several rounds that each have a ground for their pages and
their claim can read up to 64 passed pages in each of them.

The count is 64 since the set fills by four pages a pass. A start beside up to 16,384 standing tasks, 64 passes of 256,
ends its first lap inside the count, with no idle wait on the way.

## The eight answers the form rests on

The figures of this section that say "measured" are the outside measurement's, taken on a scratch build of this form
through the service's entry, and no case of this entry holds them.

**(a) A refusal leaves nothing owed.** `refuse_at_restart_bound` answers `RestartBound` only where it read the stand's
note or the note's commit applied. So the set holds a task only behind a refusal whose note stands. A later stand has a
higher token, so it starts with the claim call that writes its own note. The case N1 below holds it.

**(b) A task in the set whose row no longer rests, or shows another token, gets its claim call.** The reading handed to
the call judges the end of the rest, so a rest that ends inside a pass is claimed one call later. A task that the index
no longer lists leaves the set by step 4. Until then the scan passes its goal events, which the take read before this
entry only to retire a cancelled task's event. So that retire comes later: the task leaves at the start of the third
claim walk behind the one that last refused or passed it, and the first take behind that start whose scan reaches the
event's page retires it (N2). On the service no walk starts under a pause or beside a held run, so there the retire
also waits for the walks behind them.

**(c) The bounds.** Where each index holds fewer than 4,096 rows at a page of 64, each a row the walk passes or its
goal event, no pass skips the wait: one call ends the walk and one ends the scan. Three standing states leave a walk
between two pages. The loop then steps with no wait between, behind at most 64 such passes in a row.

- Full pages with a claim answered otherwise than `RestartBound`: a lap of n such pages is n passes.
- More than one page of pending events that the scan takes and that stay pending. Measured beside 5,000 of them (79
  pages): 65 and 14 passes by turns between two waits, and about 1,100 record store calls a second at rest against 28
  before. They come from a second worker on the store, a done task whose finish named no event, or a peer that parks
  with its goal event unnamed. The first deployment makes none of the three.
- More than 4,096 tasks known to rest, each with a pending goal event, while the two walks end in different passes.
  Measured at 5,000: 65 passes every 5.5 s and about 1,600 calls a second, against two passes every 5 s while the walks
  end together.

The 64 passes stand in a row. A grant ends the row and starts the count again, by step 7. So in the first two states,
while each lap ends in a grant, the loop goes on with no idle wait, and it reads a stop at its next one. A loop whose
every step has work reads no stop before this entry either; the added steps are the mid-way passes between two grants.

So an event that a later round stored beyond the pending page its pass read, a limit of entry 461, is reached with no
idle wait while the scan stands between two pages. Behind a scan that ended at its last counted page one idle wait
stays.

**(d) The loop's wait** follows steps 6 and 8. The one step directly behind a pass that read mid-way comes with no
wait, so a paused, unread or quiet step can stand one idle period sooner than before. The case S1 holds the paused
step, which then takes its own wait.

**(e) A start** has an empty set. Beside N standing tasks its first walk takes about N/256 passes with no wait between
them, and the first arrival is claimed at the end of that walk.

**(f) Who reads the set.** The claim walk fills and reads it in each round that tries its claim, under that round's
reading. The pending scan reads it in every take, beside a held run and under a pause too, so a completion behind up to
63 pages of such events is bound in that take. The walk of parked tasks, `claim_kept`, neither reads nor fills it.

**(g) Two workers** keep a set each. A grant by the other worker shows another token, so this worker's next listing of
the task gets its claim call.

**(h) No wait stays unsettled.** An answer's event carries a correlation id, so the scan takes it as before whatever its
task (N3).

## The figures the form narrows

- *A call's four pages.* `SEEK_PAGES` counts the pages on which a call of `claim` makes a claim call. A page with none
  counts against `READ_ON_PAGES`. A passed page costs its page read, a reading of the store's clock and one
  `records_due` call.
- *A take's one pending page, with a call for each row.* A take reads up to 64 pending pages a source. It makes no
  call for a row it passes, and it reads on behind a page only where it passed every row, so it takes events from one
  page a source at most, as before.
- *The state a worker keeps across passes* gains three items: the resting set, the number of the claim walk, and the
  count of passes in a row that read mid-way. The set holds one entry for each task refused or passed in the last two
  walks and the running one. All three end with the process.

## Rule CL-16 of #209, amended by name and provisionally

The rule as the entry `337-the-sentences-that-a-stand-ending-by-time-ends-or-narrows.md` amended it, from its line 46:
"Amended: a seeking pass whose full page drew `RestartBound` from every claim reads the next page in the same pass, up
to four pages in all, and from a dropped cursor claims an eligible task behind k such pages with no idle pass where k
is at most 3."

What holds now: a seeking worker passes a listed task with no claim call while the task's row rests and shows the token
of this worker's last refusal of it. A full page whose every row was refused at the bound or passed is read on behind
in the same call, up to four pages with a claim call and up to 64 with none. From a dropped cursor an eligible task
behind k full pages of passed tasks is claimed with no idle pass where k is at most 63. A pass that reads mid-way is
followed by the next with no idle wait on the service, behind at most 64 such passes in a row.

This amendment is provisional. CL-16 keeps its landed wording until the decision panel has ruled on the pull request as
built.

## The landed sentences this entry narrows

Each entry named here keeps its bytes. Each sentence is quoted whole, by its entry and the line it begins on at this
ticket's base, with what holds now beside it. A *known* task below is one that the worker's resting set holds at the
token its row shows, while it rests. The list is what a search of `docs/decisions/` found and is no closed list.

**Of `337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md`.**

- Line 8: "**The read-on.** A seeking pass whose page is full and whose every claim answered `RestartBound` reads the
  next page behind that page's own last pair inside the same pass, up to `SEEK_PAGES`, four, pages in one pass (`seek`
  of `crates/tod-kernel/src/worker/mod.rs`)." Now a page of passed rows is read on behind as well, and the four pages
  are those with a claim call. A call reads up to 64 further pages with none.
- Line 19: "Behind four full pages of resting tasks the pass is `Idle` with its cursor behind the fourth page, and the
  next pass reads on from there." Now that holds where each of the four pages drew a claim call.
- Line 20: "From a dropped cursor, with every claim of each full page ahead answered `RestartBound` and no kept task or
  fault ending the pass, an eligible task behind k full pages of resting tasks is claimed with no idle pass where k is
  at most 3, and behind one idle pass for each four full pages from there: on the service, one idle wait of 5,000 ms a
  claim for each 256 resting tasks, for as long as they rest, since a grant drops the cursor." Now that count of passes
  holds for the walk that first meets the tasks. Behind known tasks alone the eligible task is claimed with no idle
  pass where k is at most 63. The service takes no idle wait between passes that end between two pages, within the
  count of 64.
- Line 41: "The one wait a page that stays is the take-in's, which `337-the-limits-of-a-stand-that-ends-by-time.md`
  states with its range by the phase of the take-in's cursor." Now that wait is gone for a page whose every event the
  scan passes, since the take reads on behind it. A page with an event that the scan takes still ends the scan's call,
  and the next pass follows with no idle wait, within the count of 64.
- Line 57: "A seeking pass that meets k full pages of resting tasks ahead of an eligible task, k at most 3, makes k page
  reads and 64 k refused claims more than a pass that starts at that task, and ends `Claimed`; a pass that meets four
  reads four pages, makes 256 refused claims and ends `Idle`." Now that holds for the pass that first meets them. A
  pass over k full pages of known tasks makes k page reads more and no refused claim.
- Line 62: "A pass over resting pages makes these claims at every seeking pass while they rest." Now it makes them once
  for each task that the set does not hold at its row's token, and a known task draws no claim call.
- Line 63: "Derived from the code and those figures, with no measurement: behind 255 resting tasks whose notes stand,
  every idle pass reads four pages, the last one short, and makes 255 refused claims of three gets each, about 895 point
  reads a pass, where the default branch makes about 321 a pass over its cycle of four pages; behind 256 the empty page
  of every second pass halves the head's mean." Now, with each task known, an idle pass behind 255 reads the same four
  pages and makes no refused claim. Behind 256 every idle pass reads five pages, the last one empty.
- Line 68: "The mean of refused claims per idle pass stands highest just below a multiple of 256, at about 255." Now
  that mean is 0 once each task is known. The passes that fill the set make at most 256 refused claims each round.

**Of `337-the-limits-of-a-stand-that-ends-by-time.md`.**

- Line 32: "The take-in binds a new event one page of a source's pending events a pass (`take_in` of
  `crates/tod-kernel/src/worker/inbox.rs`), and the event of a task at the bound stays pending." Now the event still
  stays pending, and a take reads on past up to 63 pages of such events to the new event's page.
- Line 33: "So the read-on ends the wait of a batch's later claims below four pages, and the first claim of a batch and
  a lone arrival still wait on the take-in's walk of such events." Now the first claim of a batch and a lone arrival
  wait on that walk only behind pages with an event that the scan takes, or behind more than 63 pages of passed ones.
- Line 35: "Derived from the code of `take_in` and no measurement, for k whole pages of such events that stand
  unchanged, a count of pages that the walk cached over them, a lone arrival whose key sorts last and one take-in a
  pass: an arrival that meets the walk at its start, as a batch meets a new worker, binds behind k idle passes, one that
  meets it part way binds behind between k and 2k - 1, and one behind a short last page can bind sooner." Now, where
  each of those events is a known task's and k is at most 63, one take reads the k pages and the arrival's page, so a
  scan that starts behind the arrival's commit binds it in that pass. The quoted counts of passes hold for pages with
  an event that the scan takes.
- Line 41: "A pass over resting pages makes the claims that the seek's entry prices at every seeking pass while they
  rest." Now it makes them for the tasks that the set does not hold at their rows' tokens.
- Line 42: "From a dropped cursor, with every claim of each full page answered `RestartBound`, each claim behind four or
  more full pages waits one idle pass for each four full pages; a kept cursor can add one pass for a task listed ahead
  of it and save one for a task listed behind it." Now a claim behind up to 63 full pages of known tasks waits no idle
  pass. The clause on a kept cursor stands.
- Line 50: "What no case observes: the service's loop over its on-disk stores under the rule, which the ticket's probe
  runs in a scratch copy and no landed case holds; two workers' commits racing for the grant behind a rest; a renewal
  that lands inside a refusal behind a rest or between a grant's plan and its retry; a failed read of the task over a
  rest's end; a cancelled task at the bound in the rig's fault phase; more than four pages of resting tasks on the
  service; and the day's rows, which are a measurement." Now the worker's cases read five full pages of 64 resting tasks and
  64 pages of one. More than four pages of them on the service are read by the outside measurement and by no landed
  case. The other items stand.

**Of `337-the-sentences-that-a-stand-ending-by-time-ends-or-narrows.md`**, beside its amendment of CL-16 above.

- Line 52: "The limit "a task behind full pages of tasks at the restart bound waits one idle period a page", which
  `216-the-limits-of-the-service-and-its-loop.md` repeats, narrows to the take-in's wait of a batch's first claim and of
  a lone arrival, whose range by the phase of the take-in's cursor the limits' entry states, and to one idle pass for
  each four full pages behind more than three." Now both waits narrow again: the take-in's to pages with an event that
  the scan takes, and the walk's to tasks that the worker has not refused at their tokens. Neither is an idle period on
  the service within the count of 64.
- Line 132: "**Of `272-a-worker-claims-a-task-it-parked-in-the-pass-that-settles-it.md`.** "and then reads the work
  queue's page as before" narrows: behind the walk of kept tasks, the pass reads up to four pages where each before drew
  `RestartBound` from every claim of a full page." Now the four pages are those with a claim call, and up to 64 with none
  stand beside them.

**Of `337-the-cases-of-a-stand-that-ends-by-time.md`.**

- Line 18, the row of case 20: "Behind 63, 64, 128 and 192 tasks at the bound, each of four eligible tasks is claimed
  with no idle pass, in a pass of 1, 2, 3 and 4 page reads; behind 256 each is claimed behind one idle pass of four page
  reads." Now behind 256 and 320 the first eligible task is claimed behind one idle pass of four page reads, and each
  of the other three with no idle pass, in a pass of 5 and 6 page reads. Behind each count those three draw the one
  claim call of their pass.
- Line 53: "Case 21's runner refuses eight submits, one in each wake, and then answers; each pass inside the rest reads
  one short page and looks up the stand's note once, and the rest leaves one note; the delivery that woke the task stays
  `Pending` through the rest and behind the recovered run's context, which names the task and that one delivery, and is
  `Handled` behind the finish." Now the first pass inside the rest looks up the note once and the other two not at all.
  The rest of the sentence stands.
- Line 97: "New: one pass reads `Claimed` with three page reads: the task at the bound, refused with its note's put; the
  task listed again, refused at the stand's note with no put; the pending task, granted." Now the task listed again is
  passed: the pass reads neither its row nor its note. The page reads, the puts and the grant stand.

**Of `418-a-seeking-pass-claims-behind-each-chunk-of-its-take-in.md`**, with what entry 461 already narrows.

- Line 13: "*The rest.* In the first round, and in every later round in which a chunk consumed a delivery, the pass runs
  the rest of the take-in once: for each source the pending summary where the scan holds no counted remainder and one
  page of pending events with `take_event` for each, then the page of due waits and the walk of open calls, with the
  worker's cursors as they stand." Now the pending scan reads up to 64 pages a source, with `take_event` for each event
  that it does not pass.
- Line 17: "*The claim.* Behind the rest the pass tries the claim as the base holds it: the walk of the kept tasks, then
  up to `SEEK_PAGES`, four, pages of the claimable index, with `Kernel::claim` for each listed task until one is
  granted." Now the walk of the index reads up to four pages with a claim call and up to 64 with none, and it calls
  `Kernel::claim` for each listed task that it does not pass.
- Line 45: "Each claim starts at the worker's claim cursor and reads up to `SEEK_PAGES` pages, and each walk of the kept
  tasks reads each kept row, so both now run once a round." Now the bound on the pages is the one of line 17 above.
- Line 53: "With several sources a round takes one chunk of each open source, then each source's pending page, then the
  due page and the walk." Now a source's turn at its pending page is up to 64 pages, all read ahead of the next
  source's.
- Line 78: "*`Worker::take_in` keeps its order of calls for any number of sources:* for each source the loop
  `intake_into` to the page and then that source's pending page, then the due page and the walk." Now the loop
  `intake_into` runs once for a source, ahead of the first of its up to 64 pending pages.
- Line 107: "Its count of idle passes behind k full pages of resting tasks holds for a pass of one round; each further
  round's claim reads on from the kept cursor by up to four more pages." Now by up to four more with a claim call and up
  to 64 more with none.
- Line 181: "What a seeking pass does with pending events that are already bound, a page of up to 64 and two row reads
  for each at every rest, now runs once a round." Now the two row reads are made for each such event whose task the set
  does not hold. An event that the scan passes costs its place on its page.

**Of `461-a-later-round-of-a-seeking-pass-runs-only-what-it-has-to-act.md`.** Where this entry says "each source's
pending page" of a round (lines 6, 16, 28, 116, 173, 174 and 180), it now reads as up to 64 pages a source, by step 5.

- Line 69: "The first round of the next seeking pass reads one pending page per source and one due page." Now it reads
  up to 64 pending pages a source, reading on behind pages of passed events alone, and one due page.
- Line 71: "Behind a pass that ends `Idle` with no delivery unread, the next pass comes with the next wake or the loop's
  idle wait of 5 s." Now the next pass also comes at once behind a pass that reads mid-way.
- Line 164: "Now each claim still starts at the cursor and reads up to four pages, and each walk of the kept tasks reads
  each kept row; both run in the first round and in each later round that has a ground for its claim." Now the four
  pages are those with a claim call, beside up to 64 with none.
- Line 202: "Now four pages a round holds for each round that tries its claim." Now it holds for the pages with a claim
  call.
- Line 207: "Now a further round whose worker holds a claim cursor still reads on from it by up to four more pages, since
  the cursor is a ground for its claim; a further round with no cursor tries its claim only where its pages bound an
  event, settled a wait or retired an event." Now by up to four more with a claim call and up to 64 more with none. Its
  second clause stands.
- Line 215: "Now one page and one rest a round holds for the first round and for each later round with a ground for its
  pages; a later round with none reads no pending page." Now one rest a round holds, over up to 64 pending pages a
  source.
- Line 241: "Now it runs in the first round and in each later round that runs its pages, where a chunk of the round
  stored an event or the lost list holds an event's key." Now it runs there for the bound events that the scan does not
  pass.
- Line 330: "Each of these waits for a ticket of its own: the walks behind tasks at the restart bound, which also take
  away the cost of a later round's claim that reads on from its cursor; the due wait behind unread deliveries; the walk
  of open calls beyond the first round, where a measured row shows an open call probed late; another part of the lease
  term, where a row shows a sixth too short or too long; and the flag out of the chunk named under "The lost list as a
  ground"." Now the first of them is this entry's: a later round's claim that reads on from its cursor makes no claim
  call for a known task. The others still wait.

**Of `276-a-held-run-s-pass-takes-in-at-a-bound-of-1-000-ms.md`.**

- Line 67: "Derived by reading the code, and counted at one such event alone: each bound pending event with no
  correlation id in the page that the take-in visits adds 2 reads (its event row and its task row) to every take-in while
  it stays pending, at most one page of pending rows a source a take-in." Now an event whose task the set holds adds
  neither read, and a take-in visits up to 64 pages a source where it passes every row of each page ahead of the last.
  The 2 reads stay for the other events, one page of them a source at most.
- Line 208: "The take-in's own time lies between the pass's judgments and its relay, under the run's lease, where before
  this entry the worker held no run while it took in; one take-in is at most one page a source." Now one page a source
  holds for the arrivals and for the events that the scan takes. The pages of passed events add up to 63 page reads a
  source to that time.

**Of the entries of ticket 82.**

- `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md`, line 5: "For each source in the worker's list it
  calls `intake(source, page)` and reads one page of the source's pending events through
  `records_with(&IndexEntry::PendingSource(source), after, page)`, where `after` is the last key of that source's
  previous page and a page shorter than the limit sets the cursor back to the start." Now it calls the intake once and
  reads up to 64 such pages, each behind the last key of the page before it.
- The same entry, line 9, its second sentence: "An event bound to a task, with no correlation id, is retired where its
  task is stored `Cancelled`." Now that retire waits, for a task in the set, until the task leaves it, as answer (b)
  states.
- `82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`, line 12: "In addition to the phase, lease, run ID,
  deadline and unknown-submit count, intake needs each distinct source's page key and remaining page budget (or a count
  still to retry), and retry state for known completions." Now the resting set, the number of the claim walk and the
  count of passes that read mid-way join the items that later entries added to that list.

**Of the entries of ticket 216.**

- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`, line 60: "After an idle pass, a quiet pass, `Unread`
  or a paused take-in that stored nothing it waits; after every other outcome it steps again at once." Now it also steps
  again at once behind an idle pass that reads mid-way. The catalog's SV-21, which
  `392-the-loop-ends-unhealthy-at-the-eighth-failed-read-of-the-sto.md` quotes, narrows with it.
- `216-the-limits-of-the-service-and-its-loop.md`, line 45: "Where no task is claimable, or under the pause, the step
  then reads idle and the loop waits one idle period, or until a wake, before it reads the next page." Now, with no pause,
  the loop reads the next page at once where the step's pass reads mid-way, beside what entry 219 narrows.
- `216-the-working-figures-of-the-service.md`, line 6, its second sentence: "After a pass with nothing to do the loop
  waits this long or until a wake." Now a pass that read mid-way has pages of its walk or of a pending scan left to read,
  and the loop steps again at once behind it.

**Of `219-the-loop-takes-no-idle-wait-behind-a-page-of-repeats.md`.**

- Line 4: "The service's loop waits one idle period, or until a wake, behind a step that reads idle." Now it waits there
  unless the intake cursor moved with deliveries behind it, as that entry states, or the step ran a pass that reads
  mid-way.
- Line 8: "The wait stays where the cursor did not move, where it reached the last position, and where one of these
  reads fails, so a cursor that cannot move still waits one idle period a step." Now, in each of those three states, a
  pass that reads mid-way is followed by no wait, behind at most 64 such passes in a row.
- Line 15: "Each step that takes no wait moved the cursor toward the spool's last position, so the loop takes one step a
  page and waits once the cursor stands there; an append that arrives in that time extends the walk as new work does."
  Now an idle step that takes no wait either moved the intake cursor or left the claim walk or a pending scan between two
  pages. With no delivery unread the loop waits at least once in 65 passes in a row that end `Idle`.
- Line 24: "From this change that wait holds for a page behind which the spool holds no further delivery, and where the
  cursor's position or the spool's last position does not read; behind a page of repeats with a delivery behind it, the
  loop reads the next page at once." Now that wait holds there where the pass does not read mid-way.

**Of `273-a-seeking-pass-ends-at-the-first-claim-that-the-store-s-paus.md`.** Under a pause a seeking pass passes known
tasks as it does without one, and a passed row asks the store's scope row nothing. On the service the step function
calls the take-in alone under a pause that it reads, so there these are the reads of one pass at most, whose pause
committed behind the step's own read.

- Line 26: "Each paused pass makes at most one claim: of the first kept task that stands `Pending` under this worker's
  live lease, with no page read, or else of the first listed task of one page." Now at most one claim still holds: of the
  first such kept task, as before, or else of the first listed task that the walk does not pass, on any of the pages that
  the call reads. A paused pass over known tasks alone makes none.
- Line 28: "A paused pass reads no second page, since its first claim ends it ahead of the read-on of
  `337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md`." Now it reads on behind a full page of known tasks, and
  its first claim still ends it.
- Line 29: "Where a cursor stood when the pause began, the first seeking pass under the pause drops it, and reads behind
  it where no kept task's claim ends the pass first; the later seeking passes under the pause start at the first page."
  Now a paused pass that ends behind 64 full pages of known tasks keeps its cursor there, and the next one starts at it.
- Line 31: "The first seeking pass behind the resume then claims a kept task that stands `Pending`, or else reads the
  first page and claims the first task that `claim` grants, reading on past full pages of `RestartBound` answers as that
  entry states." Now it reads from the kept cursor where the last paused pass kept one, and passes known tasks.
- Line 52, its second sentence: "Where the walk finishes without a claim, the pass goes on to one page read (a reading of
  the store's clock and one `records_due` call) and, where the page lists a task, one refused claim of the first listed
  task." Now each round that tries its claim goes on to up to 64 such page reads, each behind a full page of known tasks
  but the first, and to one refused claim of the first listed task that it does not pass.
- Line 121: "Behind a resume the walk starts at the first page where a seeking pass ran under the pause, since that pass
  dropped the cursor." Now that holds where the last such pass ended at a claim, a failed read or a short page.
- Line 130: "Under a pause each seeking pass still runs the take-in, reads the rows of the kept tasks that its walk
  reaches, reads one page if the kept walk finishes without ending the pass, and makes at most one claim." Now it reads
  up to 64 pages in each round that tries its claim, by the same rule.

## The landed cases that move

Three landed cases of `acceptance::p5` in `crates/tod-kernel/tests/acceptance_p5_loop.rs` change expectations, each an
exact equality. No other landed case of the workspace changes.

| Case | What turns | Old | New |
|---|---|---|---|
| `seeking_passes_read_on_past_full_pages_at_the_restart_bound` | from each row's second eligible task on: the idle pass ahead of the claiming one; the claiming pass's page reads behind 63, 64, 128, 192, 256 and 320 resting tasks; the task rows it reads | an idle pass of 4 pages at 256 and 320; 1, 2, 3, 4, 1, 2; each resting task of its pages, then the granted one | no idle pass; 1, 2, 3, 4, 5, 6; the granted task alone |
| `a_task_parked_by_eight_failed_wakes_runs_to_its_end_behind_the_rest` | the reads of the stand's note at the three readings inside the rest | 1, 1, 1 | 1, 0, 0 |
| `seeking_passes_at_a_page_of_one_claim_behind_each_listing_of_a_task_at_the_bound` | the pass's reads behind a late renewal | task, note, task, note, granted | task, note, granted |

## The cases this entry adds

The first five stand in the same module, the sixth in `crates/tod/tests/serve.rs`.

- N1, `a_later_stand_of_a_task_known_to_rest_gets_its_claim_call_and_its_note`: a task's first claim answers `Contended`
  and fills nothing, its second is refused with its note. Its row is then put again at a higher token. The next pass
  makes one claim call for it, two notes stand, and the pass behind that makes none.
- N2, `a_cancelled_task_leaves_the_resting_set_and_its_event_is_retired_at_the_fourth_pass`: a task with a pending goal
  event is refused, passed and then cancelled. The event reads `Pending` behind the next three passes and `Handled`
  behind the fourth.
- N3, `a_take_reads_on_past_the_goal_events_of_resting_tasks_to_the_completion_behind_them`, at a page of one: the
  second pass reads three pending pages and settles the wait of a resting task. A take-in over two arrivals reads four
  pending pages and stores one arrival. At a page of two, a take stops at a page of one event passed and one taken.
- N4, `a_pass_reads_64_pages_of_resting_tasks_and_64_of_their_events_and_midway_ends_at_64`, at a page of one: over 65
  known tasks a pass reads 64 claimable and 64 pending pages with no claim call and reads mid-way. The next reads two
  and one and does not. With the first of them stood anew, the page with its claim call leaves the bound of 64 to the
  pages with none: the pass reads 65. Over 66 half leases `midway` reads true behind passes 1 to 64, false behind the
  65th and true behind the 66th.
- N5, `midway_reads_false_behind_a_failed_page_read_and_behind_a_quiet_pass`: seven passes over events of tasks under
  another worker's lease read true, false, true, false, true, false, true. The second pass's pending page read fails,
  the fourth's claimable page read fails and the sixth pass is quiet. A pass of two rounds reads false where the pending
  page read of either round fails, and true where neither does, each time with the scan between two pages.
- S1, `a_pass_that_ends_midway_is_followed_by_no_wait_and_the_paused_step_behind_it_by_one`: 64 half leases end the first
  pass mid-way, and a pause lands at its stop point. The log reads idle step, paused step, wait.

## What waits

The due wait behind unread deliveries, and a holder behind the loss of its lease, are each a ticket of its own. This
entry adds no line for these: a kept place behind the pages of resting tasks; a port read that lists the tasks at the bound;
a set that outlives the process; a scan that passes by an event whose task runs under another worker's lease; and the
pass's enrollment in a formal lane. Two sources on one host stand unproven through the service, which wires one: an
outside run read them on the worker. The simulation rig steps no worker's seeking pass, so its seed set judges nothing
of this form.
