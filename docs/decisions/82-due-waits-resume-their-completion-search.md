# Due waits resume their completion search
Area: Worker loop

This replaces the rule for failed completion offers in
`82-the-pending-count-bounds-each-source-s-scan.md` and the completion retry state described in
`82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`. Keeping a list of failed offers and
draining it before the next source page lets one unreadable wait block unrelated bindings and retirements.

Each take-in continues the source scans and withholds the timeout from a wait that an event whose binding or
settlement failed transiently on that pass could complete. Due processing walks open waits in deadline and key order.
When a full correlation page contains no eligible completion, the worker saves its position rather than
treating that page as proof that the wait timed out. A later pass resumes the search. A short page without
a match permits a timeout; settlement still checks the wait in the store. Source scan positions, the due
position and the position within a long correlation search are local to the worker. A replacement starts
from the durable rows and can find the pending completion without its predecessor's memory.

The public `next_work` continues to offer candidates from its first page. The worker uses the same store
indexes and eligibility rules, but may need additional passes to rule out a completion. This distinction
lets source processing continue during a settlement failure and keeps each pass's reads bounded.

These reads do not share a snapshot. A concurrent arrival inserted behind the saved correlation key can be
missed by that walk. A correlation index that keeps adding later unmatched rows can delay that wait and
later due waits; a due index that keeps adding later rows need not wrap. With a finite index, a worker that
continues to receive passes reaches its end. A failed correlation read or settlement releases the due slot.

A saved correlation position stands only while no take-in observes a completion for its wait at or before it (finding C4
of the third review round on pull request 151). The deferrals live for one call and the saved position lives across
calls, so a due walk that failed ahead of the deferred wait's row left a position past the observed completion, and the
next walk timed the wait out. A take-in drops the position before the due walk reads the clock or the due page, where an
event that it deferred could complete the position's wait and sorts at or before the position. That walk passes the wait
with no search and no settlement, and the next search for the wait starts at the first correlation page.

A deferral is kept by event (finding C2 of the fifth review round on pull request 151, whose decline the decision panel
did not confirm). It replaces the rule of finding C4 of the fourth round, under which a deferral named a correlation id
and no event. The take-in keeps each event whose binding or settlement failed with `Contended` or `Unavailable` on that
pass, as the source page showed it. Such an event counts for a wait where it carries the wait's correlation id and
`completes` of `crates/tod-kernel/src/tasks/mod.rs` accepts it: it stands in the wait's compartment and is unbound or
bound to the wait's task. The worker keeps the wait's row beside the saved position, so the take-in judges this before
the due walk reads. An event that counts for a wait has two effects on that pass. It drops the wait's saved position
where it sorts at or before the position, as the paragraph above says. It withholds the wait's timeout, where the search
finds no completion and where the offer of a found one is refused `NotFound`, `NotCorrelated` or `WrongTask`. An event
that cannot complete the wait, one bound to another task or one of another compartment, has neither effect: the search
goes on from the saved position while that event's read fails, and the wait times out where the search finds no
completion.

The due walk offers the completion its search finds, with one exception: an event that the same take-in deferred. The
walk makes no offer of that event on that pass, gives the wait no timeout and moves on; a later take-in searches again.
A deferral marks a failed stand-alone bind and a failed settlement alike. An event whose settlement failed had its
offer on its source page. An unbound event whose stand-alone bind failed had none: its source page offers a settlement
only behind a bind that succeeds. `settle_event` binds such an event and settles the wait in one commit, so where the
fault touches the stand-alone bind alone, the walk's offer could have completed the wait on that pass, and this rule
withholds it. Where a conflict or a failed read failed the bind, the event stays unbound, and a later pass binds it and
settles the wait.

Before, one event of the id whose point read failed on every pass, even one bound to another task, dropped the saved
position on every second pass and withheld the timeout on every pass. A completion behind a full correlation page with
no match was then never offered while the fault stood. And where the event whose settlement failed was itself the
completion the search found, the walk offered it a second time on that pass.

