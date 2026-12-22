# A due wait is timed out only behind every delivery that stood unread at its deadline
Area: Worker loop

This entry amends the due walk of `82-due-waits-resume-their-completion-search.md`, what a round's due page does under
`418-a-seeking-pass-claims-behind-each-chunk-of-its-take-in.md` and
`461-a-later-round-of-a-seeking-pass-runs-only-what-it-has-to-act.md`, and the methods of the port in
`6-the-intake-is-a-pull-port-with-a-position-and-an-acknowledge.md`. Under entries 418 and 461 the first rest of a pass
stored the timeout of each due wait whose completion was not stored. The wait's answer could stand in the intake at that
moment, appended ahead of the deadline, in a chunk that the pass had not read. An outside run of one worker under seeded
faults (491 seeds, 2,219 waits) read 59 such waits in 52 seeds, with no failed read in the pass.

A source's *take* is its latest chunk in a seeking pass (`take_chunks`) and its one call of `intake_into` in a take-in.
Every read of the due page stands behind a take of every source in the same pass. A source is *unread* where its take
ended `SourceUnreadable`, a failed read, or `TooLarge`: a refused arrival at the head, or a commit that the record store
answers with `CommitError::Invalid`. A wait's *due sight* is a point of `settle_due_page` at which the worker stored its
timeout before this entry.

## The port's method

`Intake` gains one required method with no default body, `last(source)`. Its contract is the decision panel's sentence:

"the position of the newest delivery appended for the source; for a source with no delivery, the position that a read of
it from `Position::START` answers; an acknowledgement does not lower it; absent a later append no read returns a position
above it; from any `after` at or beyond the acknowledged position and below the answer, repeated reads return the
deliveries in push order and reach it in finitely many reads."

The sentence names no stored cursor, and it does not require that every position between holds a delivery. A change of it
goes back to the panel. The method carries no rustdoc, and this entry is the place of its contract.

What judges each clause, in the suite `conformance` of `crates/tod-core/src/ports/intake.rs`:

| Clause | Assertion | A wrong adapter that fails there first |
|---|---|---|
| the newest delivery's position | behind five pushes at one source and one at a second, `last` equals the position that the reads of each source reach, asked behind the pushes and again behind those reads | one above the newest delivery; and the highest position that a read of the source has returned, which fails at the sample behind the pushes alone |
| the same, behind a later push | asked behind a sixth push and again behind the acknowledgement through it, `last` equals the position of the read that returns the sixth | one above the sixth while it is not acknowledged; one above the acknowledged position where that is higher |
| the same, beside another source | asked behind the last push and the last acknowledgement at the first source, `last` of the second equals the position that its read reached | the first source's acknowledged position where that is higher |
| a source with no delivery | ahead of any push, for each of two sources, and for the second again behind five pushes at the first, `last` equals the position of its read from the start | an empty source answered elsewhere; an empty source answered by the first source's newest delivery |
| an acknowledgement does not lower it | behind the acknowledgement of the third delivery, `last` is unchanged | an answer that falls to the acknowledged position |
| no read returns a position above it | in every read of the suite, the batch's position is at or below `last` | an answer that does not move behind the sixth push |
| repeated reads reach it | at the suite's own starts alone: the drains from the start and from behind the second delivery reach the position that `last` answers | none |

The case `suite_refuses_a_last_that_departs_from_one_clause` of `crates/tod-core/tests/conformance_controls.rs` runs the
nine wrong adapters. `InMemoryIntake` answers its newest push, `Position::START` for a source with none. Behind an
acknowledgement past every push, which no kernel call makes and the spool refuses, its read answers the acknowledged
position and `last` still answers the newest push. `IntakeSpool` answers by its own `last`. In the rig the wrapper takes the call beside its gate: it has no `Method` and no grant row,
the engine counts no such call, and a dead slot's call still reaches the adapter.

## The hold

A due wait's timeout is stored once each source that is not unread has reached the position that `last` answered for it at
the wait's first due sight at which that source was not unread. Where every source is unread it is stored as before. A
source whose take ended unread holds no wait at that sight, and it does not release a wait that another source holds. The
hold covers the deliveries that reads of the worker's own intake return.

