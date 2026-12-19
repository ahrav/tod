# The first open compares the log with the engine's index
Area: Intake spool

The step that `278-an-open-that-finds-no-live-connection-empties-a-log-that-hol.md` gives `IntakeSpool::open`,
and the second write that `295-the-first-open-writes-the-log-again-before-it-copies-a-frame.md` adds to it, now
compare the log they read with what the engine admitted, and refuse the open where the two differ, with no frame
copied into `spool.db`. The step runs where it ran: at a first handle's open and at an open under the shared lock
whose check found no engine connection on the file, beside a log that holds bytes. Its function `rewrite` reads the
page size with `PRAGMA main.page_size`, runs `BEGIN IMMEDIATE` on the kept connection, calls the new function
`compare`, and runs `ROLLBACK` on every path behind the `BEGIN IMMEDIATE`. `compare` does these things, in this
order:

1. It reads the first 100 bytes of the engine's index, `spool.db-shm`: both copies of the index header and the
   copied count behind them. Where the two copies differ it refuses, at a count of 0 too.
2. Where the header's count of admitted frames is 0, it reads and writes nothing of the log, its length included,
   and the step goes on to its checkpoint, which copies no frame.
3. Else, where the copied count stands above the admitted count, or the log's file is shorter than its 32-byte
   header and that many frames, it refuses and writes nothing.
4. Else it reads the log's header and compares its salts with the index header's. Where they are equal it writes
   the header back and starts the engine's running checksum over the header's first 24 bytes.
5. It reads the frames in pieces of whole frames, at most 1 MiB and at least one frame. Each frame of a piece
   enters the checksum, over its header's first 8 bytes and its page, and then the piece is written back at its
   own offset from the buffer that was summed, with no second read of it.
6. Behind the last piece it compares the checksum with the index header's. Where they are equal it syncs the log
   through the function that takes the open's other syncs.

Where every comparison held, the step runs its truncating checkpoint and syncs the emptied log, as entries 278 and
295 have them. Where one failed, the open answers `Failed` at "compare the log with the engine's index" with code
0 and returns no handle: no sync of the log, no checkpoint, and the kept connection closes with its close
checkpoint held, as entry 278's failures of the step do. The new step text was weighed against the step's two
texts, an engine error's or a busy step's and a failed read, write or sync of the log's: a log that differs from
what the engine admitted is neither. No variant, field or public item is added. A failed read, write or sync of
the log, its length's read among them, answers `Failed` at "sync the spool's log" with the system's code, and with
code 0 for a log that ends inside a piece behind the length's read. A busy `BEGIN IMMEDIATE` answers `Failed` at
"empty the spool's log" with code 5, with the spool usable and no byte written; an engine error of the page size,
of a `BEGIN IMMEDIATE` that is not busy or of the `ROLLBACK` answers `Failed` there with the engine's code. The
reading `PRAGMA main.wal_checkpoint(NOOP)` that entry 295's step made ahead of the lock leaves the step: the count
the step uses is the index header's, read under the write lock. The step's read of one byte through the log's
descriptor, by which entry 278 finds a log that holds bytes, does not change.

## The loss this ends

Where the kernel drops the log's clean cached pages inside a spool's first open, the open copied pages that the
device never held into `spool.db`, and with no power loss every later append of that spool failed at a read with
an engine error of the corrupt class. An append's sync of the log fails and leaves the failed pages clean, in the
page cache and not on the device. The process ends with the log in place, and the next first open's kept
connection admits the log's frames from the cache at its first read. Between that read and the step's own read of
the log the kernel drops those pages, as memory pressure alone can. The step then read what the device holds,
wrote it back and synced it, and its checkpoint copied what the log's file then held at each frame that the index
names. An outside harness (the branch `tod/tod-1/outside/explore-store-sync-faults/bet-15` at `d76152b6`, the
cases of its test binary `dropped_log_pages` whose names hold `spool`) measured that loss on the default branch by
the roads of one holder, of a second producer that keeps the log and of an append that a kill ended; the same roads
with no drop lost nothing. Under this rule the step's read meets the same bytes and refuses the open.

