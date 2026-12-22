# A later round of a seeking pass runs only what it has to act on
Area: Worker loop

This entry narrows the rounds of `418-a-seeking-pass-claims-behind-each-chunk-of-its-take-in.md`. A seeking pass
of the worker, `Worker::pass` in the phase `Seeking`, keeps its first act, `stop`, and its reading of the store's
clock at the top of the pass. Its first round stays as entry 418 states it: one chunk of each open source, the
rest of the take-in (each source's pending page, the due page and the walk of open calls), and the claim under
the pass's reading. Each round behind the first runs four steps:

1. *The clock.* Where no source is left open, the pass ends as `Idle`. Otherwise the pass reads the store's
   clock, and where the read fails, or where `SEEK_BOUND_MS` or more have passed since the pass's reading, the
   pass ends as `Idle` and takes no further chunk. `SEEK_BOUND_MS` is
   `LEASE_TERM_MS / 6`, 5,000 ms, one private constant of `worker/mod.rs` beside `RENEW_AHEAD_MS`.
2. *The chunks.* One chunk of each open source, as in entry 418. A round whose chunks consumed no delivery
   ends the pass as `Idle`.
3. *The pages*, each source's pending page and then the due page, where the round has one of two grounds. *A
   stored event*: a chunk of the round stored an event, by the chunk's outcome, so also where its
   acknowledgement failed. *A lost payload*: the pass's lost list holds an event's key. The walk of open calls
   runs in no round behind the first.
4. *The claim*, under the reading of step 1, where the round has one of two grounds. *A page's act*: the pages
   of step 3 bound an event, settled a wait or retired an event in this round, so `TakeIn::bound`, `settled` or
   `retired` rose. *A standing claim walk*: the worker holds a claim cursor, which an earlier claim left behind
   a full page.

Those four grounds are what the round has to act on. A round with none of them adds one call of the record store
to its chunks' calls, the clock's. `take_chunks` adds the stored events of each chunk's `IntakeOutcome` to the
pass's `TakeIn::stored`, and `IntakeOutcome` keeps its bytes. No field of the worker says which round runs: the
argument of `take`, `Ahead`, gains the variant `LaterChunks`, under which `take` runs each source's pending page
and the due page and no walk.

## The cost this entry takes away

Under entry 418 each later round whose chunks consumed a delivery ran the rest of the take-in (each source's
pending page, the due page and the walk of open calls) and the claim, whatever it held to act on. Issue #461
gives the outside measurement that read that cost, one run a cell, on the default branch beside its first parent
and on a scratch build of this form; its figures are that measurement's and no case of this entry's. The rows
that "What waits" names are the rows of that measurement. A third of a lease term is the goal that the issue sets
for its rows 1 and 3, the longest seeking pass; no measurement of this entry ties that goal to a lease's renewal.

## The lost list as a ground

The pass's lost list is `TakeIn::lost` of the one `TakeIn` that a pass keeps across its rounds. The pending page
and the due page of each round that runs them, the first round always, add an event's key where its completion's
payload reads missing (`settle` in `worker/inbox.rs`). A repeat of that event's delivery puts the payload back
inside its chunk (entry `407-a-repeat-of-a-delivery-puts-its-event-s-lost-payload-again.md`), which the chunk's
outcome does not report, so the second ground asks the list alone: a round that passed step 2 and stored no event
took a repeat.

Its limits. No key leaves the list inside a pass (`lose`), so once it holds an event's key every later round of
that pass runs the pages, also behind the payload's return, as under entry 418. Where those pages find the payload
still missing, that event gives the round no ground for its claim. The ground does not cover a lost payload that
no page of the pass has met. Restoring that payload gives the round no ground of its own to run the pages. A
later pending or due page can settle the wait when it reaches the completion or the wait. An outside seat
played that limit on a scratch build: a pass of `(3, 31, Idle, 1, 1)` with the wait `Open`,
then `Completed` behind the next pass. A flag out of the chunk that says a payload was put back would act in the
pass; it waits for a root that holds lost payloads behind more than a page of pending events.

## What the form rests on

*What a pass that ends at the bound leaves.* The bound is read between rounds alone, and a chunk commits its
events with its cursor in one transaction, so no event is stored without its cursor, and the unread deliveries
stand behind it. The kept list, the lost list and the places of the pending scan, the due page, the walk of open
calls and the claim walk stay in the worker; a chunk's dated prefix ends with the pass, as where a claim ends one.
The service's loop starts the next pass at once where a pass moved the cursor and deliveries remain (`behind` in
`crates/tod/src/serve/run.rs`). The case `a_later_round_ends_the_pass_once_a_sixth_of_a_lease_term_has_passed`
holds it.