1. *Reached.* The worker keeps in `reached`, for each source, the position that the outcome of its take reports. The
   kernel sets that position behind the chunk's commit and ahead of its acknowledgement, so a chunk that commits while its
   acknowledgement fails counts as reached. A take that reports no commit reads `Position::START`. An unread source has
   no entry.
2. *The note.* In `noted`, in memory alone, the worker keeps for each wait a last position of each source. It takes a
   source's position at the first due sight of the wait at which that source is not unread, so a source that was unread at
   the wait's first due sight joins the note at the first due sight behind a take that reads it. Each position is taken
   once: later appends and later answers do not move it. The note leaves when the wait's timeout is stored, and where the
   settlement answers that the wait is settled already.
3. *At a due sight* the timeout is stored where every source is unread or has reached its noted position. Else the wait
   stays `Open`, and the due walk goes on to the next row. The walk of open calls behind it reads the store's clock at each
   attempt of a cancel, and it cancels no wait that this reading finds at or past its deadline. Where the reading fails the
   wait stays `Open`.
4. *A failed call* adds nothing to a note. No timeout is stored at any due sight of a read of the due page whose call of
   `last` failed, also not for a wait whose note is reached. The hold behind a failed call lasts that one read of the due
   page: the answers are a local value and no field of the worker, and the next read with a due sight asks again.
5. *The calls.* A read of the due page that holds a due sight asks each source that is not unread once, behind the page's
   read, and it asks each of them where one call fails. A pass with no due sight makes the port calls it made before, in
   their order, with one exception: a walk that reaches the cancel of a parked call reads the store's clock once more for
   each attempt of that cancel that reaches the deadline's check. An attempt that ends ahead of that check reads no clock:
   where the wait is no longer the judged one, where the task is no longer parked, and where the second look finds an
   instance or a completion.
6. *The bound.* A note whose wait a completion settles is met at no later sight, so `NOTED_WAITS`, 4,096, bounds the
   notes. Where a new note would pass it the worker drops them all, and each dropped wait is noted anew at its next due
   sight.

## A failed `last` is told

A failed read of a source is told by its cursor: the kernel stores the failure there and answers `SourceUnreadable`. A
failed `last` takes that road through one function of `crates/tod-kernel/src/intake/mod.rs`, `last_position`. It stores a
failure with the store's time and the port's error by `store_failure`, with the cursor's version read behind the failed
call, and answers `SourceUnreadable`. The worker asks through that function alone. As behind a failed read, a cursor that
holds newer evidence keeps it. So `intake_health` reads the source `Unreadable`, the service's status word reads
`state=unreadable` with `last_failure_kind`, and its health document reads `state="unreadable"`, until a good check clears
the failure. The health file stays `healthy`, no fault is counted and the service serves on. One failure ends the service's
loop, as a failed read of the same kind does: an engine error or damage that closes the spool's handle, which the loop
reads as a fault of that store.

A refusal that already stands on the cursor keeps its reason, as behind a failed read: the failure then moves the time
alone.

## The limits

The figures are an outside seat's reads of its scratch form over its own patch of the walks at `e50ddda5`. They were not
read over the form of entry 472, and no case of this entry holds them.

**(a) A failed read.** A wait whose pass meets a failed read of the take-in is timed out as before, where no other source
holds it: 21 of the sweep's 2,219 waits, with one source. A source that never reads joins no note, so its wait is timed out
behind a take that ends unread. Where that timeout's commit fails, the source joins the note at the first due sight behind
a take that reads it, and the wait is held
from there (case N9).

**(b) A `last` that fails while the reads answer.** A wait never answered stays `Open` while every call fails, and an idle
pass then makes 20 record store calls for 16. The stored failure stands until the source's next good check, which a later
round of the same pass can make. Through the service's entry the status word named the failure in 60 of 60 reads with no
feed, and in 0, 1 and 3 of 60 under 2, 20 and 100 repeats a second. The health document named it in 151 of 151 samples,
and in 91, 5 and 2. Over the shipped spool the state cannot stand: `last` and the read share one connection.