What keeps the log behind a failed append is the close that the failed call does not reach. The close of the
spool's last connection removes the log, and the failed commit's frames with it, where its close checkpoint runs;
another process's handle on the spool keeps the log, and so does a process that ends inside the failed call.

## How the step reads the index header

Each fact is read in the source of the engine that the workspace's binding compiles in, SQLite 3.54.1, given as
`sqlite3.c:line` of that binding.

- The engine keeps what it admitted in `struct WalIndexHdr` (`sqlite3.c:67193` to `67205`), 48 bytes, in two
  copies at bytes 0 to 47 and 48 to 95 of the index file (`67183`). Recovery (`68420` to `68476`) and each commit
  (`71210` to `71217`) set them.
- The count of admitted frames (`mxFrame`) is the 32-bit word at byte 16 and the checksum of the last admitted
  frame (`aFrameCksum`) the two words at bytes 24 and 28, each in the host's byte order: the engine writes the
  structure as a copy of its memory (`67855`, `67857`). The salts (`aSalt`), bytes 32 to 39, hold the log
  header's bytes 16 to 23 as they stand in the file (`68361`), so the step compares them byte for byte. The
  running checksum is the engine's (`walChecksumBytes`, `67760`): over pairs of 32-bit words, `s1 += w0 + s2` and
  then `s2 += w1 + s1`, wrapping, with the words big-endian where the log header's magic number has its low bit
  set and little-endian otherwise (`68358`, `67941`). It starts over the log header's first 24 bytes (`68364`)
  and goes on, for each frame, over the frame header's first 8 bytes and the page (`67942`, `67943`).
- The engine restarts the index header first, with new salts and a count of 0, and touches the log's file second:
  in a truncating checkpoint (`69337`, `69338`) and ahead of a writer's first frame (`70854`, `71046`). A process
  that ends between the two, or a truncation that fails, leaves a log with its old header and frames beside an
  index that admits none of them, while a connection keeps it. So at a count of 0 the step requires nothing of the
  log.
- Bytes 96 to 99 hold the engine's count of frames that checkpoints have copied into the file (`nBackfill`,
  `67267`), a word in the host's byte order, which the engine keeps at or under the admitted count (`67214`). A
  writer that starts the log again publishes a header with the count 0 and only then clears the copied count
  (`69114`, `69115`); killed between the two, it leaves a stale copied count while a connection holds the index,
  and frames that a later writer commits at numbers under it are not copied by a checkpoint (`69176`, `69208`)
  and are dropped by a truncating one all the same (`69315` to `69338`). The step refuses where the copied count
  stands above an admitted count of 1 or more. At an admitted count of 0 it goes on, and its checkpoint, which
  starts the index header again, clears the copied count (`69337`).
- The engine writes both copies under the write lock (`67846` to `67858`), and a reader that finds them unequal
  runs recovery under that lock (`69573`, `69668` to `69684`). Two copies that differ under the step's lock are no
  state the engine leaves, and the step refuses them.
- A connection whose locking mode was exclusive at its first read of the log keeps the index in its own memory
  (`68626`, `67684`) and cannot leave that mode (`66370`). The kept connection is opened by the crate with no
  locking mode set, so it holds an index file. The connection of the open's check beside a log that holds bytes is
  in the exclusive locking mode and keeps its index in memory; it is closed ahead of the kept connection's first
  read and runs no step. Where the index file cannot be opened or read all the same, the step refuses.
- Every write of the header stands under the write lock (recovery `68309`, `68476`; a commit `71016`, `71217`; a
  restart of the log by a writer `70833` or by a checkpoint `69312`, `69106` to `69114`), which `BEGIN IMMEDIATE`
  takes (`70682`), failing where the header moved since the connection's own read of it (`70693`). So from its
  `BEGIN IMMEDIATE` to its `ROLLBACK` the step reads a header that no connection changes, and the count it
  compares is the count its checkpoint copies, but for a commit between the `ROLLBACK` and the checkpoint, which
  its writer syncs.

## The shared descriptor on the index

