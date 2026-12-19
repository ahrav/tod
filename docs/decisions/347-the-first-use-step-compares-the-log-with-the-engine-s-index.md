# The first-use step compares the log with the engine's index
Area: SQLite record store

Where the kernel drops the log's clean cached pages inside a record store's `open`, the open copied pages that the
device never held into `store.db`, and with no power loss the store lacked acknowledged commits at every later
start. A commit's sync of the log fails and leaves the failed pages clean, in the page cache and not on the device.
The process ends with the log in place, and the next `open`'s connection admits the log's frames from the cache at
its first read. Between that read and the second write of `293-the-first-use-step-writes-the-log-again-before-it-copies-a-f.md`,
the kernel drops those pages, as memory pressure alone can. The step then read what the device holds, wrote it back
and synced it, and its pass copied what the log's file then held at each frame that the index names. The outside
harness of the store-sync seat measured it on the default branch: 39 of 39 acknowledged commits absent, with the open
answering `Ok`; and on a build of the second write, with the drop behind its first MiB, 33 of 322 absent. The same
stops with no drop lost nothing. That is limit 8 of the `293` entry, which its limit 13 left to this ticket.

The step now compares what it reads with what the engine admitted, and refuses the first use with nothing copied
into the store file where they differ. No frame of a commit that never wrote its commit mark enters the store file by
the step's pass, within limits 1 and 6 below.

## The rule

The comparison stands in `rewrite`, the second write's function in `src/lib.rs`, with its loop in
`rewrite_prefix`, so it runs for `open` and `from_connection` alike, beside a log that holds bytes and ahead of the
pass. `rewrite` does these things, in this order:

1. It reads the page size with `PRAGMA main.page_size`. The NOOP reading of the `293` entry leaves the step.
2. It runs `BEGIN IMMEDIATE`, which takes the write lock under the connection's own busy handler, and reads that
   `main` stands in a write transaction, as the `293` entry has it.
3. `compare` reads the 100 bytes at the index file's start: both copies of the engine's index header and the copied
   count behind them (the section below). It takes the count of admitted frames, the log's salts and the checksum of
   the last admitted frame from the header. Where the two copies differ, or byte 12, the engine's `isInit`, reads
   other than 1, it answers the refusal. The engine sets that byte to 1 in every header it writes
   (`walIndexWriteHdr`, `sqlite3.c:67851`),
   so a header of zeros at the index's name is refused.
4. Where the admitted count is 0, it requires nothing of the log and reads and writes none of it.
5. Else, where the copied count stands above the admitted count, or the log's file is shorter than its header and
   that many frames, it answers the refusal and writes nothing.
6. Else `rewrite_prefix` reads the log's header of 32 bytes and compares its salts with the index header's. Where
   they are equal it writes the header back and starts the engine's running checksum over the header's first 24
   bytes. It reads the frames in pieces of whole frames, at most 1 MiB and at least one frame; each frame enters the
   running checksum, and then the piece is written back at its own offset from the buffer that was summed, with no
   second read of it.
7. Behind the last piece `compare` compares the running checksum with the index header's. Where they are equal it
   syncs the log through the step's sync function.
8. `rewrite` ends its transaction on every path behind the `BEGIN IMMEDIATE` by `ROLLBACK`, as the `293` entry has
   it. Where every comparison held, the step runs the pass and the sync of the emptied log, as the `291`, `277` and
   `293` entries have them. Where one failed, the step answers the refusal and runs no sync and no pass.

What the step answers:

- A comparison that fails (salts that differ, a checksum that differs, a log shorter than its admitted frames, a
  copied count above an admitted count of 1 or more, two copies of the index header that differ, a header whose
  `isInit` byte reads other than 1, or an index file
  that cannot be found, opened or read): `OpenError::Failed` at a new step text, `compare the log with the engine's
  index`, with the class `Other` and the code 0. It was weighed against the step's two texts, `empty the store's
  log` (an engine error's and a busy step's answer) and `sync the store's log` (a failed read, write or sync of the
  log): a log that differs from what the engine admitted is neither, since the device has not failed at this call and
  a retry beside a live peer meets the same refusal. No variant, field or public item is added.
- A failed read, write or sync of the log: `Failed` at `sync the store's log` with the system's code.
- A busy `BEGIN IMMEDIATE`: the step's busy answer, `Failed` at `empty the store's log` with the class `Busy` and the
  code 5, with the store usable, the step still owed and no byte written. With the reading gone it is the step's one
  busy answer ahead of the pass.
- An engine error of the page size, of a `BEGIN IMMEDIATE` that is not busy or of the `ROLLBACK`, a `BEGIN
  IMMEDIATE` that leaves the store file without a write transaction, and a transaction still open behind the step:
  at `empty the store's log`, as the `293` entry has them. Where more than one applies, the `BEGIN`'s answer comes
  first; then the step answers the first it meets in the order of the rule above: a refusal by the index or its two
  copies, a failed read of the log's metadata, a refusal by the copied count or the length, a failed read of the log's
  header, a refusal by the salts, a failed write of the log's header, a failed read or write of a piece, a refusal by
  the sum, a failed sync;
  the `ROLLBACK`'s answer comes next, and a transaction still open behind the step comes last.