**(c) A late timeout.** A seeking pass has its due sight behind its first chunk of 30. So with U deliveries unread at the
start of the first sight's pass the timeout is stored in pass ceil((U - 30) / 64) + 1, where the unread deliveries are
repeats, no pass ends in a claim and the due waits fit one page. A later round that stores an event has a due sight of its
own and can store it sooner. With more than one page of due waits a held wait is met again in the due walk's next lap, and
a due index that keeps gaining later rows need not wrap, as `82-due-waits-resume-their-completion-search.md` says, so there
a held wait has no bound where one visit settled it before. A source that joins a note late, behind an unread take or a
failed call of `last`, is noted at what `last` answers at that later sight, so the hold then also covers what was appended
there behind the deadline, and the timeout comes later than the first sight's backlog tells. Under this limit's conditions
the passes are then counted from the joining sight's pass, with that source's unread count there. Each source joins once
while the note stands: the clear of limit (e) and the new worker of limit (f) note the wait again at later positions. On
an idle service the pass that stores the timeout can wait for the idle period. Through the service's entry, the timeout
stood

- 5,000 ms behind the take that reached the position with 31, 40, 64 and 100 unread; at 64 that is 5,341 ms behind the
  deadline, where the default branch read 341;
- at once with 20, 30 and 65 unread;
- 98 ms behind it with 64 unread and an append 100 ms on.

Under a feed that never drains a test host read 1,593 ms behind the deadline with 1,479 unread, where the default branch
read 83.

**(d) A take that ends ahead of its commit.** Where a source's take ends ahead of its commit pass after pass, with an error
other than the two of an unread source, while the store's record reads answer, the noted position is never reached and the
wait's timeout is never stored. Before this entry it was stored. By the code these errors are a read or a blob put out of
contract, a blob read or put that fails, an id that does not mint, and the commit's error other than `Invalid`. On the
service a fault of a store's handle ends the loop at status 1 with the fault named, and each of these errors with no such
fault has no tell. The limit is read from the code, and no row of a run stands behind it. The kernel builds no chunk that a
store in contract answers with `Invalid`, so behind that error the timeout is stored as before where no other source holds
the wait (case N3). Two more states of a take read the same way as this limit:

- A failed read whose failure cannot be stored on the cursor ends with the storing's error, so its source is unread only
  where that error is `Invalid`.
- A source with no cursor row ends its take with `NotFound`. The service's start registers its source, so its loop meets
  none.

The service has a separate exit when record reads fail: eight consecutive steps that cannot read the store scope end
the loop with a named records fault, even when the store handle remains live. Those steps return before the worker takes
in a source, so they are outside limit (d).

An adapter out of contract gives the same outcome as limit (d). Where a source's `last` answers a position that its reads
never reach, each wait noted there stays `Open`, and the source reads healthy, since its reads answer. After a successful
`last`, a positive-limit read whose effective start is below that position must return a delivery. An empty batch whose
position is still below it violates the read contract. The worker does not check for that violation. Neither shipped
adapter returns such a batch.

**(e) The notes' bound.** The bound counts every note, those of waits that a completion has settled among them. With more
than 4,096 notes under a feed that outruns the take, each overflow notes every held wait anew at a later position, so a
wait's timeout has no bound in that schedule. One unit test of the worker's inbox module reads the bound and the clear
from `reached_note` alone, with the answers of `last` given. No case reads the bound through a pass, and none reads a note
that stays behind a stored timeout.

**(f) A worker built anew** between passes notes anew. The seat's sweep lost no wait there, where the default branch lost
612 of 1,841.