The engine holds its locks on the log as `fcntl` record locks on the index file (`unixShmSystemLock`, `45405`),
and the system releases every such lock of a process on a file when the process closes any descriptor on it, as
`161-an-opener-holds-spool-lock-for-the-length-of-open.md` lines 56 to 58 state for the spool's files. A step
that opened the index and closed it would drop the locks of every connection of the process on it, and with them
the shared lock by which another process tells a live index from a stale one; in the outside harness a live
producer died by a bus error behind such a close in 7 of 7 runs, against 0 of 4 with the descriptor kept. So the
crate holds at most one descriptor on the index of each spool file, shared among its handles on that file. Its
list `INDEXES` holds one entry for each such file, keyed by the file's device and inode, with a count of shares
and the descriptor that a step opened. Each attempt of an open takes a share ahead of its first connection and
gives it up at its end, and `create` takes one behind its making of the file. The admission of a kept connection,
`admit`, takes that connection's own, step or no step, while the attempt's stands, and keeps it to the
connection's close; a refused open gives its shares up behind the close of its connections. A share is taken
ahead of the connection's open, since a last handle's close between a connection's first read and a later take
would drop that connection's lock. The step finds the entry by the key of the kept connection's own share, the
file's device and inode, opens the index into it where it holds no descriptor of the file at the index's name,
and reads the 100 bytes through that descriptor with a positioned read; where the kept connection holds no share,
the entry holds a descriptor whose metadata cannot be read, or the index's name is gone, it refuses. The last
share's drop removes the entry and closes its descriptor under the list's lock, since a close outside that lock
can fall behind a new call's open of a second descriptor. A call that can take no share goes on, and a step
behind it refuses. The index's name is the file's path with `-shm` appended to its bytes, by the crate's function
that names the log. A descriptor that the entry holds of a file no longer at the index's name is closed when the
step opens the index anew; under the crate's contract that its handles alone make or replace entries in the
spool's directory, such a file is an index that the engine unlinked at its last connection's close. The cost is
one open descriptor in the process from a step's read of the index to the close of the
last handle on the spool.

Weighed and not taken, one line each:

- A descriptor closed inside the step: its close drops the process's locks on the index, as above.
- A list that keeps the descriptor while the index has a name: two cases of the package `tod` refuse a descriptor
  left under the data directory.
- A read of the engine's mapping of the index through the process's memory file: Linux alone.
- A read through the engine: nothing of 3.54.1 gives the salts or the checksum.
- The reading's count with the last frame's commit mark: it passes a failed append over an earlier failed append
  of the same length.
- The engine admitting the log again, on a connection in its exclusive locking mode with the close checkpoint
  held: built outside the repository for all three stores, it lost nothing in 60 device recordings, but answered
  busy, behind the 5 seconds of the busy timeout, to every second connection on the record store and the blob
  store wherever a log holds a frame; 58 of the 1,027 cases of the three store crates and the package `tod` read
  red under it, 49 by that answer, the port's conformance case of two handles among them; it has no form for an
  adopted connection; and in the spool a handle that joins a live one runs no step under either form. The spool's
  first open holds the directory's lock exclusively and already checks the file through a connection in the
  exclusive locking mode, so that form may fit the spool alone; the outside build of it lost nothing in 6
  recordings of the spool, and the three stores keep one form.

## Why the comparison is with the index header

A log can hold frames that check against its own header and that the engine never admitted. A transaction larger
than the pager's cache writes frames into the log ahead of its commit (`pagerStress`, `sqlite3.c:63662`), each with
the header's salts and the running checksum (`67873` to `67890`); a rollback leaves them in the file (`70742`), and
the next transaction writes its frames at the same offsets (`71045`, `71094`). So where the kernel wrote a
turned-back transaction's frames out and the next append, of no more frames, failed its sync with its pages left
clean, the device holds the turned-back frames where the engine admitted the append's. Their salts are the
header's and their chain holds, so a check of each frame against the log's own chain passes them, and the
checkpoint would copy them into pages that the index names for other frames. The checksum that the engine
admitted is not theirs, so the comparison refuses them. The case of a turned-back write below holds that
difference, and the cases of a drop cannot: zeros behind the device's copy's end fail any chain. The outside
harness lost the spool so under a check of the chain alone. No frame is checked against the log's chain beside the
comparison: no run showed a log that such a check would refuse and the comparison pass.

