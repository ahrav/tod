# A seeking pass claims behind each chunk of its take-in
Area: Worker loop

A seeking pass of the worker, `Worker::pass` in the phase `Seeking`, takes its deliveries in rounds. It keeps
its first act, `stop`, and its one reading of the store's clock, and then runs rounds of four steps:

1. *The chunks.* For each source that is still open, in the worker's order, the pass takes one chunk of at most
   the lesser of `COMMIT_BOUND`, 30, and what the source's page of 64 still leaves in this pass. A chunk
   consumed what it added to the pass's outcome, stored events and repeats, whether it then answered `Ok` or an
   error; a chunk whose commit landed and whose acknowledgement failed consumed its deliveries. A source closes
   where its chunk consumed no delivery, where its chunk answered an error, and where its deliveries of this
   pass reach the page.
2. *The rest.* In the first round, and in every later round in which a chunk consumed a delivery, the pass runs
   the rest of the take-in once: for each source the pending summary where the scan holds no counted remainder
   and one page of pending events with `take_event` for each, then the page of due waits and the walk of open
   calls, with the worker's cursors as they stand.
3. *The claim.* Behind the rest the pass tries the claim as the base holds it: the walk of the kept tasks, then
   up to `SEEK_PAGES`, four, pages of the claimable index, with `Kernel::claim` for each listed task until one
   is granted. A grant ends the pass as `Claimed`. A claim that answers `Unavailable` or `Paused`, a failed page
   read and an end by the kept walk end the pass as they did before.
4. *The next round.* With no end in step 3 the pass goes to step 1. A later round in which no chunk consumed a
   delivery ends the pass as `Idle` with no rest and no claim; so does a round behind which no source is open,
   since its chunks are those of no source.

So a pass takes at most one chunk of each source ahead of each claim it tries, where before it took every chunk
that had arrived, up to 64 deliveries a source, ahead of one claim. Before, a claim waited until a chunk found
nothing or 64 deliveries of a source were taken: three chunks (30, 30 and 4) from a backlog of 64 or more, and
more short chunks beside a feed whose every chunk found what arrived during the one before it, so a task's time
was mostly take-in.

## What stays

A pass over an empty spool runs one chunk that finds nothing, the rest and the claim, as before. A pass with
nothing claimable takes up to 64 deliveries a source, as before. A chunk's error ends that source's taking for
the pass; the rest and the claim still run behind it in the first round, as they did behind a failed take-in,
and in a later round where the chunk consumed a delivery ahead of its error. Each chunk makes the port calls it
made before.

## What a round adds

Where the pass claims nothing, a round adds one rest and one claim for each further chunk that consumed a
delivery. On an otherwise empty store a pass over 64 repeats makes three rests and three claims where it made
one of each before: 14 calls of the record store more by reading, seven for each further round as the code
counts them (the pending summary, the page of pending events, the store's clock and the due page of the rest,
the store's clock of the walk, and the store's clock and the claimable page of the claim). Each claim starts at
the worker's claim cursor and reads up to `SEEK_PAGES` pages, and each walk of the kept tasks reads each kept
row, so both now run once a round. A source that answers short reads gives one round a read, so a pass runs at
most 64 rounds a source.

A pass that claims behind a short chunk no longer makes the chunk that finds nothing. Before, every pass that met
fewer deliveries than its page made it: a read, a commit of the cursor and an acknowledgement.

With several sources a round takes one chunk of each open source, then each source's pending page, then the due
page and the walk. The service holds one source.

## What the rounds carry

*The chunk's state.* One `Chunk` of `intake/mod.rs` lived through the loop of `intake_into`, so a dated prefix
that a short read left ahead of a refused arrival reached the next chunk (the rule R7 of
`173-a-refused-arrival-is-a-stored-failure-and-its-prefix-is-take.md`). `Chunk`, its prefix and `intake_chunk`
stay private to the module. The module gains one crate-visible item, `Taking`, that owns one source's `Chunk`
and its count still to take, and takes one chunk a call of `Taking::take`, which answers whether the source stays
open. `intake_into` is a loop over it, so `Kernel::intake` and `Worker::take_in` take what they took by the same
port calls, and `take_chunk`, `intake_chunk` and `witness` keep their bytes. A seeking pass holds one `Taking` a
source for the whole pass. Between two rounds the rest and the claim write no cursor of a source, so a kept prefix
still meets the cursor's version that its chunk wrote.