**(g) A parked tool call whose instance has ended.** The walk of open calls stands behind the due page in the same take. It
cancelled a parked call's wait where the call's instance had ended at its limit and `held` listed it no more, so it could
cancel a held wait with its answer unread. Now it leaves a wait at or past its deadline to the due walk (case N8). Each
attempt of the cancel reads the clock behind its search of the completions. The clock and the commit are separate port
calls, so a deadline that passes between them still finds the wait `Cancelled`. What the rule gives up: such a wait stays
`Open` for as long as the hold stands, so where its source's take ends ahead of its commit
pass after pass it is limit (d) for this wait as well, where the walk would have ended it `Cancelled`. A waking pass of the
task still cancels such a wait, with its answer unread. `cancel_parked` judges the deadline by the store's clock, and a
backend ends an instance by its own clock. Where the backend's clock reads later, the instance ends while the store still
reads ahead of the deadline, and a walk in that window cancels the wait with its answer unread, as
`288-a-stored-tool-call-whose-job-is-gone-is-served-again.md` has it for a lost instance. The control leg of case N8 holds
that end at 1 ms ahead of the deadline. A later ticket of the kernel's list changes what the walk does ahead of the
deadline, and it will move that leg by name.

**(h) A spool's successor.** Under the host's order of `IntakeSpool::replacement`, producers append to the successor from
step (3), and the kernel stays on the old spool until step (5). `last` answers for the old spool alone. A worker that meets
a due wait in that window times it out once its take has reached the old spool's noted position, while an answer appended
to the successor ahead of the deadline stands unread. A drain through `Kernel::intake` alone stores no timeout. Before
this entry the first rest stored that timeout too. No shipped host calls `replacement`. The state is read from the code.

**Workers with different source lists.** The due index covers all open waits in the record store. A worker's note covers
only its configured sources. If workers share a store, each worker that settles timeouts must see every source that can
carry a completion. `Worker::new` does not enforce that condition. With two workers configured for disjoint sources, the
first can hold a due wait behind 64 repeats, with its answer next. The second can time it out after an empty take on its
own source. The first worker then takes the answer, but the wait remains `TimedOut`.

## The landed sentences this entry makes false or narrows

Each entry named here keeps its bytes. Each sentence is quoted whole, by its entry and the line it begins on at this
ticket's base, with what holds now beside it. The list is what a search of `docs/decisions/` found.

**Of `418-a-seeking-pass-claims-behind-each-chunk-of-its-take-in.md`.**

- Line 65: "Between two rounds the rest and the claim write no cursor of a source, so a kept prefix still meets the
  cursor's version that its chunk wrote." Now a failed `last` in the rest writes its source's cursor between two rounds.
  A kept prefix then meets another version, and the next chunk drops it and dates its arrivals anew.
- Line 78: "*`Worker::take_in` keeps its order of calls for any number of sources:* for each source the loop `intake_into`
  to the page and then that source's pending page, then the due page and the walk." Now a due page with a due sight is
  followed by one call of `last` for each source that is not unread, ahead of the walk.
- Line 142, its second sentence: "A wait at or past its deadline whose completion stands in a later chunk of the pass, or
  in the backlog that a claiming pass leaves unread, times out at the earlier rest, where one take-in of every chunk
  stored the completion ahead of the due page and the wait ended `Completed`." Now that wait stays `Open` at the earlier
  rest, and the round or the pass that stores the completion ends it `Completed`.
- Line 145, its second sentence: "The case
  `a_due_wait_times_out_at_the_first_rest_ahead_of_its_completion_in_the_next_chunk` of
  `crates/tod-kernel/tests/acceptance_p5_loop.rs` holds the outcome: a wait due behind 30 repeats of a handled key and its
  completion reads `TimedOut` behind a pass of three reads and two rests that takes the completion in its second round."
  Now the case reads `Completed` behind the same three reads and two rests. It keeps its name.

**Of `461-a-later-round-of-a-seeking-pass-runs-only-what-it-has-to-act.md`.**

- Line 230: "Now a wait due at the first round still times out there where its completion stands behind unread deliveries:
  the case `a_due_wait_times_out_at_the_first_rest_ahead_of_its_completion_in_the_next_chunk` keeps its bytes and its
  verdict." Now that wait stays `Open` at the first round, and the case's one expectation reads `Completed`.
