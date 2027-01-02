# A handle's first use empties a log that holds bytes
Area: Local blob store

Under `Full`, a handle's first put into a compartment runs one step behind the root's sync and the comparison of
the root's handle with the root's path, and ahead of its first probe. The handle opens the compartment's log by
its name, as before, and reads one byte at the log's start through that descriptor, a buffered read. Where it
reads no byte, the handle syncs
the log, as before, and the first use goes on: it prepares no statement and takes no lock of the engine. Where the
log holds bytes, the handle runs one truncating checkpoint on the compartment's connection, the statement
`PRAGMA main.wal_checkpoint(TRUNCATE)`, steps the statement to its end, and goes on only where that ends with no
error and the answer's one row reads 0, 0 and 0: no busy
lock, and a log of no frames. The engine gives that answer to this statement only where the log holds no frame
left to copy and the log is truncated to no bytes (`sqlite3.c` 69315 to 69338 of SQLite 3.54.1, the engine that
the workspace's binding compiles in; the columns at 71356 to 71360 and 104484 to 104488). Where frames were left
to copy, this statement copied them and synced the file through the connection's own descriptor before the engine
stored the copied count (69256 to 69291). Where the index marks every frame as copied, by a peer's checkpoint,
this statement copies nothing and syncs nothing (69176), and the rows rest on that peer's sync of the file, which the engine
makes before it stores a copied count at the log's end; they then rest on the condition of "Two durability
modes" that every connection that checkpoints the file runs at the store's level. An index that the engine
rebuilt starts its copied count at 0, so this statement then copies and syncs the file again, though the file
holds every frame. Behind that answer the handle
releases the pages of its connection's cache that no statement holds, through the engine's call
`sqlite3_db_release_memory`, which is no statement, reaches no authorizer and sets no setting. With the engine's
built-in page cache its probe then reuses no page cached ahead of the checkpoint and reads the current committed
view: the checkpointed file, or a peer's frames committed since; a page cache that the process installs in place
of the engine's keeps what its own shrink keeps. Then the handle syncs the log
through the descriptor it opened ahead of the checkpoint, which makes the truncation durable, and sets the mark of
the first use behind that sync alone. The step sets no setting of the connection, except that a failure of the
step or of that sync that quarantines the handle turns the connection's checkpoint on close off: its close then
copies no frame and keeps the log, and a later open rebuilds the index and checks each frame. Under `NoSync` the step does not
run, as the log's sync does not, and a `get` runs no step.

The step closes a hole. After a failed sync of a compartment's log inside `COMMIT`, or after any writer that died
without a clean close, the next first connection rebuilds the log's index from the log, and the rows of the last
commits are visible again. A new handle's sync of the log through a new descriptor passes and can cover nothing,
since the kernel can have marked the log's pages clean behind the failed sync, and the handle answered a repeat of
such a row as stored, with no write. A power loss behind that acknowledgement loses a payload that an event row
names, and until that log starts again every payload committed into it stands behind the same hole, since the
engine reads a log as a prefix and stops at the first frame that does not check. With the step, every row visible
at a first use stands in the file behind a sync, with no older log in front of it, within the limits below; a row
committed later stands in the log behind its commit's sync.

The handle can tell a recovered log from a live peer's by nothing it may read: the lock that marks a live peer
stands on the index, which the adapter does not open, and a live peer that only reads can itself have recovered a
dead writer's frames. So the gate is whether the log holds a byte at its start, and a live peer's log that holds
bytes is emptied too.
The engine's answer decides, and the step reads no length again behind the checkpoint, since a peer can commit
between the truncation and such a read. The statement names the main schema, as the admission's statements do;
admission refuses an attached database, so the main file is the connection's one database.

A checkpoint that copies the frames and syncs the file, with no truncation, leaves the log's older valid prefix on
the disk. After a power loss the engine rebuilds the index from that prefix and reads a page from the log's frames
ahead of the file, so the old prefix stands in front of the file's newer pages. A probe built with the workspace's
binding, outside the repository, showed both shapes of it. A writer committed payload A into the log, then a
second transaction, and stayed open; a second connection ran nothing, a full checkpoint or a truncating one; and
the image is the file as it then stands beside the log cut behind A's commit, or beside the emptied log:

| The second transaction | No step, as on the earlier build | A full checkpoint with no truncation | A truncating checkpoint and the empty log |
|---|---|---|---|
| One payload B of 40 bytes beside A alone, on the pages of A | A, and no B | answered 0, 4 and 4. The image holds A and no B: the old prefix hides the file's newer pages, and the image's own next checkpoint writes the older pages over the file | answered 0, 0 and 0. The image holds A and B, and `PRAGMA integrity_check` answers `ok` |
| One payload B of 700 bytes beside 60 payloads that the file held, which grows the file by a page | A and the 60, and no B | answered 0, 6 and 6. The engine refuses the image's first statement as malformed, none of the 60 earlier payloads reads back, and the image stays malformed behind its own next checkpoint | the 62 rows, `ok` |
| 30 payloads of 300 bytes in one transaction beside the same 60 | A and the 60 | answered 0, 24 and 24. Malformed, as the row above | the 91 rows, `ok` |

The middle column is also what the disk can hold while a truncation is not yet durable, which is why the handle
syncs the emptied log before it probes, and it is the first limit below.

The step is busy where the engine cannot take a lock the checkpoint needs, by one of three causes. A peer inside a
write transaction holds the write lock. A peer inside a read holds back the checkpoint's copy of the frames past
its snapshot, every frame where its snapshot is the file alone, and a peer inside a read of the log holds back the
log's restart. For these the engine calls the connection's busy handler, so the statement waits as long as the
connection's busy timeout allows (5 seconds on a connection the store opens itself, the caller's on an adopted
one) and then answers busy 1 with the log's frame counts. A peer's running checkpoint, an automatic one or another
handle's step, holds the checkpoint lock, and so does a peer's recovery of the index (68310 to 68311). For that
lock the engine, as the binding compiles it with no `SQLITE_ENABLE_SETLK_TIMEOUT`, calls no busy handler and
answers at once (71291 to 71303): busy 1 with -1 and -1, which says that the engine read no frame count, so it
copied no frame and tried no sync. The engine gives that answer where it did not get the checkpoint lock, and also where it held that
lock, gave up the write lock after the busy timeout and could not read the index's header beside the writer
(71316 to 71340).