*What a skipped page or claim leaves.* Nothing is lost, and two end states move. What a skipped page or claim
would have acted on stays in the store. The first round of the next seeking pass reads one pending page per
source and one due page. A wait that falls due inside the pass, or an event or task
that the clock or another handle made ready, can stand beyond the next pass's pages. Behind a pass that
ends `Idle` with no delivery unread, the next pass comes with the next wake or the loop's idle wait of 5 s. The
end states: a wait
that falls due behind a pass's first round, whose completion a later chunk stores ahead of the next due page,
ends `Completed`, where under entry 418 a round of repeats between the two times timed it out; and the wait of an
open call whose job is gone can end `TimedOut` ahead of the walk that would cancel it. The cases
`a_wait_that_falls_due_in_a_round_of_repeats_is_completed_by_a_later_chunk` and
`a_gone_call_s_wait_times_out_where_a_later_round_s_walk_would_cancel_it` check those outcomes, respectively.

*The walk of open calls.* No chunk changes the sandbox's report that the walk reads (`serve_parked`), and a stored
completion is settled by its round's pending page. The skip matters in a later round that has a ground beside open
calls: without it such a round probes a page of open calls. The case `a_later_round_runs_no_walk_of_open_calls`
holds it.

*The clock.* The call of step 1 is the form's cost in record store calls, one for each later round that starts
with a source open, in a pass whose claims end nothing: 63 in a pass of one source that consumes one delivery in
each of 64 rounds, and none in a pass over an empty spool, whose first chunk closes its source. The case
`a_pass_over_an_empty_spool_reads_the_store_s_clock_in_its_first_round_alone` holds the last. The claim's kept
walk judges each kept lease by the round's reading: a kept task whose
lease ended inside the pass leaves the kept list with nothing stored; once `Pending` it is listed by the claimable
index 1 ms past its expiry, and the claim there grants a full term by the store's clock. The case
`a_later_round_s_claim_judges_a_kept_lease_by_the_round_s_reading` holds it. Its limit: that claim stands behind
what the index lists ahead of the task.

*The figure.* A pass ends at most one round behind the bound, so a sixth holds a pass under a third of a lease
term wherever a round takes under a sixth. A round that passes the bound runs whole and is the pass's last: the
form bounds no single round.

*The gain of entry 418.* A new key in a later round is still claimed in that pass, also where its acknowledgement
failed: the expectations of the cases that hold it keep their bytes.

## The sentences of entry 418 this entry narrows

Entry 418 keeps its bytes. Each sentence below is quoted whole from it, by the line it begins on, with what holds
now beside it.

Line 4: "It keeps its first act, `stop`, and its one reading of the store's clock, and then runs rounds of four
steps:" Now the pass keeps `stop` and its reading at the top, its first round runs steps 1 to 3 of entry 418, and
each later round that starts with a source open reads the store's clock once more ahead of its chunks and runs the
steps of this entry.