## What a refusal leaves, and what a later open reads

A refused open has copied no frame: the spool's file keeps its bytes, no checkpoint ran, and the log's file holds
what the step read. The pieces that the step wrote back hold the bytes it read, with no sync behind them. The
engine's index still counts the frames it admitted while a connection holds it. Once the last connection on the
file has ended, the next connection is the first: the engine truncates the index (`sqlite3.c:45556`), finds its
header bad and runs recovery (`69684`) over what the device and the cache then hold. That recovery sets its count
at commit frames alone (`68420`), so it admits a prefix of the log that ends at a commit and no frame of a
turned-back transaction. Every append that the device holds whole, with every frame ahead of it, stands in that
prefix. An append whose own sync passed is such an append, unless an earlier append's failed sync left frames
ahead of it off the device. An append whose sync failed can be absent; that append answered its error.

## Two states beside the drop

- A copied count above an admitted count of 1 or more, at the step. The base's checkpoint copies nothing there,
  takes the frames under the count as copied, and empties the log. The step refuses it.
- A log shorter than its admitted frames. The base refused it at "sync the spool's log" with code 0, behind a
  write-back of the bytes ahead of the cut. The step refuses it at "compare the log with the engine's index" with
  code 0, ahead of the log's first read, with no byte written.

## What changes for a caller

- An open whose step meets a log whose bytes are not the admitted ones answers `Failed` at "compare the log with
  the engine's index" and returns no handle, where it answered `Ok` and copied those bytes into the spool's file.
- While another connection of the engine holds the file, a further open stops at its check ahead of the step,
  with the code 5, as the landed rule has it; the next open that reaches the step runs behind the last
  connection's end.
- Each open that runs the step beside a log that holds admitted frames runs the engine's checksum over the bytes
  it reads to write back. The pull request's description states the step's time on the head and on its base.
- The step makes one statement fewer ahead of its lock. Beside a log that holds bytes and no admitted frame, the
  step writes and syncs nothing ahead of its checkpoint.
- The process holds one open descriptor on the spool's index from a step's read of it to the close of the last
  handle on the spool.

## The evidence

Fourteen unit cases of the crate stop at the compilation of the step's `BEGIN IMMEDIATE`, the first `BEGIN`
behind the directory's sync, through an authorizer on the kept connection that records each transaction
statement and each checkpoint statement it prepares, and the open's sync function, which records each call with
the log's length. At the stop a case writes the device's copy of the log over the live log through a descriptor
of its own: the bytes of an earlier state of that log, with zeros behind the copy's end up to the live log's
length. A refused open answers the comparison's refusal with `BEGIN` and `ROLLBACK` alone from the stop on; with
no connection left on the file the two files hold their bytes of before the open and the device's copy, and a
plain open then reads exactly the deliveries the device holds. The cases are a drop of the last append (refused;
the later open reads `first` and `a`), its control (passed), a drop inside the third piece of a log of four pieces
(refused; every delivery but the last), its control (passed, the record of the log's calls the header's read and
write and then one read and one write of each piece of whole frames), a drop beside a peer that keeps the index
(refused; the next open stops at its check with code 5 while the peer stands), its control, a turned-back write's
frames at an append's place (refused; the later open reads `a` alone), a log header of other salts whose checksum
holds (refused; `first` alone), an index whose name is gone at the step (refused, then the next open runs the step
whole), index header copies that differ over a made index, a copied count above the admitted count (refused),
an index that admits no frame under other salts beside its holder (passed with no sync of the log under the write
lock), and on Linux the shared descriptor's counts through a handle's life and behind a refusal, and a handle that
ran no step keeping its lock on the index behind another handle's step. Seventeen landed cases move by the four
sentences of this rule: the count from the index header under the lock, nothing of the log at a count of 0, a cut
log refused at the comparison's step text, and the write by the header and then pieces of whole frames. The
description names each with its old and its new expectation and the run that showed it red.

## The sentences this narrows