On the answer busy 1 with -1 and -1, and on no other, the handle runs the statement again until the connection's
busy timeout has passed since the step began. It reads that timeout from the connection with
`PRAGMA busy_timeout` behind each such answer, keeps it nowhere and sets none, so an adopted connection keeps its
own and a zero timeout gives the answer at once, after one run of the statement. An engine error of that read is
answered as an engine error of the statement; the handle steps the read to its end too, so an error that the
engine reports behind the read's row is one. Each run prepares the statement anew, and no run starts once the
timeout has passed. A checkpoint that started and ended short, behind a writer or a reader, has waited the busy
timeout inside the engine already, so that answer is busy for the handle with no second run; so no copy, no commit
and no sync is tried twice. The pause between two runs is one named constant, `PAUSE` of 1 millisecond, and the
loop reads a monotonic clock and nothing else: a peer's checkpoint at the engine's default threshold of 1,000
frames writes about 1 MiB with the store's 1 KiB pages and syncs up to twice, so a shorter pause buys runs that
meet the same lock, and a longer one adds up
to its length to a first put behind a checkpoint that has ended. The intake spool waits by the same bound at its `BEGIN IMMEDIATE`,
one step of 100 microseconds between two tries until the connection's busy timeout has passed
(`161-every-checkpoint-a-handle-runs-copies-every-frame-or-none.md`); adapters share no code, so the loop is this
crate's own.

The wait stands since a landed case fails without it.
`acceptance::p1::repeated_payload_stored_once::two_processes_build_one_compartment` starts six pairs of
processes, each pair on a new compartment of its own, and each process puts a payload of 1 MiB first. The first
process's commit passes the engine's checkpoint threshold, and its connection runs an automatic checkpoint; the
second process's first use finds a log that holds bytes and meets the checkpoint lock. A build outside the
repository without the wait, run once at each of the seeds 0 to 35 on one host, failed that case in 23 of the 36
runs; the seed draws no part of the race's timing, and in the failing run whose message was read a racer's first
put answered `Unavailable`. The other form,
a step that answers busy at once beside a peer's checkpoint and an edit of that case so that a racer puts again,
changes an assertion of a judged file, and two workers that start on one compartment at once would then see
`Unavailable` at a first put.

