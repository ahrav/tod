# raise_alerts records each onset of stale intake and old work once
Area: Kernel verbs

`Kernel::raise_alerts(source) -> Result<Vec<NoteId>, KernelError>` is a host verb in the kernel's module `operator`;
it adds one host verb to "Fifteen verbs on one handle, split between the run and the host".
It reads the cursor (an unregistered source is `NotFound`), the store's clock and the source's pending summary. With
`base` the last good check, or the cursor's creation before one, and subtractions that saturate at zero, stale
intake holds while `now - base > stale_after_ms`, with the onset `base + stale_after_ms`; old work holds while a
pending event exists and `now - oldest > pending_after_ms`, with the onset `oldest + pending_after_ms` at the
evaluation that finds `pending_alert_at` empty. The judgment of the two conditions at one time is the crate's
function `operator::conditions`; the status read of U8, a later unit, is to call it with its own reading of the
clock, judge from it whether old work holds, and report the cursor's `pending_alert_at` as the onset where the
field is set, and the candidate onset `conditions` returns otherwise. The store's clock is read before and after the pending summary; an attempt whose old-work verdict differs
between the two readings plans nothing and retries within `ATTEMPTS`, so the verdict holds at the summary's instant,
and the later reading judges both conditions and dates the notes.

| Found | Planned |
|---|---|
| Stale holds and no note stands at its id | the stale note under `Absent` |
| Old work holds and `pending_alert_at` is empty | the field set to the onset, and the old-work note under `Absent` unless one stands at that id |
| Old work does not hold and the field is set | the field emptied |
| Anything else | nothing |

Each planned note's text is put into the cursor's compartment of the blob store before the commit. Where the commit
puts the cursor, that put under the version read is the guard; otherwise the commit checks the cursor at that
version, so a good check that lands before the commit cancels the alert. With nothing planned the call commits
nothing. It returns the ids it put, the stale note's first. An onset out of range fails the call with `OutOfRange`:
the call commits no record and the attempt that meets the onset puts no blob, though an earlier attempt that lost its
commit to a conflict may have left an alert's fixed text in the blob store; the other errors are `NotFound`, `Unavailable` and `Contended`. It is a third writer of the
cursor row: an `intake` chunk it conflicts with plans again. `Note` joins the kernel's stored kinds. An alert is
never an inbox event, and old work is raised under a pause too.

An alert note is told from any other note by its body's hash, the hash of its kind's text. It records an onset that
its cursor stops showing once the cursor moves on (a later good check, or `pending_alert_at` emptied), so it cannot
be rebuilt from what it cites. This replaces in part the sentence of "Two auxiliary records and `Key`" that calls
every `Note` derived and rebuildable; the doc comment on `Note` says so.

The commit guards the cursor alone. The old-work onset is judged from the pending summary as `raise_alerts` read
it and is not judged again at the commit, so an event handled between that read and the commit can leave a note
whose condition held at the read and no longer holds at the commit; the next evaluation empties the field. A
`raise_alerts` commit moves the cursor's version without new evidence, so by the tie rule that `store_failure`
holds, a failed read in the very millisecond of such a commit can stay unstored until the next failed read; the
kernel's `intake` module keeps that rule unchanged. Each attempt puts the notes' texts before its commit, inside
the retry loop; the texts are constant and the blobs content-addressed, so a retried put stores nothing new.