Line 13: "2. *The rest.* In the first round, and in every later round in which a chunk consumed a delivery, the
pass runs the rest of the take-in once: for each source the pending summary where the scan holds no counted
remainder and one page of pending events with `take_event` for each, then the page of due waits and the walk of
open calls, with the worker's cursors as they stand." Now the first round runs the rest as quoted. A later round
in which a chunk consumed a delivery runs each source's pending page and the due page only where a chunk of the
round stored an event or the pass's lost list holds an event's key, and it runs no walk of open calls.

Line 17: "3. *The claim.* Behind the rest the pass tries the claim as the base holds it: the walk of the kept
tasks, then up to `SEEK_PAGES`, four, pages of the claimable index, with `Kernel::claim` for each listed task
until one is granted." Now the first round tries that claim under the pass's reading. A later round tries it under
its own reading of the store's clock, and only where its pages bound an event, settled a wait or retired an event,
or where the worker holds a claim cursor.

Line 21: "4. *The next round.* With no end in step 3 the pass goes to step 1." Now, with no end in a round, the
pass ends as `Idle` where no source is left open; otherwise it reads the store's clock and ends as `Idle` where the
read fails or where `SEEK_BOUND_MS` or more have passed since its reading, and else goes to the chunks. A later
round that tries no claim also goes on to the next round.

Line 25: "So a pass takes at most one chunk of each source ahead of each claim it tries, where before it took every
chunk that had arrived, up to 64 deliveries a source, ahead of one claim." Now a pass takes at most one chunk of
each source a round, and a later round tries the claim only on its grounds, so the chunks of several rounds can
stand between two claims of one pass.

Line 33: "A pass over an empty spool runs one chunk that finds nothing, the rest and the claim, as before." Now that
holds as quoted: the first round's chunks close every source, so the pass ends behind the claim with no further
reading of the store's clock.

Line 33: "A pass with nothing claimable takes up to 64 deliveries a source, as before." Now that holds where each
later round starts inside `SEEK_BOUND_MS` of the pass's reading; a pass whose later round starts past it ends as
`Idle` with the deliveries behind it unread, and the next pass takes them.

Line 34: "A chunk's error ends that source's taking for the pass; the rest and the claim still run behind it in the
first round, as they did behind a failed take-in, and in a later round where the chunk consumed a delivery ahead
of its error." Now a chunk's error still ends that source's taking, and the first round runs the rest and the
claim as quoted. In a later round whose chunks, of any source, consumed a delivery, such a chunk gives the round
its pages where it stored an event, a chunk whose
commit landed and whose acknowledgement failed among them, or where the lost list holds an event's key, and its
claim on the grounds of step 4.

Line 41: "Where the pass claims nothing, a round adds one rest and one claim for each further chunk that consumed a
delivery." Now a later round adds one reading of the store's clock, its rest only on the grounds of step 3 and its
claim only on the grounds of step 4; a later round of repeats alone, while the lost list holds no event's key and
the worker holds no claim cursor, adds the clock's read to its chunks' calls.

Line 42: "On an otherwise empty store a pass over 64 repeats makes three rests and three claims where it made one
of each before: 14 calls of the record store more by reading, seven for each further round as the code counts
them (the pending summary, the page of pending events, the store's clock and the due page of the rest, the
store's clock of the walk, and the store's clock and the claimable page of the claim)." Now such a pass makes one
rest and one claim, and two readings of the store's clock more than the order before entry 418, one ahead of
each later round's chunks.

Line 45: "Each claim starts at the worker's claim cursor and reads up to `SEEK_PAGES` pages, and each walk of the
kept tasks reads each kept row, so both now run once a round." Now each claim still starts at the cursor and
reads up to four pages, and each walk of the kept tasks reads each kept row; both run in the first round and in
each later round that has a ground for its claim.

Line 47: "A source that answers short reads gives one round a read, so a pass runs at most 64 rounds a source." Now
that holds, and a pass also starts no round once `SEEK_BOUND_MS` has passed since its reading, so it ends at most
one round behind that bound.