The bound, as a caller meets it. `PRAGMA busy_timeout` answers 0 for a connection that carries a busy handler of
the caller's own; on such a connection the engine's waits follow that handler and the wait at a peer's checkpoint
ends at once. The clock bounds the start of a run: a run that begins inside the timeout and gets the checkpoint
lock can wait the engine's timeout once more for a writer or a reader, so the step can hold the handle's lock for
about twice the busy timeout in its waits, and a first put of a new payload can wait the timeout once more at its
`BEGIN IMMEDIATE` behind the step. On a connection whose waits come from a busy timeout, a caller meets each of the
three causes after about that timeout and after at most about twice it.

A step that is still busy then answers `Unavailable` with the detail of a busy error at the step,
`empty the compartment's log failed: busy error, code 5`, leaves the handle usable with no fault, and leaves the
mark unset. The mark is the one mark of the first use, so the next put into the compartment through the handle
runs the first use again: the root's sync, its comparison with the root's path, and then the step. A second mark
for the root's sync would save one sync of a directory behind a busy step and add a field to the handle's
compartment. An engine error of the statement whose class is busy is the same answer, with the engine's own code
in its detail, such as code 6 where a peer of a shared cache stands inside a transaction. A busy step has
acknowledged nothing. A busy step can have written the file. A pass that copies any frame syncs the log first,
and it syncs the file only where its copy reaches the log's live end. Beside a reader at the log's end the engine
copies every frame and syncs the file under both locks, and then answers busy at the log's restart. Beside a
writer the pass falls back to a passive one under the checkpoint lock alone: it copies and syncs the file wherever
it reaches the log's end, and ends short, with the file unsynced, where a reader's mark or a commit stops it. A busy
step runs no sync of the handle's own. The step that runs next copies what is left, which can be nothing, and a failed sync of
either run is an error of the statement and quarantines. The first limit below says what that state means under
a power loss.

Every other failure of the step quarantines, as a failed sync of the log does: the put answers `Unavailable`, the
handle's fault is set, and every later put is refused ahead of any engine call. That covers an engine error of the
statement that is not busy (an interrupt, an error of the checkpoint's own writes or syncs, a statement that an
authorizer denies), at the statement's row or at the step that ends the statement, an answer that is not busy and
does not read 0, 0 and 0, and a statement that returns no row,
as one that an authorizer ignores does. The engine reports an interrupt behind the row where the interrupt is
raised while the statement is active and its row is out (`sqlite3.c` 97235). The handle then quarantines though
the checkpoint has run, with the mark unset and the checkpoint on close off. Where that row read 0, 0 and 0 the
log is empty and the handle has not synced it, so the first limit's window stays open until a later first use,
which reads no byte there, syncs the log. An interrupt raised while no statement of the connection is active, the
pause between two runs included, is cleared by the engine where the next statement is prepared (187594 to
187597), and the step goes on as though none came.
The fault's step is a new value of the public field `Fault::step`,
`empty the compartment's log`, which names a step and no path. A failed open of the log, a failed read of its
first byte and a failed sync of it keep the step `sync the compartment's log`. A failure of the statement behind its
copy leaves the file ahead of the log, as the first limit states, and a caller takes a fault at the step in the
arm "A compartment" of decision 192, as the table below reads it.

On an adopted connection the step runs the checkpoint statement and, behind each answer of a peer's checkpoint, a
read of the busy timeout, and behind an answer of 0, 0 and 0 it releases the connection's unpinned cached pages
through the engine's call, which no authorizer sees. It sets no setting behind a step that passed or was busy: the caller's checkpoint settings, its automatic checkpoint's
threshold and its checkpoint on close among them, read as the caller set them behind a step that passed, and the
caller's busy timeout or busy handler decides the waits. Behind a failure that quarantines, the checkpoint on close
reads as off. An authorizer that refuses or ignores the statement fails
the step and quarantines the handle.

What changes for a caller:

- A handle's first put into a compartment under `Full`, beside a log that holds bytes, takes the engine's
  checkpoint lock and write lock once and waits for readers, whether the put is a repeat or a new
  payload. Where the step stays busy, the put answers `Unavailable` and the handle stays usable. The earlier build
  answered a first repeat there `Ok` with no lock.
