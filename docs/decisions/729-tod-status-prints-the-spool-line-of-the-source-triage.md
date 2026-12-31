# tod status prints the spool line of the source triage
Area: Service

Ticket 729, an addition to the service of issue #209. A bundle that was answered 202 and stood in the spool under
`triage`, not yet taken in, showed in no line of the word. Now one print of `tod status` reads the drain of a root.

## The line

On a root that holds the triage root's scope the word prints `spool source=triage layout=.. left=.. unread=.. range=..
append_failure_kind=.. append_failure_age_ms=..`, with no `project=`, behind the line of `intake` and ahead of the
projects' lines. `serve::status::projects` reads it for both roads into `operator::Listing::triage`. The failure is that
source's own, `-` on a stopped root as on each `spool` line there. A figure whose read fails prints `-`: at status 0
`unread=-` is no count. A root of `intake` alone prints what it printed, as does each other line. The status, the alerts
and the refusals of the word stay.

## What it counts

`unread` counts the positions above both the acknowledged one and the stored cursor's (`render::unread`). At status 0, by
the `tod` of the root's own unit, each delivery that stands in the spool under `triage` is in this `unread`, in the
`pending` of `source=triage`, or done. The take-in puts the event and the cursor in one commit (`Kernel::take_chunk`), and
`Kernel::intake_health` gives the position and the pending count of one version of the cursor.

- **`unread` also counts** a job's result, and an append that was answered 503 and stands.
- **A body that sorts as held** stands under `intake`, and is in neither. One of another feed than `dst` is such a body: it
  is answered 202 and gets no task, and it shows in the `pending` of `source=intake`, which the page of the way back leaves
  out. In one play it stood undone behind 0 on each judged line. `tod check` prints it as `unbound`.
- **A repeat** leaves `unread` at its take-in and gets no event: the first body of its id is pending or done.
- **An arrival that the take-in refuses for its size** stays in `unread` with each behind it, beside a `last_failure_kind`.
- **An event of a cancelled task** stays in `pending` until a pass of the worker retires it (`retire`,
  `crates/tod-kernel/src/worker/inbox.rs`), and one whose payload is lost stays there until a repeat brings it.
- **Beside a running service** the spool is read ahead of the cursors: a delivery taken in between is in `pending`. In the
  other order one that is taken in and acknowledged between could be in neither. One answered between is in neither, so a
  drain is read with the senders stopped.
- **A damaged row** outside a source's positions or under the stored cursor refuses a stopped root; one above is in `unread`.

An outside operator played commit `1294163cc325` on one host: in 158 ends of 158, on roots of no project and of two, the
print counted each answered delivery that was not done, and it showed one inside a provider call that the health document
did not show.

## The sentences that end

Each is quoted whole, and each landed file keeps its bytes.

- `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`: "The document shows each on its row, and the
  `spool` line prints those of `intake`." Each source's `spool` line prints its own.
- The same file: "The `spool` line of `tod status` is of `intake` alone." and "What stands unread under `triage` is read from
  `unread` in the health document of a running service." The sentence behind them stays: "A stored cursor can cover a
  delivery before the spool acknowledges it, so `unread: 0` does not establish that replacement can proceed."
- `606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md`: "Both hold for `triage` and `intake`." The last
  half of its second does not. "One further `spool` line for each stored project stands between those two." So does that of
  `triage`.
- `628-the-way-back-from-a-configured-root-stops-at-a-compare.md`: "**Four landed words are the typed read of a stopped
  configured root (point 3):** the pause, the start, the stop and `tod status`." Two are, the pause and `tod status`. With
  it end "The good end is `paused=yes` with `state=paused`.", "**The typed read is judged in one order (point 3):** a pause
  that was lifted, `state=stale`, any other state than `paused`, and only then the count.", "**The paused start must show
  `unread` 0 for `triage` (point 3).** If the operator cannot verify zero before the wait ends, the operator stops the unit
  and leaves the root paused." and "A sound root reads so too, more than 60 s behind its last check (`STALE_AFTER_MS`, the
  bound that the set-up stores for the source, `crates/tod/src/serve/setup.rs`), so the operator takes the start, the stop
  and the word once more." The print holds both counts, `state=stale` ends nothing, and a failed take-in shows in
  `last_failure_kind` at that state too.
- The same file: "No row bounds the wait, and the typed read of point 3 counts the stored events that are left." It counts
  the unread deliveries too. "The page waits on `pending` and `unread` of `triage` in that document and replaces no spool."
  It waits on one print of the word.
- `678-a-root-that-holds-projects-is-read-as-drained-on-every-proje.md`: "The word prints no spool line for `triage`, so its
  row in one document, read ahead of the print, holds `pending` 0 and `unread` 0." The print alone is read, and "A root with
  no project keeps each landed reading, end and command." ends with it.