*The lost list.* A seeking pass keeps one `TakeIn` across its rounds. The rest of the take-in ends by copying the
list into the worker (`self.lost.clone_from(&done.lost)`), so behind a pass the worker's list holds the keys of
every round, each once, and `Worker::take_lost` answers that list. An event whose payload is lost stays pending,
so each rest of a pass meets it again, and `lose` keeps its key once. A rest can also name a key that no later
rest of the pass names (the walk of open calls rests behind its short page, and a payload that reads absent at
one rest can answer at the next), so the ticket's sentence that a case of the list needs a key of a single round
and has none is amended by the lead's ruling of 21 December: the case
`the_lost_list_behind_a_pass_of_two_rests_holds_each_round_s_keys_once` holds one such key beside a key that both
rests name, and it fails where a pass keeps one `TakeIn` a round.

*`Worker::take_in` keeps its order of calls for any number of sources:* for each source the loop `intake_into`
to the page and then that source's pending page, then the due page and the walk. A round's rest is the same
pending page for each source and the same due page and walk, so both run through one function of
`worker/inbox.rs`, `take`, whose argument says whether each source's loop `intake_into` runs ahead of its pending
page. The service's paused step calls `take_in` and makes no claim, so a paused service takes up to 64 deliveries
a step as before.

## The sentences this entry changes

Each landed entry keeps its bytes. Each sentence below holds for one round of a seeking pass, but for the figures
of entry 220, which the moved case below changes:

- Of `272-a-worker-claims-a-task-it-parked-in-the-pass-that-settles-it.md`: "A seeking pass runs the take-in as
  before, takes its claim cursor out of the worker, walks the kept list in its order, and then reads the work
  queue's page as before."; "so one seeking pass reads at most one page of kept rows"; and "each seeking pass
  makes one point read of the task's row for each entry its walk reaches". A round runs the rest of the take-in
  behind its chunks, takes the claim cursor out of the worker, walks the kept list and reads the page, so a pass
  of several rounds reads one page of kept rows and makes one point read of a kept task's row for each entry its
  walk reaches in each round.
- Of `273-a-seeking-pass-ends-at-the-first-claim-that-the-store-s-paus.md`: "A seeking pass under a pause makes
  the reading of the store's clock at the top of the pass and the take-in, both unchanged."; "Where the walk
  finishes without a claim, the pass goes on to one page read"; and "reads one page if the kept walk finishes
  without ending the pass, and makes at most one claim". A pass that meets a pause at its claim has taken one
  chunk of each source still open and one rest in each round up to that claim, so a pause met in the first round
  follows one chunk of each source and one rest. A paused pass whose pages list no task reads one page in each
  round that reaches its claim, and it still makes at most one claim, since a refused claim ends the pass.
- Of `337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md`: "up to `SEEK_PAGES`, four, pages in one
  pass", which reads as four pages a round; and "The walk of the index follows the take-in, which ends no seeking
  pass whatever it answers": a later round whose chunks consume nothing ends the pass ahead of its rest and its
  claim. Its count of idle passes behind k full pages of resting tasks holds for a pass of one round; each further
  round's claim reads on from the kept cursor by up to four more pages.
- Of `384-what-the-mutation-runs-of-ticket-384-added.md`, which reads the test of `contains` in `lose` as
  equivalent "since one take-in meets no key twice": one take-in still meets no key twice, but a pass of several
  rests meets a pending event whose payload is lost at each of them, and `lose` keeps its key once.
- Of `384-an-event-s-payload-is-read-in-full-before-the-event-moves-to.md`: "The worker keeps the `lost` of its
  last take-in" and "Each take-in replaces the list." `Worker::take_in` still replaces the list; behind a seeking
  pass the worker keeps the list of the pass's rounds, each key once, as "The lost list" above states.
- Of `337-the-limits-of-a-stand-that-ends-by-time.md`: "The take-in binds a new event one page of a source's
  pending events a pass", "one take-in a pass" and "each claim behind four or more full pages waits one idle pass
  for each four full pages", which read as one page and one rest a round and hold for a pass of one round.