- Behind a busy step the first use has not ended: the next put into the compartment runs the root's sync and its
  comparison again, and then the step.
- A step that answers 0, 0 and 0 pays, under the checkpoint lock and the write lock, the copy of the log's frames
  that the index has not marked as copied (about 1 MiB at the engine's default threshold of 1,000 frames with the
  store's 1 KiB pages, more on an admitted file of larger pages, or the largest transaction; a live log that a
  reader held back past the threshold, and a log that an earlier run retained, have no bound, which is the
  admission bound below) and up to two
  syncs of files, the engine's of the log and of the file; the engine's first sync through the connection's log
  descriptor can also sync the root directory. Behind the engine's locks the handle syncs the emptied log under
  the handle's lock alone, which makes three syncs of files. A live peer's next commit starts its log again, with
  one sync of the log's header, and the commits behind the step, the handle's and each peer's, grow the emptied
  log again where the earlier build wrote inside the length the log kept.
- While the step holds the write lock, through its wait for a reader, the copy and the engine's syncs, every
  other writer of the compartment waits at its `BEGIN IMMEDIATE` and answers `Unavailable` where its own busy
  timeout passes first. The earlier build held no writer behind a reader at a first use.
- The step rewrites the log index's header where it truncates the log, even where it copied no frame, so each
  other connection with a pager of its own drops its page cache at its next read transaction, as it does behind
  a commit, and reloads the pages it reads again, which the operating system's cache can serve; a reader inside a
  snapshot of the file alone keeps its cache until that transaction ends. The handle's own connection, and a
  connection of its shared cache, lose their unpinned cached pages through the handle's release.
- The handle's lock is held through the step, so a step that waits delays the handle's calls in its other
  compartments, as a `BEGIN IMMEDIATE` that waits does, for up to about twice the connection's busy timeout in
  its waits, beside the copy and its syncs, which the timeout does not bound; a first put of a new payload can
  wait the timeout once more at its `BEGIN IMMEDIATE`.
- Behind an accepted checkpoint the handle makes one more call of the engine, `sqlite3_db_release_memory`, which
  walks the connection's cache and frees each page no statement holds; the probe and the reads behind it load each
  page they touch again, from the operating system's cache or the disk. It runs once a compartment a handle.
- Beside an empty log, behind the first use, under `NoSync` and for every `get`, the calls, the locks and the
  syncs are the earlier ones, with one read of one byte more at a first use under `Full`.

The figures of this list come from the engine's code and its default threshold. No measure of the repository
reaches a first use beside a log that holds bytes.

The lead's rulings of 16 December on the review panel's findings narrow four sentences of the ticket's Scope, and
the step reads them so:

- Scope item 1, "The handle opens the log by its name, as today, and reads the log's length through that
  descriptor" and "Where the length is 0": the handle reads one byte at the log's start through that descriptor,
  and no byte stands for a length of 0 (finding C41 of the first round).
- Scope item 4, "with one metadata read more at a first use under the full mode": one read of one byte more.
- Scope item 1, "The step sets no setting of the connection": it holds for a step that passed or was busy.
  Behind a failure of the step, or of the emptied log's sync, that quarantines the handle, the connection's
  checkpoint on close reads as off (finding C40 of the first round, C9 of the second), and the wrong build of
  Scope item 7 that sets a checkpoint setting is a wrong build behind a step that passed alone.
- Scope item 4, "for every `get`, the calls, the locks and the syncs are the landed ones": admission, at a lazy
  open and at `adopt`, a first `get`'s open among them, runs one more statement behind its checks,
  `PRAGMA main.wal_checkpoint(NOOP)`. It skips the checkpoint lock on a valid log index and copies no frames into
  the database. If the index header cannot be read consistently, SQLite tries to take the writer lock to reread it
  and acquires recovery locks if it must rebuild the index (`sqlite3.c` 69654 to 69685 and 68310 to 68311).
  Where the engine holds the log read-only, as it does where a peer writer made the log at 0400
  ahead of its mode's repair, the statement answers `SQLITE_READONLY` (`sqlite3.c` 71284), and admission refuses
  the connection at the step "check that the connection writes" with the handle usable, so the next call opens the
  compartment again (finding C43 of the first round).

Six limits stay.