Each returns no handle and closes the connection with the close checkpoint held, by the landed rule of the `277`
entry: "A refused call closes its connection as every refusal does, with the close checkpoint held, so the log keeps
what it holds." The engine's close checkpoint copies by the same unchecked read as the pass (`sqlite3.c:69488`), and
it does not run where the setting holds it (`63202`).

A frame that a peer commits behind the step's `ROLLBACK` and ahead of the pass is copied by the pass with no second
write by this call, and rests on that peer's own sync, as on the landed step, where the index's copied count stands
under that frame's number; behind a stale copied count the pass copies none of it (the section on the index header,
below). The lock keeps every other commit
behind the comparison or ahead of it.

## How the step reads the index header

The engine is SQLite 3.54.1, the one the workspace's binding compiles in; lines are `sqlite3.c:line` of that binding.

- *Where it stands.* The engine keeps what it admitted in `struct WalIndexHdr` (`sqlite3.c:67193` to `67205`), 48
  bytes, in two copies at bytes 0 to 47 and 48 to 95 of the index file (`67183`). Recovery (`68420` to `68476`) and
  each commit (`71210` to `71217`) set them.
- *The byte order of each field.* The count of admitted frames (`mxFrame`) is the 32-bit word at byte 16 and the
  checksum of the last admitted frame (`aFrameCksum`) the two words at bytes 24 and 28, each in the host's byte
  order: the engine writes the structure as a copy of its memory (`67855`, `67857`). The salts (`aSalt`), bytes 32 to
  39, hold the log header's bytes 16 to 23 as they stand in the file (`68361`), so the step compares them byte for
  byte. The running checksum is the engine's (`walChecksumBytes`, `67760`): over pairs of 32-bit words,
  `s1 += w0 + s2` and then `s2 += w1 + s1`, wrapping, with the words big-endian where the log header's magic number
  has its low bit set and little-endian otherwise (`68358`, `67941`). It starts over the log header's first 24 bytes
  (`68364`) and goes on, for each frame, over the frame header's first 8 bytes and the page (`67942`, `67943`).
- *Where the admitted count is 0.* The engine restarts the index header first, with new salts and a count of 0, and
  touches the log's file second: in a truncating checkpoint (`69337`, `69338`) and ahead of a writer's first frame
  (`70854`, `71046`). A process that ends between the two, or a truncation that fails, leaves a log with its old
  header and frames beside an index that admits none of them, while a connection keeps it. So at a count of 0 the
  comparison requires nothing of the log: it reads no byte of it, its length included, and the step goes on to its
  pass, which copies no frame.
- *The copied count.* Bytes 96 to 99 hold the engine's count of frames that checkpoints have copied into the file
  (`nBackfill`, `67267`), a word in the host's byte order, which the engine keeps at or under the admitted count
  (`67214`). A writer that starts the log again publishes a header with the count 0 and only then clears the copied
  count (`69114`, `69115`); killed between the two, it leaves a stale copied count while a connection holds the
  index, and frames that a later writer commits at numbers under it are not copied by a checkpoint (`69176`,
  `69208`) and are dropped by a truncating one all the same (`69315` to `69338`). The step refuses where the copied
  count stands above an admitted count of 1 or more. At an admitted count of 0 it goes on, and its pass, which starts
  the index header again, clears the copied count (`69337`).
- *Where the two copies differ.* The engine writes both under the write lock (`67846` to `67858`), and a reader that
  finds them unequal runs recovery under that lock (`69573`, `69668` to `69684`). Two copies that differ under the
  step's lock are no state the engine leaves: the step refuses, at a count of 0 too.
- *Where the connection holds no index file.* A connection whose locking mode was exclusive at its first read of the
  log keeps the index in its own memory (`68626`, `67684`) and cannot leave that mode (`66370`). `from_connection`
  refuses a connection whose main locking mode is not normal, at `check the main locking mode`, and `open` sets no
  locking mode, so no handle's connection holds its index in memory by that mode. Where the index file cannot be
  found, opened or read all the same, the step refuses and copies nothing.
