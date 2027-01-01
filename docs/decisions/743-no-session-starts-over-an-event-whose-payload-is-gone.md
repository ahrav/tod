# No session starts over an event whose payload is gone
Area: Kernel verbs

The kernel refuses a step over a lost payload with `PayloadMissing`, by entry 384. The task then took a grant at each
lease's end, and each grant paid a session. Now the first grant finds the loss, one alert names the event, and the worker
passes the task by until the payload is back. In this entry *needed* means: `Pending`, bound to the task, with no
correlation id. The findings 504, 507 and 508 of the outside seat are its ground.

**The look.** `Worker::prepare` calls `Kernel::payloads_stand` with the wake context's pending events, ahead of the run's id.
It reads the payload of each needed event by `payload_stands`. A missing one raises the alert below and ends the start
`NotStarted`: no run entry, no session, no model call. A failed read ends the start as `Unavailable` and is no loss.
A wait's completion is left out: a session can make its step without it, and entry 384 leaves a lost one pending.

**The note.** `Alert::EventUnheld { task, onset, event }` has the kind, the code 6 and the text of `OperationUnheld`, since an
operator's state is one: work that waits for a payload. Its onset is the event's `created_at`, and the digest's third field
is the event id's 16 bytes. The raise is that of entry 660: the text's blob, then the note under `Expect::Absent`, and no
write where the note stands. The relay makes the same call behind a step refused with `PayloadMissing`, for the events that
the step lists, since a payload can go behind the look. A failed raise is dropped, and the next grant's look raises it.

**The pass.** Ahead of a claim the worker asks a listed task with `grants_since_step` above 0 for a needed event whose note
stands and whose payload is missing. It passes such a task by with no grant and no write, and a full page of them does not
end the walk. A failed read ends the claims of that pass. The count stays at the grants that were given: a count raised to
the restart bound would hold the task in its rest behind the payload's return.

**The readers.** `Kernel::unheld_of_task` lists those same events behind the task's operations, so `tod status`,
`Kernel::unheld_alerts` and the health document follow. The line reads `reason=payload_missing event=<id>` ahead of `cancel=`.
Two ways end it: a repeat of the delivery with the same bytes (entry 407), and `tod cancel` of the task.

**Limits.**

- Each walk reads, for each task that it passes by, its pending events, their notes and each lost payload once more.
- A payload that goes between the look and the step costs that one session.
- Bytes of another hash count as missing, by entry 384. The file adapter answers a port error for them, which is a failed
  read: in the service such a task starts no session and has no such note, and it is granted at each lease's end as before,
  up to the restart bound and its alert.
- The read of the unheld alerts keeps its page, the first 64 pending events of a source.
- A page of pending events whose tasks are passed by can end its source's read in a seeking pass; the next pass reads on.
- A start makes two port calls more for each needed event, and a claim of a task granted before makes one page read and a
  note's read for each. So each count of such calls in entries 473, 500 and 528 grows by them. The simulation's `PER_WAKE`
  and `PER_GRANT` keep their values: over the seeds 0 to 39,999 of its three worker cases no run fails, and the least room
  under the liveness bound is 24 port calls, where it was 34.

**The sentences this ends.** Each keeps its bytes where it stands.

- 384: "On a run's road nothing is added: a refused step or registration reaches the worker's caller as
  `Some(PayloadMissing)` in `Turn.refused`, and the relay tells the run `Invalid`." Behind a step the relay also raises a note.
- 384: "The first deployment's fixed peer registers no wait and makes no tool call, so with it the guard runs at a step's
  handled list alone." It also runs at the look, ahead of each session.
- 392: "A turn that the kernel refused for a payload the blob store does not hold prints no line yet." `tod status` prints one
  for a step's turn over a needed event, as it does for an effect's by entry 660. A registration's turn prints none.
- 660: "A step or a registration refused for an event's payload raises nothing here." It stands for a registration.
- 660: "A line for `lost` and for the turn of a step or a registration stays left." It stands for `lost` and a registration.
- 660: "Now: the worker's relay also puts a note, the unheld alert's, behind a `dispatch` that answered `PayloadMissing`." The
  look and the relay behind a refused step put it too.
- 660: "Now: of six variants, and a seventh is such a change." `Alert` has seven variants, and `AlertKind` keeps six.
- 660: "On a root with no such operation the read costs, each period and twice a `tod status`: a page of each source's pending
  events; for each bound task one read of it and one paged read of its operations; a note's read for each of those stored
  `Intended` or `Dispatched`; in the loop, a read of the source index." Each bound task adds a paged read of its pending
  events and a note's read for each needed one.
