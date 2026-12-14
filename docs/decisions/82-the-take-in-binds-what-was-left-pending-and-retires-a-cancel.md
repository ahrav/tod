# The take-in binds what was left pending and retires a cancelled task's events
Area: Worker loop

`Worker::take_in` in `crates/tod-kernel/src/worker/inbox.rs` binds the events that a stopped router or a lifted
pause left unbound and retires the pending events of a cancelled task (the specification's decision 6, #72). For
each source in the worker's list it calls `intake(source, page)` and reads one page of the source's pending events
through `records_with(&IndexEntry::PendingSource(source), after, page)`, where `after` is the last key of that
source's previous page and a page shorter than the limit sets the cursor back to the start. An event with no task
and no correlation id is bound. A completion is bound and offered to its wait through `settle_wait`. An event bound
to a task, with no correlation id, is retired where its task is stored `Cancelled`. Then the due walk reads one page
of `DueIndex::OpenWaitDeadline` at the worker's page limit through `due_page` and settles each wait of it: with the
completion its search finds, and with the timeout where the search finds none or the completion offer answers
`NotFound`, `NotCorrelated` or `WrongTask`. `82-due-waits-resume-their-completion-search.md` holds the walk's rules.
The worker calls `Kernel::next_work` at no line. A failed call skips its item. A seeking pass runs the take-in first,
and the caller may run it at any time, also while a run is in flight.

The retire is a private function of the take-in and no `Kernel` verb, so no request of a run reaches it. It runs
through the kernel's `attempt`, each plan from fresh reads: the event goes on only where it is `Pending`, bound and
without a correlation id, and its task only where it is stored `Cancelled`. The commit carries no fence. It puts the
event's row as `Handled` under the version read and checks the task's row at the version read. The event's version
is its put's expectation, since the store refuses a check on a key that the commit puts; the task's version is a
check, since the commit does not write the task. A conflict plans again.

This entry narrows the second sentence of #1's invariant 1, by the decision panel's ruling
`ask:c8-retire-cancelled-events` (two seats of three), to: an inbox event is marked handled in the same commit as
the wait or the operation intent that continues it, or by the host's take-in where its task is cancelled and nothing
can continue it. It closes both halves of #53's OQ6: the events that no router bound are bound by the take-in, and
a cancelled task's pending events leave the source's pending count, so intake health and the old-work alert of #70
stop counting work that can never be done. The seat that dissented held that this harm was derived and not
measured; the case `take_in_retires_a_cancelled_tasks_events` measures it, before the take-in through
`intake_health` reading `Busy` and `raise_alerts` raising the old-work note, and after it through `Quiet` and the
cleared `pending_alert_at`.

The specification's OQ8 asked whether a predicate of the simulation rig refuses the retire. The rig's cases and its
seed list (#29) have not landed on this ticket's base, so no seed run judged it; the question stands for the first
seed run with #29 on the base.