- Of `306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md`: "whose `seek` runs `take_in` and then
  `claim`" and "That step's `seek` runs `take_in` and then `claim`", which read as one or more rounds of chunks,
  the rest and the claim; a grant still ends the seek of the step.
- Of `220-what-each-load-s-figures-claim.md`: "The take-in of step 13 is the last that moves the cursor" and
  "holds 77 of them, with 26 runs started and 26 tasks `Running`; a bound of 63 or of 65 gives 76 or 78". Under
  this order the take-in of step 28 is the last that moves the cursor, and the case holds 92 steps, with 31 runs
  started and 30 tasks `Running` (the table below); a bound of 63 or of 65 gives 91 or 93.

The entries `216-the-limits-of-the-service-and-its-loop.md` and
`219-the-loop-takes-no-idle-wait-behind-a-page-of-repeats.md` say that a seeking pass takes in at most one page
of 64 deliveries a source, which stays true.

## The cost

With a peer that takes seconds a run, a backlog stands unread in the spool. An independent measurement read it
through the service's listener with a peer that takes 2 s a run, 24 posts a second and one new key in 24, for
240 s, on one host with one run for each order, and read at the feed's end: 2,093 deliveries stood unread in the
spool where the default branch's order left none (the table of
`417-the-health-document-counts-the-spool-s-unread-deliveries.md`). Neither the pending count nor the oldest
pending age counts a delivery there, so a monitor that reads the oldest pending age can see such a backlog late or
not at all. The health document's `unread`, which entry 417 adds, shows that count. Derived from the code and not
measured: while each pass finds a task claimable behind its first chunk, a pass takes at most 30 deliveries of a
source, so a source that receives more than 30 deliveries during each run grows its unread backlog.

Each round's due page judges a wait against what the pass has stored by that round's rest. A wait at or past its
deadline whose completion stands in a later chunk of the pass, or in the backlog that a claiming pass leaves
unread, times out at the earlier rest, where one take-in of every chunk stored the completion ahead of the due
page and the wait ended `Completed`. A completion stored ahead of the due page still settles its wait. The case
`a_due_wait_times_out_at_the_first_rest_ahead_of_its_completion_in_the_next_chunk` of
`crates/tod-kernel/tests/acceptance_p5_loop.rs` holds the outcome: a wait due behind 30 repeats of a handled key
and its completion reads `TimedOut` behind a pass of three reads and two rests that takes the completion in its
second round. Laid over the base, the same case reads the wait `Completed` behind one rest.

## The landed case that moves

`ld_5_concurrent_ends_300_runs::runs_that_end_at_their_deadline_over_a_drained_intake_read_stalled_at_the_bound`
of `crates/tod/tests/load.rs` drives 300 arrivals with a runner that moves the store's clock by a run's deadline
at each start, so no run finishes and the load ends as stalled 64 steps behind the last step that moved the
cursor. A run is three steps: a seek that claims, a start, and an end at the deadline. Its three expectations
move, each an exact equality:

| Expectation | Old | New | Reason |
|---|---|---|---|
| the steps, `moved + 64` | `moved = 3 * (ARRIVALS.div_ceil(PAGE) - 1) + 1`, 13 + 64 = 77 | `moved = 3 * (ARRIVALS.div_ceil(COMMIT_BOUND) - 1) + 1`, 28 + 64 = 92 | each seek finds a task claimable behind its first chunk, so it takes 30 where it took 64, and the cursor moves at the seeks of steps 1, 4, .., 28 |
| the starts, `(steps + 1) / 3` | 26 | 31 | the expression stands |
| the `Running` tasks | `steps.div_ceil(3)`, 26 | `COMMIT_BOUND`, 30 | the first seek binds the 30 tasks of its chunk where it bound 64. Claims 1 to 30 take them, and the 31st claim, at step 91, grants the first of them again: its lease ended 30 s behind its grant, each start moves the clock by 600 s, and its claimable time stands ahead of the tasks that later seeks bound |

On the old expectations the case failed first at the steps, which counted 92 where it expected 77. With the
first moved it failed at the third, 30 `Running` tasks where `steps.div_ceil(3)` gave 31; the second held at 31.

