# A killed run is finished from the task's own rows
Area: Triage

Decisions B17, B19 and B22 of the specification in issue 517. The course keeps no state between wakes. A run that was
killed at any commit is taken up by a fresh run from the wake context and from three host reads of the task's own records.
Ticket 522 brought read (a), the typed delivery. This ticket brings the other two, `intended` and `replayed` in
`crates/tod/src/triage/inputs.rs`.

| Read | What it gives | Bound |
|---|---|---|
| (c) | the stored payload of the task's own `Intended` judgment, with the operation's id; none for every other operation | `JUDGMENT_BYTES_MAX`, 32,768 bytes |
| (d) | the replay's outcome: an exit code with the ids of its job and its completion event; "untyped"; or nothing, where the task holds no `Completed` wait | `RESULT_LINE_MAX`, 16 bytes |

**Both call the shared check ahead of any blob access.** `owns` judges that the row names the task and stands in the
task's compartment. Each blob is read under the task's own compartment. Neither read commits.

**Read (c)** lists the task's operations by their index and takes the first that stands `Intended`. It gives the payload
only where the row's id is one of the two ids that the task's judgments have at the row's destination. A row bound for the
owner gives none: the kernel stores its own envelope there, and a request with those bytes would be wrapped again.

Reads (c) and (d) each list one page of two rows, the operations and the waits. A row past the second is not read. The
task's judgments have two ids and a task makes one tool call, so its own rows fit the page.

**Read (d)** gives an exit code only where exactly one event carries the wait's correlation id, names the task, stands in
its compartment and is `Handled`, and where its line types. Every other case with a `Completed` wait is "untyped", and no
blob of a foreign event is read. A read that a store fails is an error of the launch, as it is for read (a), and gives none
of the three values. So a result line that its store refuses for good keeps the task from ending, also behind a stored
judgment. The two values "untyped" and "nothing" stay apart because the course treats them
apart. An untyped result was read, so the task is judged without a reproduction. A result that was not read ends the run,
and the next launch reads again.

**The scan of read (d) has no bound.** The store has no link from a settled wait to its completion event, so the read scans
the event rows. Each launch of a task with a `Completed` wait makes the scan, also where a stored judgment decides the wake
and the course uses no result. An index would be a changed stored form. A deployment measures the scan at a pilot's size.

**A job's log does not take the place of read (d).** The sandbox port's `log` returns the job's own output, and the exit is
the payload of the completion's arrival, which no run request reads. A reproduction typed from the log would take its exit
from bytes that the replayed build writes. The log is also refused once the instance has ended.

**The arms that finish a killed run.** At a wake with no open wait, the first operation in the context's order that is not
`Confirmed` decides:

| The task's own operation | Move |
|---|---|
| `Intended`, with the bytes of read (c) for that id, and their hash is the row's | the same kind is requested again with those bytes, as read |
| `Intended`, with no such bytes | the run ends with no step |
| `Dispatched` | the same kind is requested with an empty payload |

The course compares the bytes with the `payload_hash` of the row in the wake context, and refuses bytes past
`JUDGMENT_BYTES_MAX` and a row bound for the owner, whose hash the context blanks. The kernel would store the hash of other
bytes over the row's. The compare is with the context's row and not with a later state of the store.

Behind an answer that reads `Confirmed` the course finishes the task and lists the context's pending events. `Failed` and `Unknown`, and an
operation outside the two ids, end the run ahead of these rows.

**Why the stored bytes.** The kernel replaces the payload of an `Intended` row with the bytes of the request and, while the
row has store versions left for a send, refuses no request for a difference. A fresh session could choose another act, and the kernel refuses a finish while a second operation is not
`Confirmed`. So the stored judgment is sent again as it stands, with no session. The kernel reads no byte of a request
over a row past `Intended` and sends the stored bytes, so the payload there is empty.

**What a restart pays,** for a task whose first session asks a replay: no session where the task's own judgment stands, one
where its wait stands and no judgment, and two otherwise.

**`Snapshot` holds the three reads.** `launch` in `crates/tod/src/triage/session.rs` returns it, and `Triage::new` takes a
`Snapshot` or an `Inputs`, which stands for a task with neither a stored judgment nor a replay.
`522-host-code-reads-the-task-s-one-delivery-and-a-session-is-han.md` says "`Inputs` is an alias of `Option<Delivered>`,
where `None` is a delivery that the course cannot use. The next ticket joins two more reads to it, and the two signatures
that take it then keep their lines." The first sentence stands. The second ends: a type of its own holds the joined reads,
so the unit rows that build an `Inputs` keep their lines.

