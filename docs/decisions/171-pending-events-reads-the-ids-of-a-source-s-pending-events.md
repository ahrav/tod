# `pending_events` reads the ids of a source's pending events
Area: Kernel verbs

The kernel gains one host verb, `pending_events(&self, source: &SourceId) -> Result<Vec<EventId>, KernelError>`,
in `crates/tod-kernel/src/intake/mod.rs` beside `intake_health`. It joins the host's verbs of the table in
`7-fifteen-verbs-on-one-handle-split-between-the-run-and-the-ho.md` as a row of module `intake/`, taking a
`&SourceId` and returning `Vec<EventId>`, and it takes no lease. It amends the count of
`62-three-corrections-of-the-publisher-s-rules-the-verb-count-th.md`, twenty verbs with seventeen of them with
bodies: the kernel holds twenty-one verbs, eighteen of them with bodies.

The rustdoc of the verb holds its promise: the id of every event of the source that is `Pending` from before the
call until its return, once each, ascending by event id and in no delivery order, bound events included; an
event committed or handled during the call may be in the answer or out of it. This entry holds the rest of the
promise and the host's rule, which the rustdoc names this entry for, since the workspace's comment judge refused
each wording of them there.

## The rest of the promise

A later call lists an event committed during an earlier one while that event stays `Pending`. An unregistered
source is `NotFound`, as `intake` answers. The verb reads the source's cursor, then walks the store's index entry
of the source's pending events, `IndexEntry::PendingSource`, through the kernel's pager, as `wake_context` walks
a task's pending events. It takes no lease, commits nothing, calls neither the source nor the blob store, and
never scans. Its errors are `NotFound`, from the cursor's read, and `Unavailable`, from a failed read or a page
out of key order. It makes no second read of its rows, so it never answers `Contended`: the promise is exact
under concurrent commits without one. The answer has no bound: 16 bytes an id.

## The host's rule

The host walks each source it takes in after a restart, after an `Err(Unavailable)` of `intake`, and whenever
the source's oldest pending time passes the host's bound. A pending count above what the host holds is a cue only
for a source's one taker, beside the check that `intake_health(source).position` equals the position of the
host's last `Ok`. No verb lists the registered sources, so the host walks the sources it takes in.

For each id the host calls `bind`: for a bound event `bind` answers the stored task and commits nothing, and
`None` is a present answer, so the id stays in later walks. So after every way an `intake` call can end, a kill
included, the host holds or can read the id of every stored pending event, as
`171-intake-returns-every-chunk-it-knows-committed.md` lists by ending.

## What was weighed

The ids on the health answer were weighed against the verb: the status view reads `intake_health` for every
source, and the list would grow each of those answers. A paged read was weighed as well; no caller needs one yet,
and the verb's answer is a plain list until a caller does.
