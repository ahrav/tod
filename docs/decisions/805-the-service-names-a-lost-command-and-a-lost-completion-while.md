# The service names a lost command and a lost completion while each holds a wait open
Area: Service

Ticket 805. The take-in lists a parked call whose stored command is gone and a completion whose payload is gone. Nothing asked
for that list, so a task that waited on such a loss read as quiet. Now the loop of the service asks.

**The set.** The loop takes `Worker::take_lost` once behind each step, a paused one too, and keeps each key once. A key
*stands* while it holds work back. `Kernel::held_by_loss` answers that from rows and the blob store, and sends and cancels
nothing. A call stands while its wait is `Open` and the command that its note names reads absent. A completion stands while it
is `Pending`, `payload_stands` answers `PayloadMissing` and the wait of its correlation id is `Open`. So the completion of an
ended wait has no name, though each take-in meets it. The loop asks for a key that does not stand where a take-in meets it,
and for each one that stands once in the period of the alerts. A failed read leaves a key as it was, and a new one standing.

**The log.** `tod serve: <data>/blobs: payload missing: event <id>` or `command missing: wait <id>`, once in the life of a
service. The lines of a step come behind its document and share one deadline of 5 s. The next period says an unwritten one again.

**The document and `tod status`.** While a key stands, the document reads `degraded` with `operations_unheld` at its landed
place. The loop shows a line for each such key with the document, and the operator endpoint prints that copy behind the landed
alerts: `alert kind=unheld subject=<task> onset_ms=<n> recorded=no reason=payload_missing event=<id> cancel=..` or
`reason=command_missing wait=<id>`. The onset is the creation of the event or the wait. Where no read gave the task, subject and
onset read `-` and `cancel` is left out.

**Limits.** The promises are those of issue 805, "an operator can tell a quiet fleet from a broken intake" among them.

- `tod status` on a stopped root prints neither, since the set is in memory. For a lost command this does not keep that promise.
- A loss is named from the first take-in that meets it. The walk of open calls begins once in 30 s, reads a page a take-in and
  serves no call under a pause. Until then this does not keep "names each of them for as long as it holds work back".
- The task of a wait with a lost completion goes on waiting past the deadline. Issue 805 promises the sign and not the end.
- A line stays up to a period, a pass and an idle wait behind its end, and so can one that a failed first read named. It
  names more than the promise and hides nothing. A key that is lost again has no second line of the log: no promise is touched.
- Each key that stands costs its rows and its payload a read in each period. With nothing lost nothing is read: none is touched.

**The sentences this ends.** 384 leaves "the service's line for `lost`" for later tickets, and 660 says "A line for `lost` and
for the turn of a step or a registration stays left." By 743 that stands "for `lost` and a registration", and now for a
registration alone. 660 ties the document's word to "the list holds an alert". A key that stands gives it too.