The landed sentences keep their bytes and read as follows. The sentences of entry 295 are quoted from the landed
entry.

- Entry 295, its step 1: "It reads the log's frame count with `PRAGMA main.wal_checkpoint(NOOP)`, which copies
  nothing, and the page size with `PRAGMA main.page_size`." The count is the engine's index header's, read under
  the write lock, and no frame is appended between that read and the write-back. The reading leaves the step, and
  with it the entry's sentence that the count is taken ahead of the lock; the page size is read as before.
- Entry 295, its step 3: "Where the reading counts frames, a read that meets the end of the file before the last
  counted frame refuses the open at "sync the spool's log" with code 0, ahead of the log's sync and of the
  checkpoint, so no frame is copied; where it counts none, a read that meets the end of the file ends the write
  there." A log that ends ahead of its admitted frames is refused at the comparison's step text, ahead of the
  log's first read, with no byte written. Where the engine admitted no frame the step reads nothing of the log.
- Entry 295: "The code judges no frame and holds no checksum." The step runs the engine's checksum over the log
  header and the frames it reads, and compares it and the header's salts with what the engine admitted.
- Entry 295: "The engine keeps its record locks on the spool's file and on the index, so the close of the step's
  descriptor of the log drops none of them." It stands for the log's descriptor. The descriptor on the index is
  shared among the crate's kept connections and closes with the last.
- Entry 295, on the step's answers: "and so is a reading that answers busy or a negative frame count, as the
  engine's reading does where it cannot read the index's header (the row 1, -1, -1)". That answer leaves with the
  reading, and with it the sentence on a reading of 0 frames.
- Entry 295, its limit "Clean pages dropped beside an open handle": "where the kernel drops a frame's clean page
  between the kept connection's rebuild of the index and the write's read of that piece, the write brings back
  the device's bytes, the checkpoint copies them unchecked, and the truncation removes the log, so the spool can
  hold damaged pages behind an open that answered no error." The step refuses that log: it syncs nothing and runs
  no checkpoint, and a later open recovers what the device holds.
- Entry 295, its limit "A file-size limit below the log's frames". The write ends at the last admitted frame, and
  a refusal ahead of the log's read writes nothing. The limit stands for a log whose admitted frames reach the
  process's limit.
- `295-the-engine-s-restart-of-the-log-leaves-a-window.md`: "a later checkpoint copies none of them, and a
  truncating one then drops them". Above an admitted count of 1 or more the step refuses the open; at 0 its
  checkpoint runs and clears the count. The rest of that entry stands, as limit 7 below states.
- `161-an-opener-holds-spool-lock-for-the-length-of-open.md` lines 56 to 58, the rule on record locks and a
  descriptor's close. It stands: the crate closes its descriptor on the index only behind the close of its last
  connection on the spool's file.

## What stays

1. **The states of a log at a first open, and what closes each.** A state is closed where the step copies no
   frame into the spool's file but one whose bytes the engine admitted. With one process and one kept connection
   on a spool, the first five rows are closed; the last three need a second connection on the spool's file.

| State | This rule | The second write | Open |
|---|---|---|---|
| Admitted frames stand in the page cache and no sync has made them durable | keeps it closed | closes it: the step writes the log again and syncs it ahead of the checkpoint | |
| The kernel dropped such frames' clean pages ahead of the step's read, so the device's older bytes stand at their place | closes it: the open is refused and nothing is copied | copies the device's bytes | |
| The device holds a turned-back write's frames at an admitted append's place | closes it | copies them: their own chain holds | |
| A log shorter than its admitted frames | closes it at the comparison's step text, with no byte of the log read | refuses it at its sync's step text, behind a write-back of the bytes ahead of the cut | |
| A copied count above an admitted count of 1 or more, at the step | closes it | copies nothing and empties the log | |
| An index that admits no frame, a count of 0, under salts unlike those of a log that keeps its old header and frames | closed: the step requires nothing of the log and reads and writes none of it, and the engine admits none of its frames | closed | None. Reached on the default branch by five roads beside a holder, run outside the repository: a failed truncation inside a first-use step, or inside the pass at the log's bound; a writer that ends, or whose write fails, between the index header's restart and the log header's write; and a failed sync of the new header whose pages are dropped. No acknowledged write was absent on any, and a comparison that requires the salts at a count of 0 refused a healthy start. |
| The engine's restart window beside a live producer, and a stale copied count that later appends have reached or passed | no | no | The step runs only where the open found no engine connection on the file, so beside a live producer the opener joins and runs no step, and the check cannot fire there. A stale count reads as one that a checkpoint left. |
| Dropped frames beside a second connection on the file that runs a checkpoint of its own while the index counts them, at its close with its close checkpoint on or by the engine's automatic checkpoint | no: a refused open protects the calling connection alone and stands until the last connection on the file has ended; until then a further open stops at its check | no | That connection copies by the unchecked read. The landed precondition in the rustdoc of `create`, "Close other SQLite clients before opening the first handle", stands. |