Line 53: "With several sources a round takes one chunk of each open source, then each source's pending page, then
the due page and the walk." Now a round takes one chunk of each open source; the first round then runs each
source's pending page, the due page and the walk, and a later round runs each source's pending page and the due
page on the grounds of step 3 and no walk.

Line 79: "A round's rest is the same pending page for each source and the same due page and walk, so both run
through one function of `worker/inbox.rs`, `take`, whose argument says whether each source's loop `intake_into`
runs ahead of its pending page." Now both still run through `take`, and its argument `Ahead` also says whether the
walk runs: `Ahead::Intake` and `Ahead::Chunks` run it, and `Ahead::LaterChunks` runs each source's pending page
and the due page alone.

Line 93: "A round runs the rest of the take-in behind its chunks, takes the claim cursor out of the worker, walks the
kept list and reads the page, so a pass of several rounds reads one page of kept rows and makes one point read of
a kept task's row for each entry its walk reaches in each round." Now the first round does all of that, and a
later round runs its rest and its claim each on its own grounds, so the point reads of kept rows and the page
reads come in the first round and in each later round that tries its claim.

Line 100: "A pass that meets a pause at its claim has taken one chunk of each source still open and one rest in
each round up to that claim, so a pause met in the first round follows one chunk of each source and one rest."
Now a pause met in the first round follows one chunk of each source and one rest, as quoted; a pause met in a
later round follows one chunk of each source still open in each round, the first round's rest, and the rest of
each later round that had a ground for its pages.

Line 102: "A paused pass whose pages list no task reads one page in each round that reaches its claim, and it still
makes at most one claim, since a refused claim ends the pass." Now that holds, and a later round reaches its claim
only on the grounds of step 4.

Line 104: "- Of `337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md`: "up to `SEEK_PAGES`, four, pages in
one pass", which reads as four pages a round; and "The walk of the index follows the take-in, which ends no
seeking pass whatever it answers": a later round whose chunks consume nothing ends the pass ahead of its rest and
its claim." Now four pages a round holds for each round that tries its claim. A later round also ends the pass as
`Idle` ahead of its chunks where the store's clock fails or `SEEK_BOUND_MS` has passed since the pass's reading,
and a later round whose chunks consume a delivery runs its rest and its claim each only on its grounds.

Line 107: "Its count of idle passes behind k full pages of resting tasks holds for a pass of one round; each further
round's claim reads on from the kept cursor by up to four more pages." Now a further round whose worker holds a
claim cursor still reads on from it by up to four more pages, since the cursor is a ground for its claim; a
further round with no cursor tries its claim only where its pages bound an event, settled a wait or retired an
event.

Line 115: "- Of `337-the-limits-of-a-stand-that-ends-by-time.md`: "The take-in binds a new event one page of a
source's pending events a pass", "one take-in a pass" and "each claim behind four or more full pages waits one
idle pass for each four full pages", which read as one page and one rest a round and hold for a pass of one
round." Now one page and one rest a round holds for the first round and for each later round with a ground for
its pages; a later round with none reads no pending page.

Line 118: "- Of `306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md`: "whose `seek` runs `take_in` and
then `claim`" and "That step's `seek` runs `take_in` and then `claim`", which read as one or more rounds of
chunks, the rest and the claim; a grant still ends the seek of the step." Now they read as a first round of
chunks, the rest and the claim, then rounds of the store's clock and chunks, each with its rest and its claim
where it has a ground for them; a grant still ends the seek of the step.

Line 142: "Each round's due page judges a wait against what the pass has stored by that round's rest." Now each
round that runs its pages judges as quoted, and a later round with no ground for its pages runs no due page, so a
wait that falls due inside the pass is judged by a later round's due page or by the next pass's first round.