The fields `intended` and `replay` are visible inside the module `triage` alone, and a caller outside it reads them by the
methods of the same names. So a `Snapshot` that such a caller holds has either value from the reads of a launch alone. The
wake context holds neither the completion event nor the exit code, so a caller that could set them could have a report
state a run that no record holds. The course keeps its compares: a `Snapshot` of another task, or one read ahead of a
change of a row, can still reach it. The field `delivered` is public, and a caller can build one. The course checks its
event, its finding and its bundle, and takes the delivery's key and payload hash as they are.

**The course derives a bundle's finding again.** At a wake with no open wait and no operation of the task it compares the
bundle's `finding` with the finding that the build, the seed and the invariant give, beside the compare with the finding
that the task serves, and ends the run where either differs. `typed` compares the same where host code reads the delivery.
The fields of `Bundle` are public, so a caller of `Triage::new` could else report one failure under the finding of
another. The campaign's lead ruled this row on 26 December 2026.

**The kill sweep's fault.** The case `a_kill_at_each_commit_ends_in_the_unkilled_runs_records` stops the worker's store
handle ahead of each commit of the unkilled run and keeps every other port. That is a crash at a commit boundary. It is no
power loss, no torn write and no failed read, and it stops no port call behind a landed commit. Two further legs reach the
states that this kill alone does not. One stops the handle inside the sandbox's submit, ahead of the job. The other drops
the one write behind the mark that stores `Dispatched`, so the fresh worker meets that row with no write at the
destination.

The fresh worker starts one millisecond past the lease's expiry where the task holds a lease. That is ahead of the wait's deadline, with the call's
instance live. A restart behind the deadline can settle the wait with no result, and the report then states no
reproduction. No leg holds that case.

**What the sweep does not reach.** Each is a limit of what this case observes.

- It kills the first worker of each world once, and no leg stops the fresh worker's store handle. The landed case
  `acceptance::p3::fresh_worker_finishes_from_the_record` holds two kills in one run for the kernel under a scripted peer,
  and not for the triage course.
- It pushes the job's result at an idle pass and once in each world, so no site lies in a run that takes the result in
  ahead of its park. The case `a_completion_taken_in_ahead_of_the_park_is_used_once` holds that timing with no kill.
- Its script ends in `new`, so the one stored judgment that it recovers is a `report`. The unit row
  `an_unsettled_judgment_is_requested_again_under_its_own_kind_with_its_bytes_where_intended` holds both kinds.

**The sentences of ticket 522 that this decision ends,** from
`522-the-peer-s-loop-takes-a-course-and-the-triage-course-is-a-ma.md`, which keeps its bytes:

- The row W5: "an operation outside the task's two derived ids, or one that is not `Confirmed`", with the move `Exit`. It
  stands for an operation outside the two ids, and for `Failed` and `Unknown`.
- "An operation of the task that is not `Confirmed` ends each run with no step." It stands for `Failed` and `Unknown`, and
  for each run whose launch read no bytes for an `Intended` row.
- "It compares the bundle's `finding` alone. That the build, the seed and the invariant derive that finding is checked
  where host code types the delivery, in `typed`, and not again here." The course now checks both.

`522-host-code-reads-the-task-s-one-delivery-and-a-session-is-han.md` keeps its bytes too, and four of its sentences end
or narrow:

- "`delivered` in `crates/tod/src/triage/inputs.rs` is that read, and it commits nothing." The second half stands. The read
  is now `arrived` in that file. `snapshot` reads the task's row once and calls `arrived`, `intended` and `replayed`.
  `delivered` stands under `cfg(test)` and gives that member of a `Snapshot`.
- "`launch` in `crates/tod/src/triage/session.rs` makes the read, calls `session::launch` with the bytes of
  `crates/tod/goal/triage.md` as the prompt, and returns the peer's words with the inputs for the course." It now makes the
  three reads and returns the words with a `Snapshot`.
- "The course uses them only where the wake context's pending events are exactly the one event that the inputs typed." It
  stands for the typed delivery and for the replay's outcome. The bytes of read (c) are used ahead of that compare, under
  the conditions above, and with any count of pending events.
- "A finish behind a judgment of the same run lists that one event." It stands for a judgment that the run's own session
  or a host rule gave. Behind a stored judgment that the run sent again, the finish lists every pending event of the
  context, as row W2 does.
