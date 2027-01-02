# No session starts over an event whose payload is gone
Area: Kernel verbs

The kernel refuses a step over a lost payload, by entry 384, and the task then paid a session at each lease's end. Now the
first grant finds the loss, one alert names the event, and the worker passes the task by until the payload is back. *Needed*
means here: `Pending`, bound to the task, with no correlation id. Ground: the outside seat's findings 504, 507, 508.

**The look.** `Worker::prepare` calls `Kernel::payloads_stand` with the wake context's pending events, ahead of the run's id.
It reads the payload of each needed event by `payload_stands`. A missing one raises the alert below and ends the start
`NotStarted`: no run entry, no session, no model call. So does a failed read, which answers `Unavailable`: an event that reads
absent is one, and the look reads on behind it and notes each loss that it finds. A wait's completion is left out: a session
can make its step without it, and entry 384 leaves a lost one pending.

**The note.** `Alert::EventUnheld { task, onset, event }` has the kind, the code 6 and the text of `OperationUnheld`, since an
operator's state is one: work that waits for a payload. Its onset is the event's `created_at`, and the digest's third field is
the event id's 16 bytes. In this id alone an onset past 2^48 - 1 ms is held to it: the event's id keeps two such notes apart.
The look reads each payload, puts the text's blob and then, under `Expect::Absent`, each note that is not there, 64 to a
commit. Such a commit stands or falls as one. A conflict plans it anew without the notes that stand by then, and each other
failure ends the notes of that look: the next grant looks again. A commit whose answer is lost can stand though it reads as
failed. The relay makes this call behind a step refused with `PayloadMissing`, for the events of the step.

**The pass.** Ahead of a claim the worker asks a listed task with `grants_since_step` above 0 for a needed event whose note
stands and whose payload is missing. It passes such a task by with no grant and no write, and a full page of them too. A
failed read at that question, of a page, a note or a payload, ends the pass with no claim. The next one goes on behind that
task and comes round to it at its end. Behind a grant the walk starts at the front, so that task can end one pass more. The
count stays as granted: at the restart bound it would rest with its payload back.

**What a dead run left.** A task is passed by only where it left nothing for a start to settle: no operation `Dispatched` or
`Unknown`, and no hold of a call of its own that `clear_dead_holds` settles, now or at `CALL_BOUND_MS`. The first such hold
decides. A hold whose checkpoint, request or end entry is of another task, run or kind is none, since that sweep leaves it.
Else the task is granted as before. Its start looks the effects up, looks at the payloads also where that lookup failed, and
ends with no session on the first error of the two. Ahead of that end it clears the holds by entry 528, with no run left out.
An effect that is never resolved keeps its task granted for as long as it is open, at the pace of the restart bound as
before, and each time with no session. "With no grant" in issue 743, item 3, holds for a task that left nothing.

**The readers.** `Kernel::unheld_of_task` lists those same events behind the task's operations, so `tod status`,
`Kernel::unheld_alerts` and the health document follow. The line reads `reason=payload_missing event=<id>` ahead of `cancel=`.
Beside one such line it lists each other needed event whose payload is missing, with `recorded=no`: that line comes at once,
and the note at the task's next grant. The walk asks for noted ones alone. A noted event whose payload fails to read keeps its
line, since nothing shows that the payload is back, and one with no note gets none; each other failed read ends the answer as
`Unavailable`. Two ways end a line: a repeat of the delivery with the same bytes, where the payload is absent (entry 407), and
a cancel of the task. No cancel ends the line of a task that is done: it leaves when the payload is back.

**Limits.**

- Behind each task with an unread payload a sound one waits a pass, up to 5 s: this does not keep "a sound task pays nothing".
- Three losses have no note until the task's next grant, which touches invariant 11, an entry for each error: one of a later
  commit that fails, in a look with over 64 missing notes; one whose own read failed beside a noted loss; and one that goes
  behind the look, beside a noted one, and that no refused step lists. Each has its line while a noted one is missing. From
  that one's return to the grant it has none, and this does not keep "one alert names it".
