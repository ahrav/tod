# A start cuts a torn last line of the sink
Area: File destination

A kill inside the sink's append can leave a last line with no line end. The file destination then answers every other
`deliver` with `Unavailable`, so one kill ended every later report. From this change a start cuts that partial line.

- **The function.** `FileDestination::repair` opens the file as `open` does and takes the file's exclusive lock. Where
  the last byte is no line end, it cuts the file back to the end of its last complete line and syncs the data. It holds
  the lock across the read, the cut and the sync. An empty file and a file of complete lines keep every byte, and a file
  of one partial line becomes empty. It reads back from the end in pieces of 4,096 bytes, so a sound file costs one read.
- **The one call.** The set-up that a start runs calls it, behind the admission of the sink and ahead of
  `FileDestination::open`, on the path of the admitted descriptor. A sink that the set-up refuses keeps its bytes. A
  repair that fails ends the start `unhealthy` with the reason `sink`.
- **The status word cuts nothing.** `tod status` judges a stopped root through the same checks and opens the sink with no
  repair. `open`, `deliver` and `lookup` keep their behavior.

The cut is safe by the sink's own order. A receipt returns only behind the sync of a whole line, so no operation was
confirmed on a torn line. An operation whose row stands `Dispatched` is looked up and sent again under its id at its
next dispatch, and one line a key holds.

A tail torn in a running process, by a write that a full volume cut, waits for the next start. Until then every other
`deliver` answers `Unavailable`. The operation of that write is stored `Unknown`, which the ledger never sends again.

The commands `load` and `drill` run the same set-up over roots that they make new, so the repair finds an empty sink.

## The sentence this narrows

The contract of `FileDestination` in `crates/tod-destination-file/src/lib.rs` says: "The contract asks this of its
callers: every handle opens the same file, which stays in place, untruncated and unrewritten while it serves as the
store; every other writer takes the same file lock across its check and its append and follows the same line and key
rule; the file's maker makes the file's directory entry durable; the file requires a filesystem where a failed write
leaves the file's length unchanged; the filesystem's data sync reaches stable storage and its file lock excludes across
open files; and every sync of the file has succeeded, since a sync that succeeds after a failed one leaves the failed
data's durability unknown."

"Untruncated while it serves as the store" now binds a running process. A start may cut a partial last line ahead of its
first handle of the adapter. The rest of the sentence stands.

Issue 533 says that a start calls the repair "while the process holds no handle of the sink". The set-up admits the sink
through a read handle first and gives the adapter that handle's path, so the words are read as: while no handle of the
adapter stands on the file.

## The texts this ends

Each quoted text keeps its bytes where it stands.

- `216-the-file-destination-is-the-service-s-sink.md`: "every start opens it with `FileDestination::open`, with no repair
  and no new constructor". A start now repairs ahead of that open. No constructor is added.
- `62-the-file-destination-holds-one-line-for-each-key.md`: "A torn-tail repair and the refusal of a foreign line wait
  for the first process kill at a destination." The repair stands from this change, and the refusal still waits.
