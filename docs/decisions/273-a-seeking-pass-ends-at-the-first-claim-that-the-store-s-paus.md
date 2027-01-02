# A seeking pass ends at the first claim that the store's pause refuses
Area: Worker loop

Ticket 273, an addition under package 5 of the specification of the host's side (#72). It answers, for the seek,
#72's OQ2 on whether a pause stops a worker's claims: `215-claim-refuses-under-the-store-s-pause.md` has `claim`
refuse them, and this entry has the seek make at most one refused claim a pass where it made one page of them.

**The change.** A claim answered `Paused` ends the seeking pass `Idle`, as a claim answered `Unavailable` does, at
both places where the seek claims: the walk of the kept list (`claim_kept` of `crates/tod-kernel/src/worker/mod.rs`)
and the loop over the listed tasks of a page (`seek` of the same file). Each of the two arms that end the pass on
`Unavailable` now names `Paused` beside it.

| Where the seek claims | A claim answered `Paused`, before | Now |
|---|---|---|
| the walk of the kept list, ahead of the page | keeps the task and goes on to the next kept task, then to the page | keeps the task and ends the pass; the page is not read |
| the loop over the listed tasks of a page | goes on to the next listed task; a full page of such claims sets the claim cursor to the page's last pair | ends the pass |

**Why.** While the store's own scope row holds a pause time, `claim` answers `Paused` for every task, after one read
of that row. The seek moved past `Paused` as it moves past `LeaseHeld`, so under a pause it claimed every kept task
that stood `Pending` under this worker's live lease and every task of its page, each answered `Paused`. A full page
of such refusals moved the claim cursor forward, and behind a resume the tasks ahead of the cursor waited until the
seek had walked on to a short page.

**The cursor.** The seek takes its cursor out of the worker ahead of the walk of the kept list and of its page read,
as before. A pass whose claim answers `Paused` leaves none, as a pass whose claim answers `Unavailable` leaves none,
so no claim answered `Paused` moves a cursor forward. Each paused pass makes at most one claim: of the first kept task
that stands `Pending` under this worker's live lease, with no page read, or else of the first listed task of one page.
A paused pass reads no second page, since its first claim ends it ahead of the read-on of
`337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md`. Where a cursor stood when the pause began, the first
seeking pass under the pause drops it, and reads behind it where no kept task's claim ends the pass first; the later
seeking passes under the pause start at the first page. The first seeking pass behind the resume then claims a kept
task that stands `Pending`, or else reads the first page and claims the first task that `claim` grants, reading on
past full pages of `RestartBound` answers as that entry states. The take-in leaves the cursor as it stands, so a
worker that makes no seeking pass under the pause, as under the service of #216, whose step function calls the
take-in alone for a seeking worker, keeps its cursor across the pause, and its first seeking pass behind the resume
reads behind it. A claim that a pause committing inside it answers `Contended` is handled as any `Contended` answer:
where it is the last claim of a full page, the pass ends `Idle` with the cursor behind that page, and the next seeking
pass under the pause drops that cursor.

**The other answers.** A claim answered `Unavailable`, `LeaseHeld`, `RestartBound` or any other refusal is handled
as before: `Unavailable` ends the pass, the walk keeps the task and goes on behind every other refusal, and the loop
over a page moves on to the next listed task, with a full page whose every claim answered `RestartBound` read on.
A pause that commits inside a claim, between its read of the store's row and its commit, is #215's matter and
unchanged: the commit fails and the claim plans again, and each later attempt answers by the row it reads, `Paused`
where the pause still stands and the claim's other answers, a grant among them, where a resume committed first; a
call whose last attempt fails so answers `Contended`. The seek ends its pass on `Paused` and moves on behind
`Contended`, and the next claim it makes, in this pass or a later one, reads the store's row as it then stands.