## What was weighed and left

A take-in of one chunk only where a task is claimable at the pass's start, which needs a read of the claimable
index ahead of the first chunk. The same independent measurement built it: a new key waited 114 to 115 ms at the
99th hundredth where this order reads 16 to 17 ms, and it turned 14 landed cases. A rest and a claim behind each
chunk keep one rule for every pass.

A smaller page for `intake_into`, which would also lower what a paused step takes. The page stays 64 and the
chunk 30, the figures that the order was measured with.

`Chunk` and `intake_chunk` made crate-visible, which would let the worker build a chunk's state of its own. The
state stays in `intake/mod.rs` behind `Taking`.

What a seeking pass does with pending events that are already bound, a page of up to 64 and two row reads for
each at every rest, now runs once a round. It waits for a counted row of its own.

## The measured rows

No row is a case. An independent measurement read the order through the service's listener on one host and one
volume, in a release build, one run a row, beside a default branch without #364, with the record store's kept
pending count beside this order, each form a scratch build that no branch holds:

| Feed | The default branch's order | A claim behind each chunk |
|---|---|---|
| 600 posts a second, one new key in 8 (75 new keys a second) | behind: 9.4 tasks ended a second over 120 s | level for 1,740 s, to the end of a root's range: 1,044,000 posts, each answered 202; 130,500 keys, each one event bound to one done task; 4,499 to 4,501 tasks ended in each of minutes 2 to 29; an oldest pending age of 898 ms at most |
| the same feed, the wait of a new key at the 99th hundredth | | 16 to 17 ms over three rounds |
| 40 new keys a second with bodies of 1 MiB | 1 task a second, steps of up to 2.6 s: a pass takes in 64 MiB ahead of one claim | not read |
| 40 new keys a second with bodies of 64 kB and 5 ms added to each sync of the volume | 0.9 tasks a second, a claiming step of 1.11 s, `pending` rising by 39 a second | not read |

A large body and a slow sync are two causes of one effect: the take-in of everything that arrived becomes a loop
that finishes nothing. The slow sync's seam slows the volume's syncs inside the service's process and stands in
no commit.

No row reads this ticket's base, which holds #364, so no row gives a gain of this change over its base. The
waits at the 99th hundredth are the independent measurement's figures as the ticket gives them.

The builder read the first row again on the pre-review implementation. In that build `take_chunks` also counted
stored events and `take` selected its mode with a boolean. The reviewed worker drops that count and selects its
mode with `Ahead`. The figures below describe the measured build. It ran with the measurement's file
`crates/tod/tests/operator_pace.rs` laid over the branch in a scratch tree and committed nowhere, in a release
build, alone on its host, with no `TOD_FORM_*` switch set and without the ticket that keeps the record store's
pending count, which the base does not hold: `TOD_PACE_RATE=600 TOD_PACE_EACH=8 TOD_PACE_SECONDS=1740
TOD_PACE_DRAIN_S=60 TOD_PACE_STATUS_MS=10000 TOD_PACE_STATUS_LIMIT_S=60 cargo test --release --locked -p tod
--test operator_pace -- --nocapture --test-threads=1 --exact
a_feed_by_the_clock_reads_level_or_behind_and_the_service_comes_level_once_it_stops`. It read level for 1,740 s:
1,044,000 posts taken with no refusal; 130,500 keys, 130,500 events, 130,500 tasks and 130,500 done, none granted
twice; 4,499 to 4,501 tasks ended in each of minutes 2 to 29; a pending count of 65 at most and an oldest
pending age of 841 ms at most, both in minute 1; an unread count of 4 at most; level 25 ms behind the feed's
end. A first run of the same row, in whose minute 9 the builder's editor started a lint build on the host,
also read level, with a pending count of 1,607 and an oldest pending age of 18,755 ms at most in minute 10.
The measurement's file reads `behind` where the pending count at the feed's end stands more than 64 above its
count at the feed's midpoint, where its estimate of unread deliveries at the end stands more than 256 above the
midpoint's, or where a health document of the feed reads an oldest pending age of 35 s or more, and `level`
otherwise.