1. The file ahead of the log. A power loss, or a kill inside the step followed by a reboot of the host, or a kill
   of the file's last connection where the kernel has dropped a page of the log that the failed sync left clean,
   between the checkpoint's first write to the file and the sync of the emptied log, beside a log that no passed
   sync covered,
   can leave the lost rows gone again or, where the lost commit grew the file, the whole compartment unreadable
   until a restore, as the middle column of the table above shows. The deployment keeps no copy of a store. The
   handle has acknowledged nothing on the step by then. Where the step ends in one call, that window is the inside
   of the call. A step that is busy behind its copy leaves that state standing until a later step empties the log
   or a writer starts the log again, and a handle that puts no more into the compartment leaves it so. The earlier
   build has this exposure from the engine's own checkpoint of a recovered log until the log next starts again,
   and has none while that log stays below the automatic checkpoint threshold and its connections stay open;
   beside such a log the step is worse than the earlier build, since it brings the copy forward to the first put.
   A frame that the page cache dropped behind the failed sync is copied unchecked, since the step checks no frame:
   the engine checks a frame's checksum when it rebuilds the index and not again when it copies the frame, so a
   clean page of the log that the kernel dropped between the two is read back from the disk and copied into the
   file, and the handle's probe, behind the release of the connection's cached pages, compares the payload it is
   asked for in the current committed view and no other row; a page that another connection of a shared cache
   holds stays cached. Damage to a frame behind a sync that passed, which the engine reads back with no check of
   its checksum while the index stands, is copied into the file over the page's earlier copy in the same way, as
   the earlier build's own checkpoints copy it. The form that avoids the
   first of these, a rewrite of the log's frames in place, is not taken, for the reasons below. A checkpoint that
   fails after its copy began (a failed write or sync of the file, or a failed truncation of the log) quarantines
   the handle and leaves the file ahead of the log after `put` returns, until a later first use empties the log.
   A second handle whose first use comes while a peer's step truncates the log reads one byte at the log's start
   through its own descriptor. On XFS a buffered read waits for a truncation in flight, which holds the file's
   I/O lock through its transaction, so the sync that follows covers the truncation; a read of the length from the
   file's metadata waits for nothing, since XFS shows a file's new length ahead of its transaction. This rests on
   the decision panel's reading of the source of Linux 6.18 at XFS and is unmeasured; on another file system it
   rests on that system's order of a truncation and a read.
2. An index rebuilt while the handle is open, by a peer killed inside its write of the index's header: frames can
   become visible behind a first use that the handle has already made. A process killed inside the engine's reset
   of the log's header, behind the published header and ahead of the cleared copied count, beside a live peer,
   leaves a stale copied count that later readers and checkpoints take as copied, and no answer of the step tells
   it; the earlier build reaches the same window at every restart of the log by a writer.
3. The second and third limits of "Two durability modes" stand, with its condition on other connections. A busy
   step's pass, passive beside a writer or stopped at a reader's mark, is one more pass that can end before the
   log's live end. The step is itself a later checkpoint in the sense of the second limit and truncates the log at
   once: pages of an earlier short pass whose writeback failed are then on no disk and in no log at this first
   use, where the earlier build kept their frames in the log until the engine reused it. Where a peer at
   `synchronous=OFF` completed the copy, the step's answer rests on no sync of the file; a peer at `NORMAL` that
   completes the copy to the log's live end syncs the file, and its commits still skip the log's sync.
4. Other connections. A handle of an older build and another program run no step, and a `get` answers recovered
   rows with no sync; a `get` acknowledges no intake.
5. The evidence. No case observes a sync, a page that the kernel marked clean or a power loss. A device-mapper
   error target or a fault-injecting file system would; the crate has neither. The images take the file and the
   log as the running kernel shows them behind the put: they assume that every page the checkpoint wrote and the
   log's truncation reached the disk, so a case finds a copy that never happened and models no copy or
   truncation that the disk lost. No case kills a process inside the step. With the kernel running, the next
   first use under `Full` after such a kill decides by the length it reads then: 0 bytes, where the engine had
   truncated the log and no peer wrote since, and it syncs the log; or bytes, and it checkpoints again, from the
   log's start where the engine rebuilds the index, and past the copied count where a peer kept the index, which
   can already mark every frame.