- Line 330: "Each of these waits for a ticket of its own: the walks behind tasks at the restart bound, which also take
  away the cost of a later round's claim that reads on from its cursor; the due wait behind unread deliveries; the walk of
  open calls beyond the first round, where a measured row shows an open call probed late; another part of the lease term,
  where a row shows a sixth too short or too long; and the flag out of the chunk named under "The lost list as a ground"."
  Now the due wait behind unread deliveries is this entry's, as entry 472 took the first of them.

**Of `472-a-seeking-worker-passes-by-the-tasks-it-knows-to-rest-at-the.md`**, line 522: "The due wait behind unread
deliveries, and a holder behind the loss of its lease, are each a ticket of its own." Now the first is this entry's.

**Of the entries of ticket 82.**

- `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md`, line 10: "Then the due walk reads one page of
  `DueIndex::OpenWaitDeadline` at the worker's page limit through `due_page` and settles each wait of it: with the
  completion its search finds, and with the timeout where the search finds none or the completion offer answers
  `NotFound`, `NotCorrelated` or `WrongTask`." Now the timeout there also needs the hold's third step, and a held wait of
  the page stays `Open`.
- `82-due-waits-resume-their-completion-search.md`, line 12, its second sentence: "A short page without a match permits a
  timeout; settlement still checks the wait in the store." Now it permits one once the takes have reached the wait's note.
- The same entry, line 13: "Source scan positions, the due position and the position within a long correlation search are
  local to the worker." Now what each source's take reached and the notes are local to the worker as well, and a
  replacement notes anew.
- The same entry, line 41: "An event that cannot complete the wait, one bound to another task or one of another
  compartment, has neither effect: the search goes on from the saved position while that event's read fails, and the wait
  times out where the search finds no completion." Now it times out there once the takes have reached its note.
- `82-the-pending-count-bounds-each-source-s-scan.md`, line 26: "A completion offer that establishes the event is absent,
  uncorrelated or belongs to another task still permits the timeout fallback." Now it permits it once the takes have reached
  the wait's note.
- `82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`, line 12: "In addition to the phase, lease, run ID,
  deadline and unknown-submit count, intake needs each distinct source's page key and remaining page budget (or a count
  still to retry), and retry state for known completions." Now `reached` and `noted` join the items that later entries
  added to that list. `reached` is set anew by each take, and a note survives passes.

**Of `276-a-held-run-s-pass-takes-in-at-a-bound-of-1-000-ms.md`.**

- Line 98: "The cursor's row moves by one version with a new last good check where nothing is new, and by one more for each
  chunk of arrivals that the take-in stores." Now a failed `last` beside a due wait moves it by one more.
- Line 100: "A completion or a due deadline of one of the running task's own waits is settled: the wait reads `Completed`
  or `TimedOut`, and the settlement sets the task's bit (#174)." Now a due deadline is settled at the take-in at which each
  source that is not unread has reached the wait's note.
- Line 213: "The due waits and the walk of open calls drain at one page a take-in too, and a completion search that
  resumes leaves the rest of the due page to a later take-in." Now a held wait of the page stays `Open`, and the due walk
  comes back to it in its next lap.

**Of `288-a-stored-tool-call-whose-job-is-gone-is-served-again.md`.**

- Line 40, a row of its table: "| the task holds no instance whose limit is the wait's deadline, the search finds no pending
  completion of the wait and, in the walk, the same take-in deferred no completion of it | the wait is cancelled; nothing is
  submitted |". Now the walk's cancel also needs a wait ahead of its deadline.
- Line 209, its second sentence: "Where no such instance stands it costs one search of the wait's stored pending events and,
  where the wait is cancelled, two point reads and one commit; a plan of the cancel that judges again costs one read of the
  instances and one search more." Now each attempt of the walk's cancel also reads the store's clock once, and a wait that
  this reading spares costs the two point reads as well.
- Line 126: "Eligibility is no promise of a visit ahead of the deadline: a take-in settles its due waits ahead of the walk,
  and the walk reads one page a take-in, so one worker can time such a call out inside that window before its walk reaches
  the call's page." Now a take-in leaves a held wait `Open` ahead of the walk, and the walk leaves it to a later due page.
