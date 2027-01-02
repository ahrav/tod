# The health document is built by the loop from its last pass
Area: Service

`GET /v1/health` answers 200 whatever `status` reads, with bytes that the loop built whole before the handler
read them. The handler reads no store and calls neither the operator's `status` command, which writes, nor
`Kernel::status`, which walks the claimable index; it answers the bytes of the slot that the loop fills, so
two reads with no pass between are byte-equal. The loop's board builds the first document when it is made, and
the slot holds a document from then on, so a deployed service answers 200 with the document from its first
connection on. Only the health module builds a document's bytes, from the health file's last successful write
and the pass's figures.

The loop builds the document first ahead of `Bound::serve`, the second of the listener's two calls, with the
status `starting` that the health file then holds, and the entry starts the listener's workers behind that
first document. Once the settled start's write of the health file returns, the loop builds the document again
with the `status` and `reason` of the settled start, ahead of the start line. The loop builds it again after
each step, ahead of the step's stop point, and after the write of `unhealthy` with `stores` when a fault that
the loop's check reads ends the host. The document's `status` and `reason` are those of the file's last
successful write at the post that built it: between a rename of the health file and the post that follows it, a
read answers the document of the earlier status. The health file stays as D14 of #209 states it: it changes with
the state alone, and the figures stand on the endpoint.

## Its members

The file's members `v`, `status`, `reason`, `at_ms`, `started_at_ms`, `pid`, `mode` and `region`, and beside
them:

- `at_ms`: the reading of the store's clock at the pass that built the document, where the file's `at_ms` is the
  time of the file's last write. A reader compares `at_ms` across two reads and never against its own clock.
- `paused`: the store's own scope holds a pause, as the step function reads it.
- `leases_held`: 0 or 1, from the phase that the step function follows: 1 behind a pass that claimed, started or
  relayed a task, 0 behind one that read idle or ended a run, and the earlier figure behind a quiet pass.
- `sources`: one object for the source `intake`, with `source`; `state`, a word of the kernel's status line
  (`quiet`, `busy`, `stale`, `unreadable`, `paused`) from `Kernel::intake_health` and the pause of the source's
  chain, the store's pause or the pause of the scope that the intake cursor names, by `SourceState::of`, as the
  status line judges it; `accepted`, the appends that the spool took for the source, repeats included, read as
  the source's last position less the spool's base on the loop's handle, which holds across a kill of the process
  and a start on the same root, as the endpoint cases read it;
  `pending`, the source's events that the store holds `Pending`; and `oldest_pending_age_ms`, `at_ms` less the
  store's time of the oldest pending event, or null where none is pending.
- `gate`: `refused_direct` and `refused_verified`, the gate's two counts of refusals, which start at 0 with each
  process and which the document reads at each pass.

`state` is the verdict of `Kernel::intake_health` at its own readings of the store's clock, each taken after the
reading that gives `at_ms`, so a source can read `stale` in a document whose `at_ms` lies on the fresh side of
the stale bound. `accepted` counts the spool's appends, repeats that the kernel took in and dropped among them,
and `pending` and `state` count the store's events: a delivery that the spool holds and the loop has yet to take
in counts in `accepted` alone, and no member of the document gives the spool's backlog or shows a drain.

A figure whose read fails at a pass reads null in that document, and `state` then reads `unreadable`; this holds
for the reads of the store's clock, the pauses, `intake_health` and the spool's last position. An empty source's
null `oldest_pending_age_ms` is no failed read. A start whose store rows the step reads as unreadable still
answers every member from the first connection on.

## The three resolutions of what #209 leaves open

`at_ms` is the pass's reading of the store's clock; `state` takes the kernel's five words; the first document
stands ahead of the first connection with the status that the file holds, and the settled start's document
follows the settled write.