6. A failed sync of the emptied log. The handle is quarantined and has acknowledged nothing. A later handle reads a
   log of 0 bytes and runs no step; that its own sync of the log then fails rests on the file system, which stops
   after a failed commit of its journal, and on no act of the adapter. A handle quarantined at another step, a
   failed `COMMIT` among them, keeps its connection's checkpoint on close until a ticket of the stores' next cycle
   gives every quarantine that rule.

Two neighbouring findings stay with later work. The admission bound (admission lets the engine recover a retained
log before any frame bound) lies in the checks of a compartment's file, and the step does not move the point
where the engine recovers; it now prices the step, since a log with no bound is a copy with no bound under the
write lock, and it follows as a ticket of its own. The log opened by name, links followed, is the line the step
keeps, and the descriptor it opens now also gives the byte that gates the step; closing it turns the landed
case of a failing log sync red, which needs the link, so it takes a decision of its own.

The forms weighed. A checkpoint at every first use takes the write lock on every first repeat and prepares a
statement where a case of the batch put's branch asserts that a batch prepares none. Rows written again stand
behind the same hole of the log and make every first repeat a commit. A mark that outlives the handle can be
written only by a process that outlives its failed sync. A compartment that refuses until a restore refuses every
log that a killed process left. The first limit is not closed by a check of the log's checksum chain ahead of the
copy, and not by a busy handler of the adapter's own that interrupts a held-back checkpoint before it copies, as
the intake spool has one: that handler would be set and restored on the caller's connection, and it does not stop
the copy beside a reader at the log's end. A rewrite of the log's frames in place, built outside the repository in
about 140 production lines with every landed case green at the seed set, read the engine's frame count, took the
write lock, checked the log's checksum chain against that count, wrote the same bytes back in place and synced
them, with no checkpoint. It writes the committed frames of every log a second time at each first use, a healthy
peer's among them, so a power loss inside that overwrite can damage acknowledged commits where the storage can
write part of a sector, a property the crate does not promise and no file measures. A handle that its check
refuses still copies the lost frame into the file at its own close, where its connection is the file's last. A
frame that a peer commits between the count and the write lock is held against no count. The first limit above
needs a reported sync failure first; that form's first finding needs none.

The landed entries keep their bytes, and these sentences of theirs narrow:

