# Pending event IDs of any compartment, the task row in the wake check, and replay of tree cancellation
Area: Tasks, ledger and gate

This entry amends the wake-context rule in "Lease renewal, the work queue, the wake context and a cancel that
reaches the task tree" on two points. First, by the lead's ruling, the pending list holds the id of each pending
event bound to the task, whatever the event's compartment. Intake stores the source cursor's compartment on each
event, a listed id grants no read, and `read` judges the event when the run asks for it. The check of a binding
against the task's compartment belongs to package 2's durable intake, which issue 52 places out of this
increment's scope, so `wake_context` keeps the three causes of `Denied(Read)` and a binding fault leaves the task
wakeable. Second, the one version check also covers the task row whose scope chose the chain, as `read`'s check
covers its actor's task row.

The check runs on one path, the one that serves a context, and stands after the three list reads. The code's
order is: the task's load, which answers `Denied(Read)` for an absent task; the scope chain's loads, which answer
`Denied(Read)` for a chain that cannot be resolved; the grant check over the loaded chain, which answers
`Denied(Read)` for a scope whose read set lacks the task's compartment; the operation, wait and pending-event
lists through `IndexEntry::OperationTask`, `IndexEntry::WaitTask` and `IndexEntry::PendingEventTask`; then one
pass of `unchanged` over the task row and each scope of the chain, which answers `Contended` where a version
moved; then the served context. A port error of a load or a list read returns where it meets the call. So the
three `Denied(Read)` answers and every port error return ahead of the check: a denial rests on the rows as each
load read them, and a repeat judges the rows as they then stand. On the serving path, a commit to the task row or
to a scope of the chain that lands between that row's load and its recheck (a renewal, a claim, a step, a write
that moves the task to another scope, or a put that only raises the store version) answers `Contended` with
nothing served, and the caller repeats the call. Matching versions show that those rows held their loaded
versions together at one instant during the call, since every load precedes every recheck; a commit that lands
after a row's recheck stays outside the answer, and the lists get no recheck. This entry holds the rule in full,
since the method's rustdoc is withdrawn. The earlier entry's words "the task's rows and the lists get no recheck" now read "the lists get no recheck".

The same entry's cancellation guarantee requires the caller to retain the root ID and replay the command after an
interruption. `next_work` reports claimable tasks and due waits; it does not discover unfinished cancellation
commands. A host that acknowledges durable cancellation requests must retain the command until `cancel_task`
returns `Ok`, and keeps it retained and unacknowledged when its automatic repeats stop at their bound, as for an
`Open` wait row or a task row at the store's last version. Resuming from the ordinary work queue alone does not
provide that guarantee.

The tree case supersedes the earlier fixture description: it finishes the task under its lease, then places the
open wait directly in the store. The case checks how cancellation treats that stored state without requiring two
overlapping calls under the same lease.
