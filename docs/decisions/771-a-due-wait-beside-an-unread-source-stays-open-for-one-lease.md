# A due wait beside an unread source stays open for one lease term
Area: Worker loop

This entry amends `480-a-due-wait-is-timed-out-only-behind-every-delivery-that-stoo.md` and uses its words. A source is
*unread* in a pass where its take ended as a failed read, a refused head or an invalid commit. Under entry 480 such a source
held no wait, so one failed read could store the timeout of a wait whose answer was pushed ahead of the deadline.

1. *The bar.* `settle_due_page` in `crates/tod-kernel/src/worker/inbox.rs` stores no timeout of a due wait where a source of
   the worker is unread in the pass and the time is less than `LEASE_TERM_MS`, 30,000 ms, past the wait's deadline. The time
   is the one reading of the store's clock that listed the page, so the bar makes no port call. A wait that it keeps open can be
   searched again at a later due page, with calls of `last`, and the walk of open calls can make its landed calls for it. Where
   that end passes the last millisecond of a `Timestamp`, the end is that millisecond. The rule is the same for each of the
   three kinds, at a first due sight and for a noted wait. Each attempt of a timeout beside an unread source compares the
   deadline that the page listed with the one that it loads and, where the two differ, leaves the wait for a fresh due sight.
   No verb of the kernel moves a deadline; a direct write to the store can.
2. *Why it ends.* A source that stays unread may not hold a task for ever. From the end on, entry 480 decides alone.
3. *What stays.* A stored completion settles its wait, the walk goes on to the next row, and the sources that were read are
   noted as before, so a later append at one of them lengthens no hold. Where no source was read the wait gets no note. A pass
   that read every source, the notes' bound, a failed `last`, the walk of open calls and the waking pass keep their rules. The
   last two ask for every source already (entries 492 and 501), and the due walk that each names behind a source that does not
   read now waits for the end.

## The sentences of entry 480 that end

Beside an unread source each of these now holds only from the end of the bar on. From there a due sight of the wait permits the
timeout, behind the note, the search and the settlement as before, and a later page can put that sight off.

- Limit (a): "A wait whose pass meets a failed read of the take-in is timed out as before, where no other source holds it: 21
  of the sweep's 2,219 waits, with one source. A source that never reads joins no note, so its wait is timed out behind a take
  that ends unread."
- The rule: "A due wait's timeout is stored once each source that is not unread has reached the position that `last` answered
  for it at the wait's first due sight at which that source was not unread. Where every source is unread it is stored as
  before. A source whose take ended unread holds no wait at that sight, and it does not release a wait that another source
  holds." Its last half stands. And: "3. *At a due sight* the timeout is stored where every source is unread or has reached its
  noted position."
- Limit (d): "The kernel builds no chunk that a store in contract answers with `Invalid`, so behind that error the timeout is
  stored as before where no other source holds the wait (case N3)." In limits (c) and (h): "the timeout is stored in pass
  ceil((U - 30) / 64) + 1" and "times it out once its take has reached the old spool's noted position".
- In its lines on entries 82, 276 and 288: "Now it permits one once the takes have reached the wait's note." "Now it times out
  there once the takes have reached its note." "Now it permits it once the takes have reached the wait's note." "Now a due
  deadline is settled at the take-in at which each source that is not unread has reached the wait's note." "Now it times the
  call out there once the takes have reached the wait's note."
- The cases: N9 begins at the end of the bar, and N1 counts the waits lost in a pass with an armed read fault as well.

## The limits

- Ahead of the end a failed read by itself loses no answer. A wait whose saved search has passed the place of the answer can
  still miss it, as `82-due-waits-resume-their-completion-search.md` has it: "A concurrent arrival inserted behind the saved
  correlation key can be missed by that walk."
- One failed read can still lose an answer where a due page at that end or later comes ahead of the source's next good take: at
  a first due sight there, as behind a long stop, or where a noted wait's backlog outlasts the term (a run: 2,500 repeats).
- The end permits a timeout and schedules none. A refused head stays unread until an operator replaces it.

Four limits stay as they were. Lines are those of this ticket's base, under `crates/tod-kernel/src/`.

- *A take that ends `Unavailable` at each pass,* limit (d) of entry 480. Its source counts as read, so the end of the bar does
  not reach it. Its first run: with each blob put failing and one new delivery, a wait was `Open` an hour past its deadline.
- *The lap.* A held wait is met again when the list of due waits comes round. 64 new due waits at each take, one page, can
  put that off for as long as they last.
- *The notes.* One note past 4,096 drops them all, and under a feed that outruns the take a wait then has no bound.
- *An answer between the last look and the commit of a cancel.* The cancel wins over an answer that is only appended or stored
  `Pending` there: it names the versions of the task and the wait and no event (`tools/mod.rs:344` and `:345`, in a waking pass
  `:196` and `:198`). The run is told `Cancelled` (`context/mod.rs:201`), and a later take marks the answer `Handled`
  (`tasks/mod.rs:689`). An answer that settles the wait there wins: the wait's version has moved, so the cancel's commit is
  refused at the same lines, and the run is told `Completed` (`context/mod.rs:199`).