- Line 292: "Under the store's pause no walk visits a call: a parked call waits for the first take-in behind the resume, and
  the due walk, which runs under the pause, times it out where its deadline comes first." Now it times the call out there
  once the takes have reached the wait's note.
- Line 299, its second sentence: "An instance that has ended at its limit and that `held` no longer lists is a lost instance
  to the rule: its call's wait is cancelled where a walk or a waking pass meets it ahead of the due walk's timeout, so a wait
  at or past its deadline ends `Cancelled` or `TimedOut` by which pass comes first." Now a walk leaves a wait at or past its
  deadline to the due walk, which ends it `Completed` or `TimedOut`. A waking pass still cancels it.

**Of `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`**, line 132: "The `source=` line keeps its
bytes: its `last_failure_kind` is the kernel's stored failure of a read, which a producer's failed append is not, and a
`source=` line that read `state=quiet` beside a failure kind would contradict the kernel's rule that a cursor with a
failure reads `unreadable`." Now that kind is also the one of a failed `last`.

**Of the entries of the port and of its rig.**

- `6-the-intake-is-a-pull-port-with-a-position-and-an-acknowledge.md`, line 4: "`Intake`, in
  `crates/tod-core/src/ports/intake.rs`, has `read(source, after, max)` and `ack(source, through)`." Now it has
  `last(source)` as well.
- The same entry, line 54: "It asserts three of the four rules of the port: reads after a position in order, an empty read
  that keeps the position, an acknowledged delivery that is not returned again, and, with the ways around them, the bound
  `max`, a read that consumes nothing, an earlier ack that moves nothing back, bounded reads after a position and below the
  acknowledgement that leave deliveries unread, and a second source whose deliveries and acknowledgement stay its own." Now
  it asserts four clauses of the sentence on `last` beside them.
- `6-six-ports-are-called-at-m0-and-thirteen-are-provisional.md`, line 15, a row of its table: "| `Intake` | `intake` |
  `read`, `ack` |". Now the row's methods are `read`, `ack` and `last`.
- `25-the-rig-interposes-at-the-six-called-ports.md`, line 5: "Every fallible port method of a live slot first asks the
  engine, through one trait, what happens, and the engine answers with a grant: the call proceeds, fails before its effect,
  applies and reports failure, or the slot crashes." Now every one but `Intake::last` does.
- The same entry, line 26: "The engine trait has four methods, all `&self` on a `Send + Sync` value: `before` returns the
  grant; `after` receives the status of the adapter's own result, `Done` for a commit that applied under an apply-and-fail
  grant, for each fallible call whose adapter returns, a dropped delivery included, and for no call stopped before the
  adapter, no adapter panic and no clock or entropy call; `start` marks a verb's start with the verb value and its lease
  where the verb takes one; `end` marks a verb's end with the verb, and for `intake_health` the answer and whether the probe
  is judged." Now `after` receives nothing for a call of `last` either.
- The same entry, line 48, its second sentence: "A dead slot's fallible call counts toward the bound of 64 and returns the
  port's unavailable error with no call on the engine or the adapter; the call that received the crash grant stands outside
  the count, and `Clock::now` and `Entropy::next_u128` neither fail nor count." Now a dead slot's call of `last` counts
  toward no bound and answers as the adapter does.
- `25-a-crash-is-fail-stop-at-the-port-layer.md`, line 4, its second sentence: "From then on each fallible port call of that
  slot returns the port's unavailable error with no call on the adapter or the engine, the verb returns, its result is
  discarded, and the slot ends." Now `last` is outside that rule. It changes nothing in the adapter, so a dead slot still
  has no effect on shared state.
- `194-the-oracle-judges-invariant-11-by-the-rule-fact-paths.md`, line 84: "A crash grant marks a slot dead and its wrappers
  answer each later call `Unavailable`, so a `dispatch` cut behind its mark returns and its end mark runs, as the scripted
  case of episode 1 shows; a dead slot's call past the bound of 64 panics past the end mark, and an attempt cut that way
  joins no set." Now a later call of `last` answers as the adapter does. A `dispatch` makes none.