- *Why the read is stable under the write lock.* Every write of the header stands under the write lock (recovery
  `68309`, `68476`; a commit `71016`, `71217`; a restart of the log by a writer `70833` or by a checkpoint `69312`,
  `69106` to `69114`), which `BEGIN IMMEDIATE` takes (`70682`), failing where the header moved since the
  connection's own read of it (`70693`). So from its `BEGIN IMMEDIATE` to its `ROLLBACK` the step reads two copies of
  the header that no connection changes, and the count it compares is the count its pass copies, but for a commit
  between the `ROLLBACK` and the pass, which its writer syncs. The copied count behind them can rise while the step
  holds the write lock: a peer's checkpoint stores it under the checkpoint lock and a read lock (`69291`), and a full
  or truncating one that finds the write lock taken runs as a passive one (`71316` to `71322`). It rises at most to
  that peer's admitted count, which is at or under the step's, so the refusal of a copied count above the admitted
  count stays sound. That refusal judges the header that the step reads under its own lock, which ends at its
  `ROLLBACK`; `truncate` then takes the write lock again for the pass. A stale copied count that stands behind the
  `ROLLBACK`, from a writer killed inside the engine's restart of the log and a peer's commit at a number under it,
  meets the pass with no comparison: the pass copies none of that commit and truncates the log. Limit 9 of the `291`
  entry and the table's row on a stale copied count hold that window.

**The descriptor on the index is shared, and closes with the last handle.** The engine holds its locks on the log as
`fcntl` record locks on the index file (`unixShmSystemLock`, `45405`), and the system releases every such lock of a
process on a file when the process closes any descriptor on it. In the outside harness a live producer died by a bus
error behind such a close in 7 of 7 runs, against 0 of 4 with the descriptor kept. So the crate holds at most one
descriptor on the index of a store file, shared among its handles on that file. The crate's list, `SHARES` in
`src/lib.rs`, holds one entry for each such file, keyed by the file's device and inode, with a count of shares and
the descriptor that a step opened. Each `create`, `open` and `from_connection` takes a share, step or no step:
`create` behind its making of the store file, `open` ahead of its connection, and `from_connection` at its entry,
behind its read of the close checkpoint's setting, on the file that the engine names. The handle keeps its share
beside its connection and gives it up behind that connection's close, and a refused call behind the close of its
own. A share is taken ahead of the connection's open, since a last handle's close between a connection's first read
and a later take would drop that connection's lock. The step finds the entry by the file's device and inode, opens
the index into it, read-only, where it holds no descriptor of the file at the index's name, and reads the 100 bytes
through that descriptor with a positioned read; where it finds no entry, where the index's name is gone, names no
regular file or names the store file itself, or where the descriptor it holds cannot be read, it refuses. Where the
entry holds a descriptor of a file that no longer stands at the index's name, the step opens the file at the name
and the entry keeps that one; the old descriptor closes then, which releases no lock of the crate's connections,
since each of them holds the file at the name (limit 6).
The last share's drop removes the entry and closes its descriptor under the list's lock, since a close outside that
lock can fall behind a new call's open of a second descriptor. The list's lock is one for the process: the metadata
read of the held descriptor, the open of the index, the close of a replaced descriptor, the positioned read and the
last share's close run under it, while `Share::take` and `index_header` read the store file's and the index name's
metadata ahead of it; a file system that
stalls at one store holds every take, step and drop of the process's other stores behind it. A call that can take no
share goes on, and its step refuses, beside an entry of another handle of the process too: `index_header` finds the
entry only where the call's own share keys the file at the store file's name. The index's
name is the file's path with `-shm` appended to its bytes, by the crate's function that names
the log; for an adopted connection the path is the file that the engine names.

The cost is one open descriptor for each store file on which a step of this crate ran, from that step to the close
of the last handle on the file.

The checks by name of `310-open-admits-a-standing-file-by-its-type-its-owner-and-its-on.md` stand against the take
this way: `open` and `create` take their share behind those checks, so none of them refuses behind the take there;
`from_connection` takes its share ahead of `preflight`, whose refusal returns through the call's refusal, which drops
the share behind the connection's close. Case 15 below reads that road in its refusal leg.

**Weighed and not taken:**

- A descriptor closed inside the step: it drops the process's locks on the index.
- A list that keeps the descriptor while the index has a name: two cases of the package `tod` refuse a descriptor
  left under the data directory behind the last handle.
- A read of the engine's mapping of the index through the process's memory file: Linux alone.
- A read through the engine: nothing of 3.54.1 gives the salts or the checksum.
- The reading's count with the last frame's commit mark: it passes a failed commit over an earlier failed commit of
  the same length.
- The engine admitting the log again, on a connection in its exclusive locking mode with the close checkpoint held:
  built outside the repository for all three stores, it lost nothing in 60 device recordings, but it answered busy,
  behind the 5 seconds of the busy timeout, to every second connection on the record store and the blob store beside
  a log with a frame; 58 of 1,027 cases of the store crates and the package `tod` were red, 49 by that answer; and it
  has no form for an adopted connection.

## Why the comparison is with the index header and not with the log's own chain