Line 142: "A wait at or past its deadline whose completion stands in a later chunk of the pass, or in the backlog
that a claiming pass leaves unread, times out at the earlier rest, where one take-in of every chunk stored the
completion ahead of the due page and the wait ended `Completed`." Now a wait due at the first round still times
out there where its completion stands behind unread deliveries: the case
`a_due_wait_times_out_at_the_first_rest_ahead_of_its_completion_in_the_next_chunk` keeps its bytes and its
verdict. A wait that falls due behind the first round, whose completion a later chunk stores ahead of the next due
page, ends `Completed`, where under entry 418 a round of repeats between the two times timed it out.

Line 172: "A rest and a claim behind each chunk keep one rule for every pass." Now the first round keeps the rest
and the claim behind its chunks, and each later round keeps each of them behind its chunks where it has the
grounds of steps 3 and 4: one rule for every round behind the first.

Line 181: "What a seeking pass does with pending events that are already bound, a page of up to 64 and two row
reads for each at every rest, now runs once a round." Now it runs in the first round and in each later round that
runs its pages, where a chunk of the round stored an event or the lost list holds an event's key.

## The sentences of other entries this entry narrows

Each entry named here keeps its bytes. Each sentence below is quoted whole, by its entry and the line it begins
on, with what holds now beside it. The first round's kept walk still judges by the pass's reading; a later
round's kept walk judges by the reading of its step 1, which that step already reads for the bound, so the kept
walk adds no call of the record store.

Entry `272-a-worker-claims-a-task-it-parked-in-the-pass-that-settles-it.md`, line 29: "For each kept task the walk
reads the task's row through the kernel's own load and judges it by the pass's one reading of the store's
clock." Now that holds for the first round, and the rows of that entry's table that judge an expiry by the pass's
reading hold for it too; a later round's walk judges each kept row by that round's reading.

Entry 272, line 63: "An entry leaves the list at the first seeking pass whose walk reads its row in the table's
third row: another state, another holder or none, or an expiry before the pass's reading, where the expiry is the
one that row holds." Now an entry also leaves the list in a later round of a pass whose reading of step 1 stands
past the expiry its row holds.

Entry 272, line 65: "A grant or renewal of the task stores a new expiry, which a park keeps as it read it, so the
walk judges each entry by the lease its row holds now; until that lease expires the walk calls `claim` for the
entry only while the pass's reading stands at or before its expiry." Now, in a later round, the walk calls
`claim` for the entry only while that round's reading stands at or before its expiry.

Entry 272, line 139: "A walk that calls `claim` for every kept task without a read would grant a `Waiting` task,
and a walk that reads the store's clock once more costs one port call a pass; the walk judges by the pass's
reading, as the worker's renewal and deadline checks do." Now the first round's walk judges by the pass's
reading, and a later round's walk judges by the reading of its step 1, a call that the bound already pays for;
the worker's renewal and deadline checks keep the pass's reading.

Entry `337-the-sentences-that-a-stand-ending-by-time-ends-or-narrows.md`, line 190: "The module line of that
file, "Each pass judges time by one reading of the store's clock at its top.", narrows to the run's deadline, the
test of whether a renewal is due and the kept tasks' leases." Now the kept tasks' leases are judged by that
reading in a pass's first round alone; a later round judges them by its own reading of step 1.

Entry `219-the-loop-takes-no-idle-wait-behind-a-page-of-repeats.md`, line 15: "Each step that takes no wait moved
the cursor toward the spool's last position, so the loop takes one step a page and waits once the cursor stands
there; an append that arrives in that time extends the walk as new work does." Now a step whose pass ends at
`SEEK_BOUND_MS` can move the cursor by part of a page, and the loop steps again at once behind it, so the loop
takes one step for each pass up to the cursor's last position.

## The landed cases that move