**What a paused pass costs.** A seeking pass under a pause makes the reading of the store's clock at the top of the
pass and the take-in, both unchanged. Then it makes one read of each kept task's row that the walk reaches, up to the
first that stands `Pending` under this worker's live lease, and one refused claim there, which ends the pass with no
page read. A failed read of a kept task ends the pass before any claim or page read. Where the walk finishes without a claim, the pass goes on to one page read (a reading of the
store's clock and one `records_due` call) and, where the page lists a task, one refused claim of the first listed
task. A claim whose first read of the store's scope row finds the pause makes that one get and no other call; a claim
inside which the pause commits also makes the calls of each earlier attempt: its reads, the blob store's put of a
note's text where the attempt writes a note, and its failed commit. Before this change the pass made one refused
claim for each kept task that stood `Pending` under this worker's live lease and one for each listed task of its
page. These are counts of calls to the record store and the blob store and state no time.

**What a paused pass writes.** The claim that ends a pass on `Paused` commits nothing, and the pass holds no run
(P5-END of #72): the walk of the kept list and the page leave every row as the take-in left it. The take-in ahead of
the claim still runs and can write. It stores each source's arrivals, binds an event that completes a wait, and
settles the due waits, so a kept task whose wait it settles stands `Pending` at its next version ahead of the paused
claim. Under the pause `bind` leaves an event that carries no correlation id unbound and makes no task for it.

**The landed sentences this entry narrows.** Each landed entry keeps its bytes, and so does the specification's body.

- `82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md`: "Every other outcome ends the walk, so the next
  seeking pass starts at the first page and reaches a row repaired or newly listed before the cursor: a page shorter
  than the limit, an empty one among them, a grant, a failed read, a claim answered `Unavailable`, and a last row that
  no longer holds a `ClaimableFrom` time." A claim answered `Paused` joins these outcomes; the last of them
  `215-the-seek-s-cursor-is-the-page-s-own-last-pair.md` already replaces.
- `215-claim-refuses-under-the-store-s-pause.md`: "The worker's seek moves past each to its next task, as it moves past
  `LeaseHeld`, and ends a pass on `Unavailable` alone." The seek ends a pass on `Paused` too, and moves past
  `RestartBound` and `LeaseHeld` as before.

The landed entries restate these two sentences in the places below, and each restatement takes the same change: a
claim answered `Paused` ends the walk, or the pass, where a claim answered `Unavailable` does.

- `215-the-seek-s-cursor-is-the-page-s-own-last-pair.md`: "The walk ends on the entry's other outcomes: a page shorter
  than the limit, an empty one among them, a grant, a failed read and a claim answered `Unavailable`."
- `272-a-worker-claims-a-task-it-parked-in-the-pass-that-settles-it.md`, its table's second row, of the walk of the
  kept list: "on `Unavailable` the task stays and the pass ends `Idle`; on any other refusal the task stays and the
  walk goes on". Now: on `Unavailable` or `Paused` the task stays and the pass ends `Idle`; on any other refusal the
  task stays and the walk goes on. The same entry says it in other words five times, each of which takes the same
  change: "and a pass that a failed read or an `Unavailable` claim of the walk ends does the same", "under which a
  grant, a failed read and a claim answered `Unavailable` each end the walk of the cursor.", "A grant, a failed read
  or an `Unavailable` claim ends the walk early.", "an earlier entry's failed read or `Unavailable` claim ends the
  walk ahead of it" and "A pass that claims a kept task, or that a kept task's failed read or `Unavailable` claim
  ends, reads no page." Its limit 6, of a failed store, stands as it is.
- `337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md`: "The walk of the index follows the take-in, which ends
  no seeking pass whatever it answers, and the walk of kept tasks, whose grant, failed read or claim answered
  `Unavailable` ends the pass first." and "Inside a page, a grant ends the pass `Claimed` and drops the cursor, a
  claim answered `Unavailable` ends it `Idle` with the cursor dropped, and every other refusal moves on to the page's
  next task, so a later task of the page can still be granted." A claim answered `Paused` ends the pass as one
  answered `Unavailable` does, in the walk of kept tasks and inside a page. For the cause `Paused`, this entry ends
  that entry's sentence "A page read through with no grant ends the walk where it is short, with the cursor dropped,
  or where any of its claims answered other than `RestartBound`, with the cursor behind its last listed pair: the
  pass is `Idle`.": a page whose claim answers `Paused` is never read through, and the pass ends there with the
  cursor dropped.
- `337-the-sentences-that-a-stand-ending-by-time-ends-or-narrows.md`, its amendment of CL-16: "Inside a page every
  refusal but `Unavailable` moves on to the next task, so a later task of the page can still be granted". Now every
  refusal but `Unavailable` and `Paused`. Its next clause, "a page read through with no grant ends the walk where it
  is short, or full with any claim answered otherwise", takes the end that this entry gives the read-on's sentence
  above: a page whose claim answers `Paused` is never read through.
- The same entry, of EK-20: "narrow to full pages on which some claim answered other than `RestartBound`". A full
  page on which a claim answers `Paused` ends the pass at that claim with no cursor, as one on which a claim answers
  `Unavailable` does, so EK-20's F counts no such page.
- `337-the-cases-of-a-stand-that-ends-by-time.md`, of case 20: "A full page under the store's pause, one whose first
  listed task's claim answers `Contended` at each of its eight commits, and one whose last listed task is cancelled
  inside the pass and answers `IllegalTransition` each end the walk the same way: the pass is `Idle` with one page
  read, the eligible task stays `Pending`, and the next pass reads one page behind the kept cursor and claims it."
  The full page under the pause now ends the pass at its first claim, with one page read and the eligible task
  `Pending`, and leaves no cursor: the next pass, behind the resume, reads two pages from the first, the 64 tasks at
  the bound and then the eligible task, and claims it. The `Contended` and `IllegalTransition` pages read as before.
  The case's leg for `Paused` asserts the two page reads, and the lead's ruling on this ticket's request
  `273-case-20-paused-leg` ordered that edit.

**The limits that stay.**

1. Behind a resume the walk starts at the first page where a seeking pass ran under the pause, since that pass
   dropped the cursor. Where a cursor stood when the pause began, the walk reads the pages ahead of it again, and the
   tasks behind it are reached one pass later for each full page of refused claims ahead of them on which a claim
   answered other than `RestartBound`; full pages of `RestartBound` answers alone cost what the read-on's entry
   states. A worker that made no seeking pass under the pause keeps its cursor, as the cursor paragraph states. A
   form that puts the cursor back at its earlier value on `Paused` saves that replay of the pages ahead of the old
   cursor, with the passes counted above, and is not taken: the ticket weighed one that moves the seek's claims into
   one function, about 30 changed lines more in its trial, and one that puts the cursor back at two places, about 10
   more by an estimate.
2. Under a pause each seeking pass still runs the take-in, reads the rows of the kept tasks that its walk reaches,
   reads one page if the kept walk finishes without ending the pass, and makes at most one claim. A host that should make no
   seeking pass under a pause decides that in its own step function, as the
   service of #216 does: its step function reads the pause first and, for a seeking worker, calls the take-in alone
   (`216-the-service-s-entry-is-library-code-of-the-package-tod.md`).
3. A run that the worker holds when the pause begins goes on: this change touches no line of a running or waking
   pass, the second half of #72's OQ2.
4. A listed task whose stored lease this worker holds live, behind a grant whose commit applied and whose answer was
   `Unavailable`, is claimed again as before. No record store of this repository reaches that state: on the in-memory
   store an applied commit is visible to the next read whatever its answer was, so the next page does not list the
   task, and the SQLite store's handle refuses every later commit behind a failed write
   (`37-a-failed-writer-is-quarantined.md`).

**The case.** `seeking_pass_ends_at_the_first_paused_claim` of `crates/tod-kernel/tests/acceptance_p5_loop.rs` draws
its page (4 to 8) and its clock step (50 to 500 ms) from `TOD_SEED` ahead of its first write, prints nothing, and
moves the store's clock by its step ahead of each pass. It sets and lifts the store's pause by writing the store's own
scope row with the store's time as its pause time and with none, over the row that `store_scope_row` reads, as the
operator's `pause` and `resume` store the row. It counts a claim as one read of the store's scope row through the
worker's store handle, since a claim refused under the pause makes that one get. It checks the total reads during the pass.
The listed-task case runs both before and after an unpaused take-in completes the walk of parked calls. The fresh worker
reads the row twice, once for the due walk and once for the claim; the worker whose walk has completed reads it once.
In leg (a) one task more than a page is pending and the worker holds no cursor: under
the pause one pass is `Idle`, makes one claim, reads one page, and leaves every listed task's row and version as they
stood; behind the resume the next pass answers `Claimed`, and the first task that the work queue listed is `Running`.
In leg (b) a kept task stands `Pending` under the worker's live lease beside a second claimable task: under the pause
one pass is `Idle`, makes one claim, reads no page, and leaves both rows as they stood; behind the resume the next
pass answers `Claimed` with no page read, the kept task is `Running` and the second task stays `Pending`. In leg (c)
two kept tasks stand `Pending` under the worker's live leases: under the pause one pass is `Idle`, makes one claim,
reads no page, and leaves both rows as they stood. After resume it claims and finishes both tasks in park order without
reading a claimable page. On the seek before this change leg (a) reads one claim for each
task of the page, leg (b) two claims, one of the kept task and one of the page's task, and leg (c) two claims, one of
each kept task. What this case does not observe: a cursor that stood when the pause began, whose drop limit 1 states; a pause
that commits inside a pass's claim, which #215's cases hold for `claim`; a held run under a pause, which the
service's case `a_run_held_when_the_pause_lands_ends_by_its_own_finishing_step` of `crates/tod/tests/serve.rs` holds
for a pause stored behind the step that answers `Claimed`, ahead of the run's start; and the state of limit 4.
