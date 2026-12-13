# The take-in binds what was left pending and retires a cancelled task's events
Area: Worker loop

`Worker::take_in` in `crates/tod-kernel/src/worker/inbox.rs` binds the events that a stopped router or a lifted
pause left unbound and retires the pending events of a cancelled task (the specification's decision 6, #72). For
each source in the worker's list it calls `intake(source, page)` and reads one page of the source's pending events
through `records_with(&IndexEntry::PendingSource(source), after, page)`, where `after` is the last key of that
source's previous page. A scan of a source starts at its first page, reads the source's pending count once there
through `pending_event_summary`, and ends after as many pages as that count fills, or at a page shorter than the
limit, whichever comes first; the next take-in then reads the first page again. A failed count read leaves the
scan to end at a short page alone. This adds one rule to the issue's cursor, which wraps on a short page alone:
under a source whose pages stay full, as when arrivals keep pace with the page, that cursor would never come back to
an event it passed, such as one a pause left unbound. The page count bounds every scan whatever the clocks do, so
the next scan reads an event that the cursor passed. An event that later arrivals keep sorting before, which needs
the minting clocks behind the event's own minting time, waits until those clocks pass it: a scan bounded by the
greatest pending key at its start needs a new read of the record store port, which this ticket leaves to later
work. The worker keeps, beside each source's page key, the pages left in its scan. An event with no task
and no correlation id is bound. A completion is bound and offered to its wait through `settle_wait`. An event bound
to a task, with no correlation id, is retired where its task is stored `Cancelled`. Then each due wait that
`next_work` lists is settled with its listed offer, and with the timeout only where a completion offer answers
`NotFound`, `NotCorrelated` or `WrongTask`. A failed call skips its item. A seeking pass runs the take-in first, and
the caller may run it at any time, also while a run is in flight.

`TakeIn` counts what the worker saw. `stored` counts the events of each `intake` call that returned `Ok`; a call that
committed a chunk and then failed, at its acknowledgement or a later chunk, returns an error and its stored events
are counted by no take-in, since `intake` answers all or an error. `bound` counts the events that the page showed with
no task and that `bind` then answered with a task, whether this call's commit or another handle's set it; a binding
that a completion's `settle_wait` makes is not counted.

A named limit of the SQLite record store: the page of a source's pending events is answered through the index on
`(pending_source, pending_since)`, so each page sorts that source's pending events, and its cost grows with the
source's pending backlog. This entry stands in place of the sentence of
`56-two-general-indexed-reads-and-eight-index-entries.md` that the verbs
read that entry through `pending_event_summary` alone: the take-in reads it too. A key-ordered index for the entry
needs a new layout step of the SQLite adapter, which this ticket leaves to later work; no worker runs over the SQLite
store in this increment.

The retire is a private function of the take-in and no `Kernel` verb, so no request of a run reaches it. It runs
through the kernel's `attempt`, each plan from fresh reads: the event goes on only where it is `Pending`, bound and
without a correlation id, and its task only where it is stored `Cancelled`. The commit carries no fence. It puts the
event's row as `Handled` under the version read and checks the task's row at the version read. The event's version
is its put's expectation, since the store refuses a check on a key that the commit puts; the task's version is a
check, since the commit does not write the task. A conflict plans again.

This entry narrows the second sentence of #1's invariant 1, by the decision panel's ruling
`ask:c8-retire-cancelled-events` (two seats of three), to: an inbox event is marked handled in the same commit as
the wait or the operation intent that continues it, or by the host's take-in where its task is cancelled and nothing
can continue it. It closes both halves of #53's OQ6: the take-in binds the events that a pause left unbound, and it
retires the pending events of a cancelled task, so intake health and the old-work alert of #70 stop counting work
that no run can do. The seat that dissented held that this harm was derived and not
measured; the case `take_in_retires_a_cancelled_tasks_events` measures it, before the take-in through
`intake_health` reading `Busy` and `raise_alerts` raising the old-work note, and after it through `Quiet` and the
cleared `pending_alert_at`.

The specification's OQ8 asked whether a predicate of the simulation rig refuses the retire. The rig's cases and its
seed list (#29) have not landed on this ticket's base, so no seed run judged it; the question stands for the first
seed run with #29 on the base.
