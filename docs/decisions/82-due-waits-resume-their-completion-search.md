# Due waits resume their completion search
Area: Worker loop

This replaces the rule for failed completion offers in
`82-the-pending-count-bounds-each-source-s-scan.md` and the completion retry state described in
`82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`. Keeping a list of failed offers and
draining it before the next source page lets one unreadable wait block unrelated bindings and retirements.

Each take-in continues the source scans and withholds the timeout from a correlation ID whose binding or
settlement failed transiently on that pass. Due processing walks open waits in deadline and key order.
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

A saved correlation position stands only while no take-in observes a completion for its wait (finding C4 of the
third review round on pull request 151). The set of deferred ids lives for one call and the saved position lives
across calls, so a due walk that failed ahead of the deferred wait's row left a position past the observed
completion, and the next walk timed the wait out. A take-in that defers the wait whose position it holds now drops
that position before the due walk reads the clock or the due page. That walk passes the wait with no search and no
settlement, and the next search for the wait starts at the first correlation page. A deferred wait with no saved
position is searched as before and gets no timeout on that pass.

The case `a_failed_due_walk_keeps_the_observed_completion` of `crates/tod-kernel/tests/worker_inbox.rs` saves a
position behind a full page, makes an earlier event the completion, fails its offer by contention and fails the
same take-in's due walk, once at the clock reading and once at the due read: the next take-in completes the wait
from the first page. `a_deferred_wait_releases_the_due_slot_while_its_offer_keeps_failing` keeps the offer failing
on every pass and requires the third walk to time out the due wait behind the deferred one.

A deferred id is offered the completion its search finds (finding C4 of the fourth review round on pull request 151,
whose decline the decision panel did not confirm). The deferral names a correlation id and no event, so one event of
that id whose point read kept failing, bound to another task, withheld every offer for the wait: the due walk found
a different, eligible completion on each pass and dropped it. The due walk now offers the completion its search
finds whether or not the id is deferred, and the deferral withholds the timeout alone. A deferred id gets no timeout
on that pass where its search finds no completion and where the offer is refused `NotFound`, `NotCorrelated` or
`WrongTask`. Where the event whose settlement failed is itself the completion the search finds, the walk offers it
once more on that pass.

What this leaves: a take-in that defers the id whose saved position it holds still drops the position and passes
the wait with no search. While such a fault stands on every pass, the search for that wait reads its first
correlation page on one pass and drops the position on the next, so a completion behind a full page with no match
is not reached until the fault clears. One run on the changed worker showed it: 65 events of the id bound to another
task ahead of the completion, the wait `Open` through 12 take-ins with the fault, and `Completed` on the second
take-in after it cleared.

The case `a_deferred_id_is_offered_the_completion_its_search_finds` of `crates/tod-kernel/tests/worker_inbox.rs`
fails every point read of another task's event of the wait's id, on the source the worker lists. Three take-ins
count nothing and leave the wait `Open`. The fourth finds an event that a peer binds to the other task ahead of its
offer: the offer is refused and the wait stays `Open`. An eligible completion then arrives on a source the worker
does not list, and the next take-in, with the fault standing, completes the wait by it, returns the parked task to
`Pending` and leaves the other task's event `Pending` and bound as it was.
