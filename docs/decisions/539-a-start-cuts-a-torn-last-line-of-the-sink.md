# A start cuts a torn last line of the sink
Area: File destination

A kill inside the sink's append can leave a last line with no line end. The file destination then answers `Unavailable`
to every `deliver` whose key stands on no complete line, so one kill ended every later report. From this change a start
cuts that partial line.

- **The function.** `FileDestination::repair` opens the file as `open` does and takes the file's exclusive lock. Where
  the last byte is no line end, it cuts the file back to the end of its last complete line and syncs the data. It holds
  the lock across the read, the cut and the sync. An empty file and a file of complete lines keep every byte, and a file
  of one partial line becomes empty. It reads back from the end in pieces of 4,096 bytes, so a sound file costs one read
  whatever its length. Its failures are the errors of `open` and the new variant `OpenError::Unrepaired`, whose cause
  names the step that failed: the lock call, the read of the length or of the last line, the cut, the sync behind the cut
  or the release of the lock. A failed sync or release can stand behind a cut that was made.
- **The one call.** The set-up that a start runs calls it, behind the admission of the sink and ahead of
  `FileDestination::open`, on the path of the admitted descriptor. A sink that the set-up refuses keeps its bytes. A
  repair that fails ends the start `unhealthy` with the reason `sink`.
- **A held lock is a failure.** `repair` asks for the lock once and does not wait. The root's lock and the data
  directory's lease keep every other process of Tod off the sink at a start, and a start that waited would stand at
  `starting` with no line that names the sink. The refusal ends with "another open of the file holds its lock", and its
  kind is `WouldBlock`. A failed step keeps the kind of its own error, so the kind alone does not prove a held lock. A
  killed holder's last reference to a descriptor can outlive its exit for a moment. Such a start is refused with the
  sink's bytes kept, and the next one goes on.
- **The status word cuts nothing.** `tod status` judges a stopped root through the same checks and opens the sink with no
  repair. `open`, `deliver` and `lookup` keep their behavior.

The cut is safe by the sink's own order. A receipt returns only behind the sync of a whole line, so no operation was
confirmed on a torn line. An operation whose row stands `Dispatched` is looked up and sent again under its id at its
next dispatch, and one line a key holds.

The commands `load concurrent` and `drill` run the same set-up over roots that they make new, so the repair finds an
empty sink.

## The limits

- **A tail torn in a running process,** by a write that a full volume cut, waits for the next start. Until then every
  `deliver` whose key stands on no complete line answers `Unavailable`. The operation of that write is stored `Unknown`,
  which the ledger never sends again. Where the commit of that outcome fails too, the row stays `Dispatched` and is sent
  again behind the next start.
- **The repair judges the last byte alone.** A power cut can leave a damaged line that ends in a line end, and the repair
  keeps it. The service claims nothing for a power cut (`216-the-limits-of-the-service-and-its-loop.md`).
- **An earlier build on a torn root** starts, lists the complete lines and refuses each new line, as before this change.
- **A cut whose sync failed** refuses its start. The next start finds complete lines and syncs nothing, so the contract's
  clause that every sync has succeeded does not hold behind such a failure. One receipt can rest on that clause: that of
  a whole line whose appender stopped ahead of its sync, which a later call finds and syncs (entry 62, "the found-line
  sync shows nothing for data whose own sync failed"). The failed sync leaves the line's durability unknown. Bytes
  that reached stable storage survive eviction; bytes held only in cache can be lost.
- **The repair compares no stored receipt with the sink and reports no cut.** A sink that something outside Tod cut
  inside a confirmed line loses the rest of that line at the next start. The contract leaves that state out.
- **What no case observes.** The unit cases hand `repair_synced`, the body of `repair`, a lock call or a sync of their
  own. They show one sync, at the cut length and under the lock, the failed sync as the named answer, a second repair of
  the same file that syncs nothing, and a line that its writer finished right ahead of the lock, which keeps its bytes. A
  unit case of the set-up checks that the pin is the only descriptor for the sink when repair receives its path; it
  shows nothing of a sink whose name is swapped during a start. The kill case uses Linux `prlimit` to leave room for
  only the second line's key prefix. The file adapter writes that prefix. Its attempt to write the rest raises
  `SIGXFSZ`, whose default action ends the child inside `deliver`. This case shows nothing for a power cut.
  These are checked by reading the code: that `repair` syncs the file's data,
  a lock that fails for another reason than a holder, a killed holder's lock that outlives its exit, a failed read or
  cut, a failed release, and a kill inside the repair.

## The sentence this narrows

The contract of `FileDestination` in `crates/tod-destination-file/src/lib.rs` says: "The contract asks this of its
callers: every handle opens the same file, which stays in place, untruncated and unrewritten while it serves as the
store; every other writer takes the same file lock across its check and its append and follows the same line and key
rule; the file's maker makes the file's directory entry durable; the file requires a filesystem where a failed write
leaves the file's length unchanged; the filesystem's data sync reaches stable storage and its file lock excludes across
open files; and every sync of the file has succeeded, since a sync that succeeds after a failed one leaves the failed
data's durability unknown."

The words "untruncated and unrewritten while it serves as the store" now bind a running process. A start may cut a
partial last line ahead of its first handle of the adapter. The rest of the sentence stands. The same rule stands in
`62-the-file-destination-holds-one-line-for-each-key.md` ("which stays in place, untruncated and unrewritten while it
serves as the store") and is narrowed there too.

The specification of this change (section 2.15 of `docs/properties/triage-agent-deployment.md` at commit
`6619c4b349060d1135be9d1c14e6a611c45ed811`) has a start call the repair "while the process holds no handle of the sink".
The set-up admits the sink through a read handle first and gives the adapter that handle's path, so the words are read
as: while no handle of the adapter stands on the file.

## The texts this ends

Each quoted text keeps its bytes where it stands.

- `216-the-file-destination-is-the-service-s-sink.md`: "every start opens it with `FileDestination::open`, with no repair
  and no new constructor". A start now repairs ahead of that open. No constructor is added.
- `62-the-file-destination-holds-one-line-for-each-key.md`: "the adapter then answers as follows and repairs nothing"
  holds for `deliver` and `lookup`, and "A torn-tail repair and the refusal of a foreign line wait for the first process
  kill at a destination" now holds for the refusal alone. Its list of the variants of `OpenError` gains `Unrepaired`.
- `222-what-kill-after-accept-claims-and-what-it-leaves-to-the-seal.md`: "a kill that leaves a partial last line, which
  the sink does not repair, is not played." A start now repairs that line. The drill still does not play the kill.
- `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`: "The body of the set-up's open of a built root is
  the public function `setup::judge`". That body is now the private `judge_with`, which `judge` calls with no repair and
  the set-up's open with the repair. "The word leaves out three steps that a start takes beside the judgment": the repair
  is a fourth, so a repair that fails refuses a start that the status word passes.

These entries describe `setup::judge` or the sink's open in a start, and what they say of the checks stands. A start now
runs `judge_with`, with the repair behind the spool's open and ahead of the sink's:
`216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`, `219-health-reports-producer-failures.md`,
`222-the-file-destination-s-hooked-form-what-it-records-and-where.md`,
`304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`,
`367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`,
`370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`,
`386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md` and
`482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md`.