2. **Bytes 8 to 23 of a frame header.** The engine's checksum covers a frame header's first 8 bytes and its page,
   and no frame's salts or stored checksum. A frame of an earlier generation of the log that holds the same page
   number, the same commit mark and the same page as the admitted frame at its place passes the comparison with
   other bytes there. The step then syncs that frame as it stands, and where power is lost behind the truncating
   checkpoint and ahead of the emptied log's sync, the log comes back and a later recovery stops at that frame,
   so the next checkpoint copies only the frames ahead of it, over pages that the first checkpoint already
   brought further. No run showed such a log.
3. **A read ahead of the step.** The open's checks read the file through the index ahead of the step. Where the
   pages left ahead of those reads, a check can answer its own error first, with nothing copied.
4. **What is read and not measured**, as the section of that name below states.
5. **A healthy log pays the checksum,** as "What changes for a caller" states.
6. **The second write's other limits stand,** as entry 295 states them: storage that tears a sector under the
   second write, ext4's default mount, an emptied log whose sync failed beside a shared holder, and the step's
   other limits as entry 278 states them.
7. **The engine's restart window** stands as the table of limit 1 has it. No run killed a writer between the
   engine's two stores.
8. **A connection of the same process on the spool's file that no handle of this crate owns.** Where the crate's
   last kept connection closes beside it, or an open beside no handle is refused, the close of the shared
   descriptor releases that connection's locks on the index. So does a later handle's close beside a handle whose
   admission could take no entry. No case reads such a connection's locks.
9. **An index kept in the process's memory.** A file system layer of the engine that keeps the index there gives
   the step no index of the kept connection: the step reads the file at the index's name, and refuses where none
   stands. A stale index file at that name whose header admits no frame would pass the step with the log unread.
   No store opens under such a layer.
10. **An index header under a writer's update that does not end.** The step's `BEGIN IMMEDIATE` answers the
    engine's protocol error, code 15, at "empty the spool's log", behind about 10 seconds of the engine's own
    retries; the second write's reading answered busy at once. A writer leaves the copies different only between
    its two writes of them. No case holds the state.

Also out: the record store and the blob store, whose tickets of the same rule stand beside this one; one crate for
what the three adapters' log functions share; the rewrite ahead of the engine's first read; a rule of the
deployment in place of the comparison.

## What is read and not measured

The engine's lines of the sections "How the step reads the index header", "Why the comparison is with the index
header" and "What a refusal leaves, and what a later open reads" are read in its source. The cases write the
device's copy over the log through the test's own descriptor; no case drops a page from a page cache, cuts power
or fails a device. The peer of the case beside a peer is a connection of the test's process. The cases' reads of
the kernel's lock table and the process's descriptors ran on one kernel and one file system. The outside harness
ran an earlier build of this form over the record store and the blob store, 0 acknowledged records absent in 56
recordings; none of those rows ran the spool. No case holds a failed open or read of the index as apart from its
absent name; the index header's two copies differing through an open, which the engine repairs at the step's
`BEGIN IMMEDIATE`; a failed read of the log's length; a log cut between the length's read and a piece's read; the
big-endian order of the checksum's words; a share dropped outside the list's lock, which needs a second thread's
take between the removal and the close; or a share taken behind the connection's open.