Three landed cases of `acceptance::p5::claim_behind_each_chunk` in `crates/tod-kernel/tests/acceptance_p5_loop.rs`
change a line, five lines in all, each an exact equality. A pass reads as (reads of the intake, deliveries taken,
the pass's kind, pending pages, claimable pages). No other landed case of the workspace changes.

| Case | Pass | Old | New |
|---|---|---|---|
| `a_seeking_pass_claims_behind_each_chunk_and_stops_at_64_deliveries` | 100 repeats, no task claimable | `(3, 64, Idle, 3, 3)` | `(3, 64, Idle, 1, 1)` |
| | 70 repeats, the second chunk's acknowledgement fails | `(2, 60, Idle, 2, 2)` | `(2, 60, Idle, 1, 1)` |
| `a_round_takes_a_chunk_of_each_open_source` | an empty source ahead of 100 repeats | `(4, 64, Idle, 3, 3)` | `(4, 64, Idle, 1, 1)` |
| | two sources with deliveries | `(6, 64, Idle, 3, 3)` | `(6, 64, Idle, 1, 1)` |
| `a_later_round_s_claim_starts_at_the_cursor_the_round_before_it_left` | 40 repeats, a task claimable behind four pages at the restart bound | `(2, 40, Claimed, 2, 5)` | `(2, 40, Claimed, 1, 5)` |

In each of the first four a later round's chunks stored no event, the lost list holds no key and the worker
holds no claim cursor, so the later rounds run no page and no claim. In the fifth the second round runs no page and runs its claim on the claim
cursor that the first round's four full pages left, and the task behind those pages is still claimed in that
pass.

## The cases this entry adds

The following five cases check the lost payload, the time bound, the claim's clock reading, the open-call walk
and the empty spool. The same module also checks the wait outcomes above and the lists and scan positions
the worker keeps at the bound.

- `a_repeat_beside_a_lost_payload_runs_the_pages_and_the_claim_of_its_round`: a parked task's completion is
  stored with its payload armed to read absent twice, and the spool holds 30 repeats of a handled key and a repeat
  of the completion's delivery. The pass reads `(3, 31, Idle, 2, 2)` and the wait is `Completed`: the second round
  runs its pages on the lost list alone and its claim on the settled wait.
- `a_later_round_ends_the_pass_once_a_sixth_of_a_lease_term_has_passed`: a repeat and a new key, with the clock
  moved at the first read. Moved by `LEASE_TERM_MS / 6` the pass reads `(1, 1, Idle, 1, 1)` and the new key holds
  no event, and the next pass reads `(1, 1, Claimed, 1, 1)` and stores it; moved by 1 ms less the pass reads
  `(2, 2, Claimed, 2, 2)`.
- `a_later_round_s_claim_judges_a_kept_lease_by_the_round_s_reading`: a kept task waits 10 ms before its lease's
  expiry, the spool holds a repeat and the wait's completion, and the first read moves the clock by 20 ms. The pass
  reads `(2, 2, Claimed, 2, 2)` and the task is `Running`: the second round's claim drops it from the kept list
  and claims it from the claimable page, for a full term by the store's clock. Under entry 418 the pass reads
  `(2, 2, Claimed, 2, 1)`.
- `a_later_round_runs_no_walk_of_open_calls`: the clock stands 29 s past the walk's end, the spool holds 30
  repeats and a new key, and the second read moves the clock by 2 s. The pass reads `(2, 31, Claimed, 2, 2)` and
  reads the index of open waits twice, each round's due page; under entry 418 it reads it three times.
- `a_pass_over_an_empty_spool_reads_the_store_s_clock_in_its_first_round_alone`: an empty spool and no task
  claimable. The pass reads `(1, 0, Idle, 1, 1)` and the store's clock six times, at its top and in its first
  round; a later round that read the clock with every source closed would make it seven.

## What waits

Each of these waits for a ticket of its own: the walks behind tasks at the restart bound, which also take away the
cost of a later round's claim that reads on from its cursor; the due wait behind unread deliveries; the walk of
open calls beyond the first round, where a measured row shows an open call probed late; another part of the lease
term, where a row shows a sixth too short or too long; and the flag out of the chunk named under "The lost list as
a ground". The simulation rig steps no worker's seeking pass, so its seed set judges nothing of this form.
