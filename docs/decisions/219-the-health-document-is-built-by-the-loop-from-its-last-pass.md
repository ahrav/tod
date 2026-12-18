# The health document is built by the loop from its last pass
Area: Service

`GET /v1/health` answers 200 whatever `status` reads, with bytes that the loop built whole before the handler
read them. The handler reads no store and calls neither the operator's `status` command, which writes, nor
`Kernel::status`, which walks the claimable index; it answers the bytes of the slot that the loop fills, so
two reads with no pass between are byte-equal.

The loop builds the document once when the start settles, with the `status` and `reason` of the settled start,
and the entry starts the listener's workers behind that first document, through `Bound::serve`, the second of
the listener's two calls. The loop builds it again after each step, ahead of the step's stop point. The health
file stays as D14 of #209 states it: it changes with the state alone, and the figures stand on the endpoint.
The document's `status` and `reason` are the settled start's: a fault that the loop's check reads ends the host,
and the health file, which the loop writes `unhealthy` with `stores` on its way out, names it.

## Its members

The file's members `v`, `status`, `reason`, `at_ms`, `started_at_ms`, `pid`, `mode` and `region`, and beside
them:

- `at_ms`: the reading of the store's clock at the pass that built the document, where the file's `at_ms` is the
  time of the file's last write. A reader compares `at_ms` across two reads and never against its own clock.
- `paused`: the store's own scope holds a pause, as the step function reads it.
- `leases_held`: 0 or 1, from the phase that the step function follows: 1 behind a pass that claimed, started or
  relayed a task, 0 behind one that read idle or ended a run, and the earlier figure behind a quiet pass.
- `sources`: one object for the source `intake`, with `source`; `state`, a word of the kernel's status line
  (`quiet`, `busy`, `stale`, `unreadable`, `paused`) from `Kernel::intake_health` and the store's pause by
  `SourceState::of`; `accepted`, the appends that the spool took for the source, repeats included, read as
  2^20 less the spool's `left` on the loop's handle, which holds across a restart; `pending`, the source's
  events that the store holds `Pending`; and `oldest_pending_age_ms`, `at_ms` less the store's time of the
  oldest pending event, or null where none is pending.
- `gate`: `refused_direct` and `refused_verified`, the gate's two counts of refusals, which start at 0 with each
  process and which the document reads at each pass.

A figure whose read fails at a pass reads null in that document, and `state` then reads `unreadable`, so a
start whose store rows the step reads as unreadable still answers every member from the first connection on.
`accepted` reads one less than the appends for a spool created in the last millisecond under 2^43
milliseconds, whose range is one position short.

## The three resolutions of what #209 leaves open

`at_ms` is the pass's reading of the store's clock; `state` takes the kernel's five words; the first document
stands when the start settles, ahead of the first connection.