- `28-what-counts-as-liveness-progress.md`, line 57: "The first failure closes admission to both fallible and infallible port
  adapters." Now a call of `last` still reaches its adapter behind the first failure.
- `407-a-repeat-of-a-delivery-puts-its-event-s-lost-payload-again.md`, line 112: "The rig's engine counts each fallible port
  call of a slot, and its blob wrapper passes the read of presence on as one `get`, so a pump of batch one pays 8 counted
  calls for a repeat where it paid 7, the 8 that the rig's bound charges an arrival." Now the engine counts each but
  `Intake::last`. No role of the rig steps a worker, so no slot calls it and each figure stands.

The rustdoc of the cursor's `last_failure` in the core speaks of a failed read. Entry 173 left it to #49, which corrects
that rustdoc against the code, and a failed `last` is one more thing for it.

## The cases

One landed case changes, and no other landed case of the workspace. Its one expectation, an exact equality, moves from
`((3, 31, PassKind::Idle, 2, 2), WaitState::TimedOut)` to the same counts with `WaitState::Completed`. It is
`a_due_wait_times_out_at_the_first_rest_ahead_of_its_completion_in_the_next_chunk`.

The new cases stand beside it in `claim_behind_each_chunk` of `crates/tod-kernel/tests/acceptance_p5_loop.rs`.

- N1, `a_sweep_under_faults_times_out_no_wait_whose_answer_came_ahead_of_its_deadline`: seeds 0 to 15 play one worker under
  80 fed passes and the unfed passes behind them. One fed pass in four arms a failed read, a failed acknowledgement or a
  failed read of the due page. A pass with no armed read fault stores no timeout of a wait whose answer was pushed ahead of
  its deadline, each arrival with a new key is handled and its task done, and each parked task is done. Over the port's
  commit it reads 37 waits lost. The sweep also counts, over its own seeds, the passes with no armed read fault that asked
  `last` and left such a wait `Open` past its deadline with its answer unread, and it fails where there is none.
- N2, `a_failed_last_holds_the_timeout_and_is_told_by_the_source_s_health`: two due waits stay `Open` behind one failed call,
  with the source `Unreadable` by the failure's kind and detail. The next pass asks once more, times both out and clears
  the failure. Where the cursor's version moves inside the failed call, the failure is stored all the same. A
  second leg has the answer behind 100 repeats: the failed call makes no note, and the next pass ends the wait `Completed`.
  A third has two sources and a wait whose note is reached: both calls fail in one read of the due page, both sources read
  `Unreadable`, and the wait stays `Open`. The next pass times it out ahead of 100 repeats pushed between the two, so the
  failed calls leave the note as it stood. A fourth has a second due sight in the later round of one
  pass, with and without a failed first call: `last` is asked twice, and that pass times the wait out. In a fifth the failed
  call stands between two chunks: the kept prefix is dropped, and its new key takes the later date.
- N3, `a_due_wait_beside_an_unread_source_times_out_with_no_call_of_last`: behind a failed read, behind a refused head
  arrival and behind a chunk's commit answered `Invalid`, each once at the wait's first due sight and once with the wait
  noted by the pass ahead.
- N4, `a_chunk_whose_acknowledgement_fails_counts_as_reached`: with the answer behind the chunk, `Open` and then `Completed`;
  with no answer, `TimedOut` in the pass whose one chunk commits. A chunk that loses its commit to eight conflicts leaves
  the wait `Open` and its answer unread, in a seeking pass and in a take-in, and the next one ends the wait `Completed`.
  A take-in that loses its commit behind one that reached the note leaves the wait `Open`, and the next stores the timeout.
- N5, `a_due_wait_times_out_once_the_take_reaches_the_position_of_its_first_due_sight`: beside 100 repeats pushed ahead of
  each pass, no call of `last` ahead of the deadline, then `Open`, `Open` and `TimedOut` with one call a pass. Two take-ins
  over 100 repeats read `Open` and `TimedOut`. A timeout whose commit fails keeps the note: behind 100 more repeats the next
  take-in stores it. A wait that falls due at a pass's second read is held there for its answer. A wait on the due walk's
  second page, behind 64 due waits, is held there too: `Open`, `Open`, `Completed` over three take-ins. So is a wait whose
  due sight finds an event that a peer binds to another task ahead of the settlement, which refuses it: `Open`, `Completed`.