| Landed sentence, at `b2966e7` | How it reads now |
|---|---|
| `38-two-durability-modes.md` 36 to 37: "where an earlier sync of that log failed, the kernel can have marked its pages clean, and a new sync then covers nothing; a checkpoint that rewrites the recovered frames would take a write lock on every first repeat." | "where an earlier sync of that log failed, a new sync of the log covers nothing; so under `Full` a handle's first use of a compartment whose log holds bytes runs a truncating checkpoint of its own, which copies every frame that the index has not marked as copied and then syncs the file, and then syncs the emptied log; that checkpoint holds the write lock, on that first use alone." |
| The same entry, 29 to 31: "so a row that recovery of a killed writer's log made visible, and that no sync covered, rests on a completed sync before a repeat acknowledges it while it stands in the log" | "so a row that recovery of a killed writer's log made visible, and that no sync covered, rests on a sync of the file, the checkpoint's own for every frame it copied, before a repeat acknowledges it" |
| The same entry, 43: "The adapter observes no result of the engine's automatic checkpoint and runs none of its own" | "The adapter observes no result of the engine's automatic checkpoint and runs one on a compartment's published file, at a first use under `Full`, beside the building's checkpoint of its private file; it sets no checkpoint setting" |
| `38-after-a-failed-sync-inside-commit.md` 7: "the first put of each handle into the compartment syncs the log before it acknowledges anything" | "the first put of each handle into the compartment empties the log into the file by a checkpoint, behind the file's sync where the checkpoint copied frames, and syncs the log before it acknowledges anything" |
| `38-a-repeat-is-found-by-comparing-bytes-in-the-engine.md` 10: "An equal row is a repeat: the put takes no write lock, writes nothing and returns the hash." | It holds for the put's own probe and row. A handle's first use beside a log that holds bytes takes the write lock once, ahead of any probe, writes the file's pages where the index has frames not marked as copied, and truncates the log. |
| The same entry, 27 to 29: "A busy probe or a busy `BEGIN` after the 5-second timeout is `Unavailable` and leaves the handle usable, since neither has begun a write; every other engine error of the probe, the upsert, the second probe and `COMMIT` quarantines." | A busy step is a third such answer, where the step is busy by one of the three causes above; every other failure of the step quarantines. |
| `38-a-compartment-s-file-is-checked-as-the-record-store-s-file-i.md` 89 to 90: "the sync before a handle's first put covers the log alone" | "the sync before a handle's first put covers the log, and the file where the index has frames not marked as copied" |
| `38-a-restore-places-the-marker-last-behind-the-syncs.md` 24 to 25: "The first put of a handle syncs the root and the log alone, and a repeat acknowledges a row it finds in the file with no sync of that file", and the same words in `38-the-root-s-namespace-and-the-engine-files-that-travel-togeth.md` 22 to 24 | "The first put of a handle syncs the root and the log, and its checkpoint syncs the file where the index has frames not marked as copied, an index the engine rebuilt among them; a repeat beside an empty log, beside a log whose frames the index marks as copied, or behind the first use acknowledges a row it finds in the file with no sync of that file". The restore's syncs stay the caller's duty. |
| `38-a-handle-s-lock-and-its-open-compartments.md` 4 to 5 and 8 to 9: the handle's lock is "held through a building's syncs and through a `BEGIN IMMEDIATE` that can wait the 5-second busy timeout"; the log "is reused from its start after a checkpoint rather than truncated" | The lock is held through the step and its waits too, and the step truncates the log at a first use. |
| `38-the-quarantine-and-its-results.md` 4 to 5: "a handle whose put met an engine error other than a busy `BEGIN` or an oversized payload" | A busy step is no such error. |
| `192-a-writer-stores-the-two-connections-and-their-manifests.md` 104 to 105, the arm "A compartment": "A fault at "sync the compartment's log" or "sync the compartment's file", or an engine error at "commit the payload" answered `OutcomeUnknown`, leaves in doubt the bytes that sync covered"; 110, the arm "No fault": "A busy probe or `BEGIN` quarantines nothing" | A fault at `empty the compartment's log` takes the arm "A compartment": the checkpoint can have copied frames or synced the file before it failed, and a caller cannot tell an error behind the copy from an interrupt or a refusal ahead of it. A busy step takes the arm "No fault": it acknowledged nothing and the next put runs the step again, though a busy step can have copied frames. A failed sync of the emptied log keeps the step `sync the compartment's log` and its arm. |
| `160-the-blob-store-keeps-the-root-s-handle-and-compares-it-with.md` 20 to 21: "a later put into that compartment runs no root sync"; 35 to 36: "A compartment the handle has already synced runs no root sync and no comparison." | Both hold once the first use has ended. Behind a busy step it has not, and the next put into the compartment runs the root's sync and the comparison again. |

Sentences of other published texts read with the step and keep their bytes: decision 7 of the package 1
specification, "equal is a repeat, which takes no write lock, writes nothing and returns the hash" (#19:156);
records EX-1 and PB-6 of the specification of the batch put, "takes no write lock for a repeat" and "takes no
write lock and commits nothing, and answers behind the handle's first-use syncs" (#213:287, #213:301); and item 4
of the batch's ticket (#226:64). Each holds for a put's or a batch's own probes and rows, and the first-use step
ahead of them takes the write lock once. The falsifier of PB-6, "a write lock for repeats", stays a falsifier for
every use behind the first-use step and for a first use beside an empty log. Record EX-2 (#213:288), "Before a
handle's first acknowledgement in a compartment it has synced the root and, in the full mode, the compartment's
log", stays true and reads with "and has emptied a log that holds bytes into the file". Rule R7 of that
specification (#213:62), "`put` keeps its behavior", binds that specification's tickets; this entry stands under
#19 and lands ahead of them.

Two landed sentences that a reader could take as narrowed stand as written: "never retries a commit or a sync"
(`38-the-quarantine-and-its-results.md` 10), since the statement runs again only on the engine's answer that it
copied no frame and tried no sync, and "The adapter runs no statement that rewrites or compacts a store
(`ANALYZE`, `PRAGMA optimize`, `VACUUM`)" (`38-a-payload-is-a-row-of-its-compartment-s-file.md` 31), since the
step copies committed frames into the file and compacts nothing.