What this leaves: two limits of the take-in under a fault that persists on one event (findings C6 and C5 of the sixth
review round on pull request 151). The decision panel ruled that the code stays and that both stand as stated limits.

- C6: an eligible unbound event whose stand-alone bind failed `Contended` or `Unavailable` gets no settlement offer on
  that pass. Where a conflict or a failed read failed the bind, the event stays unbound, and a later pass, where its
  bind succeeds, binds it and settles the wait.
- C5: the search returns the first event in key order that could complete the wait. While a conflict or a failed read
  defers that event on every pass, the wait stays `Open`, and a completion that sorts behind it on a source the worker
  does not list is not offered until the fault clears. One that sorts ahead of it is found and offered.

Under the two faults that were measured, a failed point read of the event and a contended bind, neither limit changes a
stored row or offers a timeout: the wait stays `Open`, the event stays `Pending`, and the take-in counts nothing for
them. Each state was measured on this code with its fault held for three take-ins and then lifted: the first take-in
behind the fault completed the wait by the deferred event and returned the parked task to `Pending`.

A failed settlement counts its offer. The deferral of C5 also comes from a settlement refused `Contended` or
`Unavailable`, which follows an offer on the event's source page, and the take-in counts that offer on each pass on
which a conflict or a failed read refuses the settlement:
`a_deferred_wait_releases_the_due_slot_while_its_offer_keeps_failing`, below, requires one offer a pass while the
wait's row is unreadable. Where the event was unbound, the stand-alone bind ahead of the first such offer binds it to
the wait's task, so that take-in changes the event's row and counts one bound event. Where a conflict or a failed read
refuses the settlement, the wait stays `Open`, the event stays `Pending`, and the walk offers no timeout. This was
measured once on an unbound event whose settlement was contended for three take-ins: the first counted one bound event
and one offer, the next two one offer each, and the first take-in behind the fault settled the wait by that event.

A commit that answers `Unavailable` may have applied, as the record store's contract leaves open: behind such a
stand-alone bind the event is bound to the wait's task with no bound event counted, and behind such a settlement the
wait is `Completed`, the event `Handled` and a parked task `Pending`, while the take-in counted one offer and no
settlement, and no later pass offers that event.

The cases stand in `crates/tod-kernel/tests/worker_inbox.rs`. `a_failed_due_walk_keeps_the_observed_completion` saves a
position behind a full page, makes an event of that page the completion, once its first row and once the row at the
position, fails its offer by contention and fails the same take-in's due walk, at the clock reading and at the due read:
the next take-in completes the wait from the first page.
`a_deferred_wait_releases_the_due_slot_while_its_offer_keeps_failing` keeps the offer failing on every pass, counts one
offer a pass and requires the third walk to time out the due wait behind the deferred one.
`a_completion_behind_a_full_page_is_reached_while_an_event_stays_unread` fails every point read of one event on the
source the worker lists, in two forms: the event is one of 64 pending events of the id bound to another task, or it
could complete the wait and sorts behind the completion. In both the completion stands behind the full page on a source
the worker does not list, and the second take-in completes the wait by it with the fault standing.
`an_unread_event_of_another_task_withholds_no_timeout` has one such event and no completion: the first take-in times the
wait out. `an_unread_event_of_another_id_withholds_no_timeout` registers a second due wait of another id in the same
compartment beside an unbound unread event of the first wait's id: the first take-in times the second wait out and
leaves the first `Open`.
`a_deferred_id_is_offered_the_completion_its_search_finds` fails every point read of an event that could
complete the wait, unbound or bound to the wait's task. Three take-ins count nothing and leave the wait `Open`. The
fourth finds an event that a peer binds to another task ahead of its offer: the offer is refused and the wait stays
`Open`. A completion then arrives on a source the worker does not list and sorts ahead of the unread event, and the next
take-in, with the fault standing, completes the wait by it and returns the parked task to `Pending`.
`a_saved_position_serves_its_own_wait_alone` registers a wait that is due sooner than the wait of the saved position:
its search starts at its first page.
