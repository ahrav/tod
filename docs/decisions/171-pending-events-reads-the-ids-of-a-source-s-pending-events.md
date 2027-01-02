# `pending_events` reads the ids of a source's pending events
Area: Kernel verbs

The kernel gains one host verb, `pending_events(&self, source: &SourceId) -> Result<Vec<EventId>, KernelError>`,
in `crates/tod-kernel/src/intake/mod.rs` beside `intake_health`. It joins the host's verbs of the table in
`7-fifteen-verbs-on-one-handle-split-between-the-run-and-the-ho.md` as a row of module `intake/`, taking a
`&SourceId` and returning `Vec<EventId>`, and it takes no lease. It amends the count of
`62-three-corrections-of-the-publisher-s-rules-the-verb-count-th.md`, twenty verbs with seventeen of them with
bodies: the kernel holds twenty-one verbs, eighteen of them with bodies.

The rustdoc of the verb holds the first part of its promise: the id of every event of the source that is
`Pending` from before the call until its return, once each and ascending by event id, bound events included; an
event committed or handled during the call may appear in the result; and `NotFound` for an unregistered source.
This entry holds the rest of the promise and the host's rule, which the rustdoc names this entry for, since the
workspace's comment judge refused each wording of them there.

## The rest of the promise

The order is ascending event id, which is no delivery order of the source. A later call lists an event committed
during an earlier one while that event stays `Pending`. An unregistered source is `NotFound`, as `intake`
answers. The verb reads the source's cursor, then walks the store's index entry of the source's pending events,
`IndexEntry::PendingSource`, through the kernel's pager, as `wake_context` walks a task's pending events. It
takes no lease, commits nothing, calls neither the source nor the blob store, and never calls the store's
`scan`: its rows come from `records_with` alone. What that indexed read costs inside an adapter is the adapter's,
as `35-the-record-store-has-four-indexed-reads.md` and
`56-two-general-indexed-reads-and-eight-index-entries.md` record: the in-memory adapter filters the event kind
under its lock, and the SQLite adapter reads its index. Its errors are `NotFound`, from the cursor's read, and
`Unavailable`, from a failed cursor or page read, a row of another record variant, or a page out of key order; a
failed walk returns no partial list. It makes no second read of its rows, so it never answers `Contended`: the
promise is exact under concurrent commits without one. The answer has no bound: 16 bytes an id, and each row is
decoded whole on the way.

This verb is the first to page `IndexEntry::PendingSource` to its end. It amends the sentence of
`56-two-general-indexed-reads-and-eight-index-entries.md` "the verbs read that entry through
`pending_event_summary` alone": `pending_events` reads it through `records_with` as well. On the SQLite adapter
that read runs through the index on `(pending_source, pending_since)`, so each page of `PageLimit::MAX` rows
visits the source's whole pending set in that index and sorts the rows past the page's cursor: a walk of `n`
pending events visits about `n` squared divided by the page size rows. A key-ordered index for the paged read is
a layout step of the SQLite adapter, outside this entry; the index on `(pending_source, pending_since)` stays
for `pending_event_summary`.

## The host's rule

The host walks each source it takes in after a restart, after an `Err(Unavailable)` of `intake`, and whenever
the source's oldest pending time passes the host's bound. A pending count above what the host holds is a cue only
for a source's one taker, beside the check that `intake_health(source).position` equals the position of the
host's last `Ok`; for that taker, a cursor position ahead of its last `Ok`'s position shows a commit that applied
behind an answer of `Unavailable`, whose events no answer named. Each page reflects one committed state. For
example, a peer can handle an event on the first page and then commit an event that appears on the second page.
Both ids appear even though the events were never pending together. An event missed by this walk appears on a
later walk if it stays pending. The walk finishes on a short page; sustained inserts above the page cursor can
delay that page and the return of ids already read.
No verb lists the registered sources, so the host walks the sources it takes in.

For each id the host calls `bind`: for a bound event `bind` answers the stored task and commits nothing, and
`None` is a present answer, so the id stays in later walks. So after every way an `intake` call can end, a kill
included, the host holds or can read the id of every stored pending event, as
`171-intake-returns-every-chunk-it-knows-committed.md` lists by ending.

## What was weighed

The ids on the health answer were weighed against the verb: the status view reads `intake_health` for every
source, and the list would grow each of those answers. A paged read was weighed as well; no caller needs one yet,
and the verb's answer is a plain list until a caller does.