- A walk that comes round to an unread task has page bounds of its own, up to twice the reads of a pass: no promise is broken.
- A walk over a listing older than another worker's note gives that task one more grant, whose look ends it. A payload that
  goes, or an event that comes, between the look's wake context and the step costs that one session, a limit of the issue's
  own, and one such grant more where an earlier step of that run set the count to 0. Neither grant keeps "with no grant".
- Bytes of another hash count as missing, by entry 384, but the file adapter answers a port error for them, a failed read.
  Unnoted, they end each start, up to the restart bound. This does not keep "one alert names it", and issue 766 is on it.
- The read of the unheld alerts keeps its page, the first 64 pending events of a source, a limit of the issue's own. A page of
  pending events whose tasks are passed by can end its source's read in a seeking pass: a sound event behind it waits a pass.
- The look loads a row for each listed event and a payload for each needed one. A walk makes a paged scan for each task that
  it asks, and loads a note for each needed event and a payload for each noted one. Behind a noted loss it scans the task's
  operations and loads the spend row, a checkpoint for each hold of a call and, for its own, what the sweep loads. The
  counts of entries 473, 500 and 528 grow by these. A listing reads the payload of each needed event of a task with a noted
  loss, twice a `tod status` and once each period of the health document. The simulation's credits `PER_WAKE` and `PER_GRANT`
  stay: over its seeds 0 to 39,999 no run of its worker cases fails. This touches "a sound task pays nothing".

**The sentences this ends.** Each keeps its bytes where it stands.

- 384: "A full read does not see a payload that the store loses behind the move, nor the payload of an event that no commit
  moves; and over the file adapter a payload of other bytes or with a damaged page answers the read with a port error, so the
  event stays `Pending` and the caller reads `Unavailable`, with no entry in `lost`." The look and the walk read such events.
- 384: "On a run's road nothing is added: a refused step or registration reaches the worker's caller as `Some(PayloadMissing)`
  in `Turn.refused`, and the relay tells the run `Invalid`." Behind a step the relay also raises a note.
- 384: "The first deployment's fixed peer registers no wait and makes no tool call, so with it the guard runs at a step's
  handled list alone." It also runs at the look and in the walk.
- 392: "A turn that the kernel refused for a payload the blob store does not hold prints no line yet." `tod status` prints one
  for a step's turn over a needed event, as it does for an effect's by entry 660. A registration's turn prints none.
- 660: "A step or a registration refused for an event's payload raises nothing here." It stands for a registration.
- 660: "A line for `lost` and for the turn of a step or a registration stays left." It stands for `lost` and a registration.
- 528: "`Kernel::clear_dead_holds` runs once in `Worker::prepare`, behind `begin_run`." A start that its lookup or its look
  ends runs it with no `begin_run`.
- 660: "An alert leaves the list where its operation is settled or its task is cancelled, with no wait for the event's
  retiring." An event's leaves it with the payload's return too, and the document's word can then end with no cancel.
- 660: "A failed read ends the status as a failed walk does." A needed event's payload is the one exception.
- 660: "`Kernel::unheld_alerts` answers the standing alerts of this kind, each as recorded." "An unheld alert is listed only
  where its note stands, so it reads as recorded, and an operation whose alert has no id is not listed." An event's can be
  listed with no note.
- 660: "For an unheld alert, field 3 is the operation id's 32 bytes." "Now: for an unheld alert the caller passes the
  operation's scope and compartment." Both stand for an operation; an event gives its id's 16 bytes, and its own two.
- 660: "Now: `unheld` stands for `OperationUnheld`, its subject is the task id's 32 lowercase hexadecimal digits, and its line
  ends with the fields `reason` and `cancel` behind `recorded=yes`." An event's line has `event` between the two.
- 660: "Now: the worker's relay also puts a note, the unheld alert's, behind a `dispatch` that answered `PayloadMissing`." So
  do the look and the relay behind a step.
- 660: "Now: of six variants, and a seventh is such a change." `Alert` has seven variants, and `AlertKind` keeps six.
- 660: "On a root with no such operation the read costs, each period and twice a `tod status`: a page of each source's pending
  events; for each bound task one read of it and one paged read of its operations; a note's read for each of those stored
  `Intended` or `Dispatched`; in the loop, a read of the source index." Each bound task adds that paged scan and its loads.