A log can hold frames that check against its own header and that the engine never admitted. A transaction larger
than the pager's cache writes frames into the log ahead of its commit (`pagerStress`, `sqlite3.c:63662`), each with
the header's salts and the running checksum (`67873` to `67890`); a rollback leaves them in the file (`70742`), and
the next transaction writes its frames at the same offsets (`71045`, `71094`). So where the kernel wrote a
turned-back transaction's frames out and the next commit, of no more frames, failed its sync with its pages left
clean, the device holds the turned-back frames where the engine admitted the commit's. Their salts are the header's
and their chain holds up to the first page that the transaction wrote twice (`71099` to `71119`), so a check of each
frame against the log's own chain passes them, and the pass would copy them into pages that the index names for
other frames. The checksum that the engine admitted is not theirs, so the comparison refuses them. Case 7 holds that
difference, and asserts of its fixture that the frame at the place of record 3 holds the header's salts, no commit
mark and the log's own chain; the cases of a drop cannot: zeros behind the device's copy's end fail any chain.

## What a refusal leaves, and what a later start reads

A refused call has copied no frame: the store file keeps its bytes, no checkpoint ran, and the log's file holds what
the step read. The pieces that the step wrote back hold the bytes it read, with no sync behind them. The engine's
index still counts the frames it admitted while a connection holds it. Once the last connection on the file has
ended, the next connection is the first: the engine truncates the index (`sqlite3.c:45556`), finds its header bad
and runs recovery (`69684`) over what the device and the cache then hold. That recovery sets its count at commit
frames alone (`68420`), so it admits a prefix of the log that ends at a commit and no frame of a turned-back
transaction. Every commit that the device holds whole, with every frame ahead of it, stands in that prefix of the log.
The store file holds a commit's state behind that start where no frame was copied into it ahead of the refusal: a
peer's checkpoint that copied frames past the device's prefix while the cache held them (the table's last row) leaves
the store file with pages of later commits, which the recovered prefix's older frames then overlay. A commit
whose own sync passed is such a commit, unless an earlier commit's failed sync left frames ahead of it off the device.
A commit whose sync failed can be absent; that commit answered its error. Where it is the store's creation, the later
`open` answers `ApplicationId { found: 0 }`, as three recordings of the outside harness show. Behind a refused first
use the next recovery admits a dead writer's whole commit where the device holds it, which stands within the record
store port's text for an unknown outcome: "A later read shows the current state and names no attempt that wrote
it".

**The road of a second process that a kill ends inside a commit beside a holder.** The store-sync seat's cases stand
on the branch `tod/tod-1/outside/explore-store-sync-faults/bet-17` at `8ddc4f11` (`dropped_log_pages`, the cases
of a kill that ended a transaction). Its first-frame case is a commit of one note that a kill ends behind its first
whole frame: on the default branch the store opens, is malformed and holds 31 of 31 acknowledged commits unreadable,
and under the comparison the open refuses with 0 of 31 absent. The road has three ends on the default branch: a
dead commit of one frame leaves nothing acknowledged absent; a dead commit whose first frame is another page leaves
every acknowledged commit unreadable; a dead commit of four notes leaves 11 of 51 absent. The probe step runs, beside
the first-frame case, that branch's two cases of a `tod pause` that a kill ends behind the first frame of its commit
beside a process that holds the record store
(`record_store_reads_every_commit_where_the_device_holds_the_first_frame_of_a_pause_that_a_kill_ended` and
`no_pause_stands_where_the_device_holds_the_first_frame_of_a_pause_that_a_kill_ended`) and records whether each is
red on this ticket's base and green on its head; the pull request's description states both counts once that run
ends, and at this entry's writing neither case has run at this head.

The same road with the holder's end, from the seat's scripts beside its report on the branch
`tod/tod-1/outside/explore-store-sync-faults/bet-18`. Where the service's loop returns behind the failed write, its
close finds an index that counts no frame, copies nothing and removes the log, and every later start reads whole (48
of 48 rows of the seat on a device). Where a kill ends the service inside the failed sync, the default branch's record
store can end as a file that no start opens (32 of 32 on a root of 32 deliveries) or pass with the first frame of a
command that wrote no commit mark; under this ticket's comparison the open refuses once and the next start opens (8
of 8). One end of that road: where the first process to open the record store behind such a kill is a command that
commits nothing (`tod status`), the landed step copies a frame that the device never held and the page of the table
`meta` is zeros; from then on no open of the store passes its validation and every acknowledged event is unreadable
(4 of 4 rows of the seat on a device). Under this ticket's comparison the first-use step refuses with nothing copied,
the command answers that the stores did not open, and the service's next start opens with every event (4 of 4).
The service's own start is such an opener where it ends between the record store's first use and its first commit
(it returns 1 for its spool, is killed, or loses power in its start-up): on the landed step it leaves the page of the
table `meta` as zeros for good, with no command of an operator (the store seat's finding 51). The road needs no
command and no second process: with the service alone on a root, a kill behind its failed commit and the log's pages
gone behind the next start's validation leave the same end, 5 of 5 rows on the default branch, and the lease of issue
305 excludes none of it (finding 53). Under this ticket's comparison the seat's prototype refused once and the next
start opened (3 of 3), and lost nothing at 3,629 cuts. The seat's cases whose names hold `the_service_alone`, on the
branch `tod/tod-1/outside/explore-store-sync-faults/bet-19` at `ceae726e`, ran once over the base's record store and
once over this ticket's in a scratch copy, and both runs read the same: the record store's two cases pass on each.
That harness stops at a positioned write or sync, where the base's `rewrite_prefix` has already read the piece it
writes back, so those runs are no evidence on the comparison either way; the probe step reads the rows on a build
that tells the base from the head.

## What changes for a caller

- An `open` or a `from_connection` beside a log whose bytes that the comparison reads (limit 2 names the bytes it
  leaves out) are not the admitted ones answers `Failed` at `compare
  the log with the engine's index` and returns no handle, where it answered `Ok` and copied those bytes into the
  store file.
- The refusal stands while another connection holds the index, a peer handle's or another program's (limit 1); a
  further call can also fail earlier, at a read of its own that meets the dropped pages.
- Each `open` and `from_connection` beside a log that holds admitted frames runs the engine's checksum over the bytes
  it reads to write back. The pull request's description states timings of a whole `SqliteStore::open` of a copied
  store with no peer, on its base and an earlier head of this change, at whose resolution the two sides are not told
  apart; they neither isolate nor bound the checksum's cost. Where a peer commits while the step waits for the write
  lock, the step also reads, checks and writes that peer's frames under the lock, and no figure covers that span. No
  measure of the gate times the step: the bench of `recovery_throughput` opens its successor store in
  `crates/tod/src/recovery/disk.rs` ahead of the span that `drain_after_stop` times.
- The step makes one statement fewer ahead of its lock: an adopted connection's authorizer sees no compilation of the
  reading. Beside a log that holds bytes and no admitted frame, the step writes and syncs nothing ahead of its pass.
- The process holds one open descriptor on the index of each store file on which a step of this crate ran, from that
  step to the close of the last handle on the file.

## What stays

1. **The states of a log at a first use, and what closes each.** A state is closed where the step copies no frame
   into the store file but one whose bytes the engine admitted. "The base" is the landed second write of the `293`
   entry.

| State | This entry | The base | Open |
|---|---|---|---|
| Admitted frames stand in the page cache and no sync has made them durable | keeps it closed | closes it: the step writes the log again and syncs it ahead of the pass | |
| The kernel dropped such frames' clean pages ahead of the step's read, so the device's older bytes stand at their place (cases 1, 3, 5) | closes it: the call is refused and nothing is copied | copies the device's bytes | |
| The device holds a turned-back transaction's frames at an admitted commit's place (case 7) | closes it | copies them: their own chain holds | |
| A second process that a kill ends inside a commit beside a holder, behind the commit's first frame | closes it: the call is refused and a later start recovers the device's prefix | a one-frame dead commit leaves nothing acknowledged absent; a dead commit whose first frame is another page leaves every acknowledged commit unreadable; four notes leave 11 of 51 absent | |
| A log shorter than its admitted frames (case 13) | closes it, with no byte written | syncs the short log and runs the pass into the engine's short read | |
| A copied count above an admitted count of 1 or more under the step's lock (case 12) | closes it for the header that the step reads under its lock | copies nothing and empties the log | Behind the step's `ROLLBACK`, as the row on a stale copied count has it |
| An index that admits no frame, a count of 0, under salts unlike those of a log that keeps its old header and frames, beside a connection that holds the index (case 14) | closed: the step requires nothing of the log and reads and writes none of it, and the engine admits none of its frames | closed | None. Reached on the default branch by five roads beside a holder, run outside the repository: a failed truncation inside a first-use step, or inside the pass at the log's bound; a writer that ends, or whose write fails, between the index header's restart and the log header's write; and a failed sync of the new header whose pages are dropped. No acknowledged write was absent on any, and a comparison that requires the salts at a count of 0 refused a healthy start. |
| A stale copied count that later commits have reached or passed, beside a connection that holds the index | no | no | It reads as a count that a checkpoint left. It needs a writer killed inside the engine's restart of the log while another connection keeps the index; limit 9 of `291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md` stands. |
| Dropped frames beside a second connection on the file that runs a checkpoint of its own while the index counts them: another handle of this adapter at its pass or its close, the engine's automatic checkpoint, a last close with the close checkpoint on | no: a refusal protects the calling connection alone and stands until the last connection on the file has ended | no | That connection copies by the unchecked read; the `291` entry states it as its limits 1 and 3. Where it copied frames that the device does not hold before the step refused, the later start's recovery resets the copied count (`68483`) and reads a prefix whose older frames overlay the store file's later pages: the store file then holds no commit's state. No case runs a peer that copies. |

   The last three rows need a second connection on the store file. With one process and one connection on a root,
   every state of the table that can arise is closed.
2. **Bytes 8 to 23 of a frame header.** The engine's checksum covers a frame header's first 8 bytes and its page, and
   no frame's salts or stored checksum. A frame of an earlier generation of the log with the admitted frame's page
   number, commit mark and page passes the comparison with other bytes there, and the step syncs that log. The same
   generation gives one more source: a transaction that writes a page twice writes that frame again in place and
   leaves the stored checksums of its later frames for its commit to write again (`sqlite3.c:71099` to `71119`), so
   where the device holds those frames' headers as they stood ahead of that write, their pages and first 8 bytes
   match what the engine admitted and their bytes 16 to 23 do not. The log header's own stored checksum, its bytes 24
   to 31, stands outside the comparison too, since the running checksum starts over its first 24 bytes alone; a log
   whose header holds the admitted salts and other bytes there passes, and a later recovery rejects that whole log
   (`68362` to `68370`); where a kill or a power loss ends the pass over such a log, that recovery leaves the store
   file with the pages that the pass had written and no frame to lay over them. For a frame of either source a later
   recovery ends its prefix ahead of that frame; where the log outlives the pass (a pass held back beside a reader at
   the log's end, a kill inside it, an engine error), that recovery resets the copied count and the next pass lays
   the shorter prefix's older pages over newer ones of the store file. No run showed such a log, and the ticket's
   ruling keeps the frames' own salts and checksums out of the comparison.
3. **A read ahead of the step.** The call's checks read the file through the index ahead of the step. Where the pages
   left ahead of those reads, a check can answer its own error first, `Damaged` among them, with nothing copied.
4. **What is read and not measured** stands under its own heading below.
5. **A healthy log pays the checksum,** as the section on a caller states; the description's whole-`open` timings
   do not isolate it.
6. **The second write's other limits stand,** as the `293` entry states them: storage that tears a sector under the
   second write; ext4's default mount; a copy ahead of the second write's sync by the automatic checkpoint of an
   adopted connection or of a peer, which runs ahead of the comparison and by the unchecked read, with that entry's
   remedy for a caller, `wal_autocheckpoint` set to 0 before the call; the span between the pass's truncation and
   the sync of the emptied log; the open of the log by its name, which now holds for the index too: the step opens the
   index by its name, refuses a name that names no regular file or names the store file, and where an entry outside
   this binary replaced the index while connections held it, closes a descriptor of the file they hold and reads a
   header they do not use; the landed precondition that processes of this binary alone create or replace entries in
   the store's directory rules that out; and a rollback hook at a close with the transaction
   open.
7. **The engine's restart window** stands as the table of limit 1 has it, in its rows on the copied count. No run
   killed a writer between the engine's two stores.
8. **A connection of the same process on the store file that no handle of this crate owns,** a caller's connection
   ahead of its hand-over among them. Where the crate's last handle on the file closes beside it, the close of the
   shared descriptor releases that connection's locks on the index. So does a later handle's close beside a handle
   whose admission could take no share. Cases 5, 6 and 14 make the first state: their peer or holder is a connection
   of the process that no handle owns, and the call's handle closes the shared descriptor beside it; no case reads
   what the released locks change. These locks are the process's own `fcntl` locks on that index file; another
   process's locks stay.
9. **An index kept in the process's memory.** The step reads the file at the index's name, so under a file system
   layer of the engine that keeps the index in the process's memory, a step beside a log that holds bytes refuses
   where no file stands at that name, and where a leftover file stands there it reads that file's header, which the
   connection does not use. No store of this binary opens under such a layer, and the crate reads no layer's name.
10. **An index header under a writer's update that does not end.** The step's `BEGIN IMMEDIATE` answers the engine's
   protocol error, code 15, behind about 10 seconds of the engine's own retries, as every read of the store does
   there; the base's reading answered busy at once. A writer leaves the copies different only between its two writes
   of them.

Also out: the blob store and the intake spool, whose tickets of the same rule stand beside this one; one crate for
what the three adapters' log functions share; the rewrite ahead of the engine's first read; a rule of the deployment
in place of the comparison.

## What is read in the engine's source and not measured

The engine's lines of the sections on the index header, on the log's own chain and on a later start are read in its
source. The unit cases write the device's copy over the log through the case's own descriptor; no case drops a page
from a page cache, cuts power or fails a device. The cases' reads of the kernel's lock table and of `/proc/self/fd`
ran on one kernel and one file system, Linux on aarch64 over XFS. The device's copy cuts at a commit's boundary and
reads zeros past it, the answer of XFS for an extent that failed writeback left unwritten; no case drops some pages of
a commit and keeps others, and none holds a log that the engine restarted in place, whose blocks behind the new
frames hold an earlier generation's frames on any file system. The middle drop's case zeros a range of frames, a
byte image that the case builds. Case 5's peer is a
connection of the same process, which shares the engine's index node with the call (`45625` to `45628`); no case
runs a holder in another program. The outside harness ran an earlier build of this
form over the record store and the blob store: 0 acknowledged records absent in 56 recordings, each start answering
the step's failure, as the ticket's text states those recordings. Its `dropped_log_pages` cases model the drop too: under the seat's preload library
(`SYNCFAULT_SHADOW`) a synced shadow image of the log stands beside it, and the case writes that image's bytes over
the live log; a row that the seat names as on a device stands apart from them, and a later start's `absent=0` reads
the recovery and names no answer of the first open. The roads of a second process above are the seat's rows on the branches they name, and no row of
the outside harness but the service-alone run above ran over this ticket's record store; no case of this repository
runs a second process.

## The landed sentences this entry narrows

The landed entries keep their bytes. Each row quotes a sentence and says how it reads now. The sentences of the
`293` entry are quoted as they landed.

| Sentence | How it reads now |
|---|---|
| The `293` entry, its step 2: "`rewrite` reads the log's frame count with the reading `PRAGMA main.wal_checkpoint(NOOP)`, through the helper `row` of `store.rs`" | The count is the engine's index header's, read under the write lock, and no frame is appended between that read and the write-back. The reading leaves the step, with the entry's sentence that the count is taken ahead of the lock and with its limit 9, "A busy reading": an index header under a writer's update now meets the step's `BEGIN IMMEDIATE` and the engine's own retries (limit 10 above). The helper `row` and the statement `NOOP` are private to `store.rs` again. |
| The same entry: "The bound by the file's length covers a peer whose truncating checkpoint emptied the log between the reading and the lock: the write then puts back what the file holds and no byte past it." | Behind such a checkpoint the count under the lock is 0, and the step reads and writes nothing of the log. The bound by the file's length leaves: a log that ends ahead of its admitted frames is refused, with no byte written. |
| The same entry: "The code judges no frame and holds no checksum." | The step runs the engine's checksum over the log header and the frames it reads, and compares it and the header's salts with what the engine admitted. |
| The same entry, its limit 8, "Pages dropped ahead of the second write's read": "Where the kernel drops the failed pages inside that span, the second write reads what the device holds and makes it durable, and the pass copies it unchecked, since the step checks no frame and holds no checksum." | The step refuses that log: it syncs nothing and runs no pass, and a later start recovers what the device holds. Its limit 13, which left the window to this ticket, is closed by this entry within limits 1 and 2 above. |
| The same entry: "The engine holds its locks on the store file and on the index, so this descriptor's close drops none of them." | It stands for the log's descriptor. The descriptor on the index is shared among the crate's handles on the file and closes with the last. |
| The last sentence of the same entry's section "What stays": "... and a check of the log's checksums are no part of this entry." | It is this entry. |
| The same entry, its limit 6: "The engine's restart window stands as well" | It stands but for one state: a step that meets a copied count above an admitted count of 1 or more refuses. A stale count that later commits have reached or passed reads as a count that a checkpoint left, and limit 9 of the `291` entry stands for it. |
| The same entry, its limit 11, "A soft file-size limit": "The second write writes at offsets up to the end of the range it covers" | The write ends at the last admitted frame, and a refusal ahead of the log's read writes nothing. The limit stands for a log whose admitted frames reach the process's limit. |
| `36-what-a-refusal-leaves-unchanged.md` 12 to 13: "While a connection is open, the adapter opens no store file through the standard library, since closing such a descriptor drops the process's locks on that file." | The adapter opens the index for reading through the standard library at a step and closes that descriptor only behind the close of its last connection on the store file, so no lock of its connections is dropped. |
| The `277` entry, "The log's descriptor and the engine's locks": the landed rule "reads for the files on which the engine holds a lock: the store file and the index" | It reads so still: the one close stands behind the last connection's. |

The case list of the `293` entry is stale in two places, and that entry keeps its bytes. It says that a read and a
write of each piece at one repeated or wrong offset turns no case red, where
`the_second_write_puts_each_piece_back_at_its_own_offset`, which this ticket renames
`a_refusal_by_the_salts_writes_nothing_over_a_file_of_holes` for what it now holds, and
`the_second_write_puts_back_no_piece_longer_than_1_mib` hold it; and it names none of the cases added behind its
writing.

## The cases

Twenty unit cases in the module `the_step_compares_the_log` of `src/tests.rs`, beside the second write's cases, hold
the rule: the fourteen of the ticket's table and three that the pre-PR reviews added, with three that the review lane
added beside them. Each case that stops at the step's `BEGIN` (cases 1 to 3, 5 to 7, 9 to 13, the middle drop, the
equal copied count and the refusal leg of case 15) hands a connection to `adopt` and stops at the authorizer's call
for the step's `BEGIN
IMMEDIATE`, the first `BEGIN` behind the checks' `journal_mode` pragma: there the connection has read the file and
admitted the log's frames, and the step has read the log's first byte alone, in `gate` and in `empty_log`. Cases 2
and 6 write nothing at the stop. Case 14
and the plain opens of cases 15 and 16 reach the step with no stop. Cases 1 to 3, 5, 6, 9 and the middle drop start
from a cleanly closed store beside a log that one writer, with its close checkpoint held, filled in two acts; cases
1 and 5 keep the log's bytes as they stood between the acts and at the stop write that device's
copy, with zeros up to the live log's length, over the log through a descriptor of their own. The middle drop zeros
the middle frame of the live log and keeps its last frame. Case 3 writes at the
same stop a copy that differs from the log behind an offset past the first piece. Cases 7 and 11 fill their logs
through a writer of their own, and cases 10, 12 to 14 and the equal copied count start from a store whose log holds
one commit. A refused call holds five exact equalities: the answer is `Failed` at `compare the log with the engine's
index` with the class `Other` and the code 0, the sync function was not called, no `wal_checkpoint` statement was
compiled behind the stop, the store file's bytes are those of before the call, and the log's bytes are what the case
left at the stop. Then a later `open`, with no connection left on the file, reads every record whose commit the
device's copy holds with every frame ahead of it.

- Cases 1, 3 and 5 drop the last commit ahead of the step's read, behind its first piece in a log of 950 frames, and
  beside a peer that keeps the index, where a further plain `open` answers the same refusal while the peer stands.
  Case 3 reads from `/proc/thread-self/io` that the step wrote the header and every admitted frame back, 3,914,032
  bytes, between the stop and its refusal, so the refusal stands behind the last piece.
  Cases 2 and 6 are their controls, and the second write's case of a log of several pieces is the control of case 3.
- Case 7 puts a turned-back transaction's frames, which the engine's cache spilled, at the place of a later commit.
- Case 9 adds 1 to the log header's checkpoint sequence and takes 1 from each salt, in the checksum's word order,
  which leaves the header's sum as it was; the log's modification time does not move.
- Cases 10, 12 and 13 remove the index's name, write a copied count above the admitted count into the index, and cut
  100 bytes off the log; cases 12 and 13 also read the log's modification time unmoved. Cases 9, 10, 12 and 13 write
  their state at the stop, behind the reads of the call's checks, as defensive states of the comparison; case 13
  names no later start, since its cut removes part of the one frame of record 2. Case 11 lets a peer commit at the
  stop, which the step reads under the lock. Case 14 reads a restarted index beside its holder over a log written
  back with its old header.
- Cases 15 and 16, on Linux, read the list's entry for the store file, the links of `/proc/self/fd` that name the
  index and the kernel's lock table: the shared descriptor closes with the last handle and behind a refusal, the
  refusal of `preflight` behind the take among them, and a handle that ran no step keeps its shared byte on the
  index, byte 128, behind a second handle's step, a third handle's step through the same descriptor, and their drops.
- The three added cases: `a_drop_of_a_commit_under_an_intact_last_frame_is_refused` zeros the middle one of three
  one-frame commits, so a comparison of the last frame's stored checksum alone would pass it; the later `open` reads
  records 1 and 2 and no record 3 or 4. `a_copied_count_equal_to_the_admitted_count_passes` lets a peer's passive
  checkpoint copy the one admitted frame at the stop, and the call answers `Ok`.
  `the_checksum_reads_each_word_in_the_order_the_magic_number_names` reads `checksum` over one pair of words in both
  orders, which no log of a little-endian host reaches.
- The three cases that the review lane added call the step's functions directly.
  `the_log_header_s_magic_number_picks_the_word_order_of_the_running_checksum` runs `rewrite_prefix` over a one-frame
  log under each of the two magic numbers and reads the sum in the order that the magic number names.
  `the_comparison_judges_the_index_header_that_it_reads_through_the_list` runs `compare` beside a share over index
  headers that the case plants at the index's name: an admitted log passes with one sync; two copies that differ at a
  count of 1 and at a count of 0, a header of zeros, an index of 99 bytes, a symbolic link and the store file at the
  index's name, a call that holds no share or a share of another file beside the entry, and a store file with no
  entry in the list are refused with no sync; a count of 0 beside a copied count of 1 passes with no sync.
  `a_step_whose_call_holds_no_share_of_the_file_is_refused_beside_a_peer_s_share` runs `rewrite` on a connection that
  admitted the log, beside a peer's share of the file: with no share, and with a share of another file, it is
  refused with no sync and the log's bytes kept; with the peer's share it passes with one sync.
- No case of a live store holds two copies of the index header that differ under the step's lock: the engine repairs
  them at the step's `BEGIN IMMEDIATE`, behind the crate's last stop. The planted case holds them at `compare`.

Fourteen cases of the second write move by the reading's leave, by a count of 0, or by the functions' new
signatures, and two of them leave with the reading: `a_busy_reading_answers_busy_with_no_write_lock_taken_and_no_byte_written`
and `a_reading_with_no_frame_count_writes_the_whole_file_back`. What the first held beyond the engine's code stays held
by the leg of a denied `BEGIN` in `a_denied_statement_of_the_second_write_refuses_the_step_ahead_of_the_pass`. The
pull request's description names each moved case with its old and its new expectation, and each wrong build with the
cases it turned red.
