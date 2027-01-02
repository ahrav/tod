# The service names a lost command and a lost completion while each holds a wait open
Area: Service

Ticket 805. The take-in lists a parked call whose stored command is gone and a completion whose payload is gone, and nothing
asked for that list. Now the loop of the service does.

**What is asked.** The loop takes `Worker::take_lost` once behind each step, a paused one too. `Kernel::held_by_loss` answers for
one key from rows and the blob store. A call holds work back while its wait is `Open` and the command that its note names reads
absent. A completion does while it is `Pending`, `payload_stands` answers `PayloadMissing` and the wait of its correlation id is
`Open`. So the completion of an ended wait has no name, though each take-in meets it. `Losses` asks for a key where a take-in
first meets it and then once in each period of the alerts, until a read says that it holds nothing. A failed read takes nothing
back, and a key whose first read fails is asked for too. A key whose wait has ended is asked for no more, since no wait opens again.

**The log.** `tod serve: <data>/blobs: payload missing: event <id>` or `command missing: wait <id>`, once in the life of a service,
behind the first read that answers. `LossLog` writes these lines on a thread of its own, from the set-up to the stop, and a start
that cannot have the thread is refused. The loop hands it a line and waits for nothing. It finishes a line before it begins the
next and keeps what the stream did not take. At a stop it gets what is left of 5 s behind the last pass.

**The document and `tod status`.** While a key is asked for, the document reads `degraded` with `operations_unheld` at its landed
place. The loop shows a line for each such key with the document, and the operator endpoint takes that copy ahead of its first read
and prints it behind the landed alerts: `alert kind=unheld subject=<task> onset_ms=<n> recorded=no reason=payload_missing event=<id>
completion=yes cancel=..` or `reason=command_missing wait=<id>`. `completion=yes` stands on no other line. The onset is the creation
of the event or the wait. What no read gave reads `-`, and `cancel` needs the task.

**Limits.** The promises are those of issue 805, "an operator can tell a quiet fleet from a broken intake" among them.

- `tod status` on a stopped root prints neither, since the set is in memory. For a lost command this does not keep that promise.
- A loss is named from the first take-in that meets it. The walk of open calls begins once in 30 s, reads a page a take-in, serves
  no call under a pause and passes by a task that is not parked. Until then this does not keep "names each of them for as long as
  it holds work back".
- The file adapter answers a failed read for a payload whose stored bytes changed, so no take-in lists its completion. This does
  not keep those words either. Issue 766 is on it, at `payload_stands`, which the take-in and this question share.
- The lines of one answer end at 512 KiB, and a last one, `reason=losses_not_listed count=<n>`, counts the rest: the way to a held
  root refuses an answer over 1 MiB. Past that bound this does not keep "prints one line for each key". The log has each that a
  read confirmed.
- A key whose every read fails has no line of the log, and a stream that takes nothing through the stop's 5 s loses what it had not
  taken. This does not keep "One line at the first sight of a key". A line over 4,096 bytes can have another line inside it.
- The task of a wait with a lost completion goes on waiting past the deadline. Issue 805 promises the sign and not the end.
- A line leaves with the first read that answers in a period of store time, so failed reads and a store clock ahead of the host's
  hold it longer. A command that came back empty answers a failed read. Each names more than the promise and hides nothing.
- Each key met stays in memory to the stop, and each one asked for costs its reads once a period. This touches no promise.

**The sentences this ends.** 384 leaves "the service's line for `lost`" for later tickets, and 660 "A line for `lost`" beside that of
a registration. Both end for `lost`. A key asked for gives the document its word beside "the list holds an alert" of 660, whose
"behind a cancel through the operator endpoint `tod status` lacks the task's `kind=unheld` lines at once" holds for the landed
lines alone. 660 also says that a step or a registration refused for an event's payload puts no note. Since 743 a refused step
looks at each event that it was to handle once more and tries to note one whose payload is still gone. Bytes that are back leave
no note.