- N6, `a_due_wait_is_held_for_the_one_source_of_two_that_holds_its_answer`: once for each order of the two sources, and each
  order once more with a failed read of the other source. In a last leg the other source has reached a position above
  the one noted at the answer's source: `Open`, then `Completed`, so each noted position is compared with its own source.
- N7, `a_later_round_settles_a_wait_by_the_answer_at_its_second_source`: a wait that is not due, whose answer the second
  source's chunk of a later round stores. It judges a ground of entry 461 and passes ahead of this change too.
- N8, `a_held_wait_of_a_gone_call_is_left_open_by_the_walk_of_open_calls`: a parked tool call's wait, due and held, its
  instance ended at its limit, the walk's period over, and the answer behind 64 repeats. The wait is `Open` behind the first
  pass, whose walk reads its page, and `Completed` by the answer behind the second, with the first pass at the deadline and
  1 ms past it. Ahead of the walk's clause it ends `Cancelled` in the first pass. A second leg starts the walk 1 ms ahead of
  the deadline: the clock passes the deadline behind the walk's first reading, or behind a conflict of the cancel's first
  commit, or fails at the cancel. Each reads `Open`, then `Completed`. Against a pass whose walk lists no row, the first pass
  of each leg reads the store's clock once more for each attempt of the cancel. A control leg leaves the clock 1 ms ahead
  of the deadline for the whole first pass: the wait reads `Cancelled`, so the fixture reaches the cancel.
- N9, `a_wait_first_due_beside_its_unread_source_is_held_once_that_source_reads`: one source whose read fails at the wait's
  first due sight, a timeout whose commit fails there, and the answer behind 100 repeats. The wait is `Open` behind that
  pass and behind the next, which reads 64, and then `Completed`. With a note that is taken once it reads `TimedOut` behind
  the second pass.
- N10, `a_wait_is_held_for_the_source_of_two_that_was_unread_at_its_first_due_sight`: once for each order of two sources, the
  answer behind 100 repeats at the one whose read fails at the first due sight, 40 repeats at the other. `Open`, `Open`,
  `Completed`. Two legs have no answer, and each source keeps the position it was noted at. In one, 100 repeats are pushed at
  the noted source ahead of the pass in which the late one joins: `Open`, `TimedOut`. In the other both sources are noted,
  one is unread for a pass while the other holds the wait, and 100 repeats are pushed at it ahead of its next read: `Open`,
  `Open`, `TimedOut`.

Two cases stand outside that file.

- `a_new_wait_at_4_096_notes_drops_every_note`, in the test module of `crates/tod-kernel/src/worker/inbox.rs`: a worker
  over the in-memory ports with one source that has reached nothing. `reached_note` is called with the answers of `last`
  given, so the case makes no store call. Each of 4,096 new waits adds one note, a noted wait sighted at 4,096 notes keeps
  them all, and a new wait there leaves its own note alone.
- `last_answers_as_the_adapter_and_reaches_no_engine_call`, in the test module of `crates/tod-sim/src/ports.rs`: the rig's
  wrapper answers `last` as its adapter does, and the engine has seen no call behind it.

## What waits

Each of these is outside this entry: a holder behind the loss of its lease; `last` through the rig's gate; two sources
under the hold as an outside row; a post that carries a correlation id and a wake of the loop for a held run; a finish that
names every pending goal event; and a hold across a spool's replacement. The rig steps no worker, so its seed set judges
nothing of the hold.

The bench measures `burst_intake`, `oldest_pending_age` and `recovery_throughput` run the kernel's verbs and build no worker,
so no line of the hold runs under them. Their readings are a control and bound no cost of the hold. That cost is, for each
read of the due page with a due sight, one call of `last` a source and one search of the completions for each held wait, one
more visit by the walk of open calls for a held call, and the later timeout of limit (c). No measure reads it on this form.
