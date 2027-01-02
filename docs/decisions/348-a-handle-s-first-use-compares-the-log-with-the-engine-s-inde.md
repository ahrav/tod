# A handle's first use compares the log with the engine's index and refuses where they differ
Area: Local blob store

Where the kernel drops the clean cached pages of a compartment's log between a handle's admission of that
compartment and the end of its first-use step, the step of "The first use writes the log again before it copies a
frame" (`294-the-first-use-writes-the-log-again-before-it-copies-a-frame.md`) copied pages that the device never
held into the compartment's file, and with no power loss the store lacked acknowledged payloads at every later
start. A put's sync of the log fails and leaves the failed pages clean; the process ends with the log in place; a
connection of the next process admits the log's frames from the cache at its first read; the kernel then drops
those pages, as memory pressure alone can; and the step read what the device holds, wrote it back, synced it and
copied it. The step ran at a handle's first put, so for a handle that reads first that span lasted as long as it
read. An outside harness (branch `tod/tod-1/outside/explore-store-sync-faults/bet-15` at `4eb7281c`) read 16 of 30
acknowledged payloads absent with the drop inside the step and 30 of 30 with the drop behind a handle's reads; the
same stops with no drop lost nothing.

## The form

The first-use block is the function `first_use` of `crates/tod-blob-fs/src/write.rs`, with the lines of the block
of the base, and it sets the mark `used` on the open compartment's entry once it has passed. Under `Full` a
handle's first `put`, a batch among them, calls it behind the root's sync, where no call of that handle has run it
for that compartment; a first `get` or `get_within` calls it ahead of its statement, behind `compare_root`, the
comparison of the root's entry with the kept root handle by device and inode, no link followed, that the root's
sync makes for a put, with no sync. A handle that kept no root handle, or whose root's entry is another, runs no
block at a read, which then answers from its connection as on the base, and its first put answers the root's
landed refusal. The block runs once for a handle and a compartment: a first put behind a `get` that ran it runs
the root's sync alone. Under `NoSync` neither a put nor a read runs it.

Inside the block, `rewrite` does these things in this order:

- it reads the page size with `PRAGMA main.page_size`;
- it runs `BEGIN IMMEDIATE` on the compartment's connection, under that connection's busy handler, and reads that
  the connection has left autocommit;
- it reads the first 100 bytes of the compartment's index through the shared descriptor: both copies of the index
  header and the copied count behind them; where the two copies differ, where the header's `isInit` byte is 0, or
  where the header's checksum over its first 40 bytes in the host's byte order differs from its stored `aCksum`, it
  refuses;
- at an admitted count of 0 it requires nothing of the log and reads and writes none of it;
- else it refuses where the copied count stands above the admitted count, or where the log's file is shorter than
  its header and that many frames;
- else it reads the log's header of 32 bytes through the block's descriptor and compares its salts with the index
  header's, and where they are equal it writes the header back and starts the running checksum over the header's
  first 24 bytes;
- it reads the frames in pieces of whole frames, of at most 1 MiB and of at least one frame; each frame of a piece
  enters the running checksum, and then the piece is written back at its own offset from the buffer that was
  summed;
- behind the last piece it compares the running checksum with the index header's; where they are equal and the log
  header's stored checksum, its bytes 24 to 31, differs from the checksum of its first 24 bytes as two big-endian
  words, it writes the header again with those words, and then it syncs the log;
- it runs `ROLLBACK` on every path behind its read of autocommit.

Where every comparison held, the block runs the pass and the sync of the log, as on the base. Where one failed, the
call answers `Unavailable` with the detail `compare the log with the engine's index failed: other error, code 0`,
the kind of the block's other quarantines, and the handle is quarantined at that step text with the class other and
the code 0: no sync, no pass, nothing copied, and the close checkpoint held by the block's landed hold. The port's
sentence on a read, "`get` returns `Some(bytes)` for a matching `(compartment, hash)` and `None` for a missing
key", binds no error, and `get` returns the port's `Result`: a refused or a busy first `get` answers through it.
Every other answer is the base's: a failed read, write or sync of the log quarantines at `sync the compartment's
log` with the system's code; a busy `BEGIN IMMEDIATE`, and an engine error of class busy of the page size or of the
`ROLLBACK`, is the step's busy answer, `empty the compartment's log failed: busy error, code 5`, with the handle
usable, the first use still owed and no byte written, and the connection's cached pages released; any other engine
error of those statements quarantines at `empty the compartment's log`. A `get` beside a peer's write lock answers
busy behind the connection's busy timeout, 5 seconds on a lazy open.

A `get` or `get_within` on a handle whose fault carries one of the block's three step texts, `empty the
compartment's log`, `sync the compartment's log` and `compare the log with the engine's index`, answers that
quarantine for a compartment whose block has not passed on the handle, an unopened one among them, ahead of any
open, block or statement, as a put does: `Unavailable` with the detail `the handle is quarantined by its first
fault:` and the fault. Where the block has passed, a `get` answers as landed. A `get` that a block's failure leaves
inside its transaction runs the write path's retirement of that connection, as a put does.

The block's sync of the log is an argument of `first_use`, `&dyn Fn(&File) -> std::io::Result<()>`, in the form of
the root's sync of `create`, and both of the block's syncs go through it. A put and a read pass the handle's own
sync; the base's line compiled for tests alone that swapped the log's descriptor at the last sync leaves, so the
shipped block and the tested block are the same lines.

The block's statements, `PRAGMA main.page_size`, `BEGIN IMMEDIATE`, `ROLLBACK`, `PRAGMA busy_timeout` and
`PRAGMA main.wal_checkpoint(TRUNCATE)`, are statements of a first use, as those of an open in
`408-the-three-stores-keep-their-statements-compiled.md`: each stays compiled at each use, none has the text of the
probe, the upsert or the read of `get`, and the blob store keeps the 3 texts that entry counts.

## How the step reads the index header

Each fact is read in the engine's source, SQLite 3.54.1 as the workspace's binding compiles it; lines are
`sqlite3.c:line` of that binding.

- The engine keeps what it admitted in `struct WalIndexHdr` (`67193` to `67205`), 48 bytes, in two copies at bytes
  0 to 47 and 48 to 95 of the index file (`67183`). Recovery (`68420` to `68476`) and each commit (`71210` to
  `71217`) set them.
- The count of admitted frames (`mxFrame`) is the 32-bit word at byte 16 and the checksum of the last admitted
  frame (`aFrameCksum`) the two words at bytes 24 and 28, each in the host's byte order: the engine writes the
  structure as a copy of its memory (`67855`, `67857`). The salts (`aSalt`), bytes 32 to 39, hold the log header's
  bytes 16 to 23 as they stand in the file (`68361`), so the step compares them byte for byte. The running
  checksum is the engine's (`walChecksumBytes`, `67760`): over pairs of 32-bit words, `s1 += w0 + s2` and then
  `s2 += w1 + s1`, wrapping, with the words big-endian where the log header's magic number has its low bit set and
  little-endian otherwise (`68358`, `67941`). It starts over the log header's first 24 bytes (`68364`) and goes on,
  for each frame, over the frame header's first 8 bytes and the page (`67942`, `67943`).
- The log header's stored checksum. Recovery compares the checksum of the log header's first 24 bytes with the two
  words at bytes 24 and 28, read big-endian, and admits no frame of the log where they differ (`68364` to `68370`);
  a writer that starts the log stores those words big-endian (`71057`, `71058`). Where the chain over the header's
  first 24 bytes and the admitted frames equals `aFrameCksum`, those 24 bytes are the ones the engine admitted, so
  their checksum is the value it stored, and the step writes that value where the header holds another.
- Where the admitted count is 0. The engine restarts the index header first, with new salts and a count of 0, and
  touches the log's file second: in a truncating checkpoint (`69337`, `69338`) and ahead of a writer's first frame
  (`70854`, `71046`). A process that ends between the two, or a truncation that fails, leaves a log with its old
  header and frames beside an index that admits none of them, while a connection keeps it. So at a count of 0 the
  comparison requires nothing of the log, its length included, and the step goes on to its pass, which copies no
  frame.
- The copied count. Bytes 96 to 99 hold the engine's count of frames that checkpoints have copied into the file
  (`nBackfill`, `67267`), a word in the host's byte order, which the engine keeps at or under the admitted count
  (`67214`). A writer that starts the log again publishes a header with the count 0 and only then clears the
  copied count (`69114`, `69115`); killed between the two, it leaves a stale copied count while a connection holds
  the index, and frames that a later writer commits at numbers under it are not copied by a checkpoint (`69176`,
  `69208`) and are dropped by a truncating one all the same (`69315` to `69338`). The step refuses where the copied
  count stands above an admitted count of 1 or more; at an admitted count of 0 it goes on, and its pass, which
  starts the index header again, clears the copied count (`69337`).
- Where the two copies differ. The engine writes both under the write lock (`67846` to `67858`), and a reader that
  finds them unequal runs recovery under that lock (`69573`, `69668` to `69684`). Two copies that differ under the
  step's lock are no state the engine leaves: the step refuses, at a count of 0 too.
- Where the header is uninitialized or fails its own checksum. The engine's reader (`walIndexTryHdr`) requires
  `isInit` and the checksum of the header's first 40 bytes in the host's byte order ahead of `mxFrame`, and
  runs recovery under the write lock where either fails. The step requires both too, at a count of 0 as well, so a
  header of zeros refuses. The checks find malformed bytes; an initialized header whose checksum holds passes them
  whether or not it is the bytes the engine maps.
- Where the connection holds no index file. A connection whose locking mode was exclusive at its first read of the
  log keeps the index in its own memory (`68626`, `67684`) and cannot leave that mode (`66370`). The admission
  refuses a connection whose main locking mode is not normal, at `check the locking mode`, and the lazy open sets
  no locking mode. Where the index file cannot be opened or read all the same, the step refuses and copies nothing.
- Why the read is stable under the write lock. Every write of the header stands under the write lock (recovery
  `68309`, `68476`; a commit `71016`, `71217`; a restart of the log by a writer `70833` or by a checkpoint `69312`,
  `69106` to `69114`), which `BEGIN IMMEDIATE` takes (`70682`), failing where the header moved since the
  connection's own read of it (`70693`). So from `BEGIN IMMEDIATE` to `ROLLBACK` the step reads a header that no
  connection changes, and the count it compares is the count its pass copies, but for a commit between the
  `ROLLBACK` and the pass, which its writer syncs.

The descriptor on the index is shared, and closes with the last share. The engine holds its locks on the log as
`fcntl` record locks on the index file (`unixShmSystemLock`, `45405`), and the system releases every such lock of a
process on a file when the process closes any descriptor on it; in the outside harness a live producer died by a
bus error behind such a close in 7 of 7 runs, against 0 of 4 with the descriptor kept. So the crate holds at most
one descriptor on the index of a compartment's file, shared among its handles on that file: the list `INDEXES` of
`crates/tod-blob-fs/src/file.rs` holds one entry for each such file, keyed by the file's device and inode, with a
count of shares and the descriptor that a step opened. Each admission of a compartment takes a `Share`, step or no
step: the lazy open ahead of its connection's open, on a file that the making of a new compartment has published by
then, and `adopt` ahead of its admission. The open compartment keeps it beside its connection, which drops first,
and a refused admission drops it behind the close of its own connection. A share is taken ahead of the
connection's open, since a last handle's close between a connection's first read and a later take would drop that
connection's lock. The step finds the entry by the share's device and inode, opens the index into it where it holds
no descriptor of the file at the index's name, and reads the 100 bytes through that descriptor with a positioned
read; where it finds no entry, or the index's name is gone, it refuses. The last share's drop removes the entry and
closes its descriptor under the list's lock, since a close outside that lock can fall behind a new call's open of a
second descriptor. A call that can take no share goes on, and its step refuses. The index's name is the file's path
with `-shm` appended to its bytes, by the crate's function `sidecar`, for an adopted connection too, whose engine
name the admission holds to that path. The cost is one open descriptor for each compartment's file on which a step
ran, from that step to the drop of the file's last share.

An index whose name names another file than the entry's descriptor arises on one road within the crate: two handles
of one process on one file, where handle 1's first use ran the step, handle 2 took its share ahead of its
connection's first read, handle 1 was dropped and the engine removed the log and the index, and handle 2's
connection made a new index. Handle 2's step then opens the index at its name into the entry, and the old
descriptor, on a file that no connection uses, stays open in the entry beside it until the file's last share drops,
so no descriptor of the crate on that file's index closes while a share of the file stands. The step opens the
index only where its name holds a regular file of one link, no link followed, since a second name can stand on
another file's index, and reads through the opened descriptor only where its device and inode are the name's. A
descriptor whose device and inode differ from the name's, or whose metadata the step cannot read, can stand on
another file's index, which a change of the name between the step's read of the name and its open puts there: the
step keeps it in the process's list `STRAYS` and closes it under the lock of `INDEXES` at the drop of the
process's last share, so its close releases no lock of a connection that a share covers. A name that holds another
file's index of one link at the step's read of it passes both checks (limit 13).

The guard in `copy` reads both of the engine's counters as 32-bit counts through the private function `due`
(commit `8e50832c` of pull request 324), and a -1 in the mark alone runs no pass; the case
`a_pass_is_due_by_the_engines_32_bit_counts` holds its eight rows. The function `counted`, which reads a row as a
32-bit count, stays as `due`'s helper with its case `a_reading_gives_the_engines_32_bit_frame_count`, since the
step's reading, which was its other caller, leaves.

## Weighed and not taken

- A descriptor closed inside the step: its close drops the process's locks on the index.
- A list that keeps the descriptor while the index has a name: two cases of the package `tod` refuse a descriptor
  left under the data directory.
- The reading's count with the last frame's commit mark: it passes a failed put over an earlier failed put of the
  same length.
- The engine admitting the log again, on a connection in its exclusive locking mode with the close checkpoint held:
  built outside the repository, it showed no loss in 60 device recordings, but it answered busy to every second
  connection beside a log with a frame and has no form for an adopted connection.
- A frame checked against the log's own chain beside the comparison (limit 2), a new error variant in place of a
  new step text, and a block that runs again at each `get` behind a refusal: that block would read and write back
  the admitted log under the write lock each time, and one that then passed would give the close setting back on a
  handle whose puts stay refused.

## Why the index header and not the log's own chain

A log can hold frames that check against its own header and that the engine never admitted. A transaction larger
than the pager's cache writes frames into the log ahead of its commit (`pagerStress`, `sqlite3.c:63662`), each with
the header's salts and the running checksum (`67873` to `67890`), where the transaction has written no page of its
own twice; behind such a write the engine writes bytes 8 to 23 of each later frame as zeros and sets them at its
commit (`67895`, `71111`, `70964` to `70986`). A rollback leaves them in the file (`70742`), and
the next transaction writes its frames at the same offsets (`71045`, `71094`). So where the kernel wrote a
turned-back transaction's frames out and the next put, of no more frames, failed its sync with its pages left clean,
the device holds the turned-back frames where the engine admitted the put's. Their salts are the header's and their
chain holds, so a check of each frame against the log's own chain passes them, and the pass would copy them into
pages that the index names for other frames. The checksum that the engine admitted is not theirs, so the
comparison refuses them. The outside harness reached that state by two roads of a batch, one that a kill ended
beside a holder and one refused as too big; a chain check lost every acknowledged payload on both, and the
comparison none.

## What a refusal leaves, and what a later handle reads

A refused call has copied no frame: the compartment's file keeps its bytes, no checkpoint ran, the pieces that the
step wrote back hold the bytes it read with no sync behind them, and the handle's close leaves both files as they
are. Once the last connection on the file has ended, the next one truncates the index (`sqlite3.c:45556`) and runs
recovery (`69684`) over what the device and the cache then hold; it admits a prefix of the log that ends at a commit
(`68420`) and no frame of a turned-back transaction. Every put that the device holds whole, with every frame ahead
of it, stands in that prefix: a put whose own sync passed, unless an earlier put's failed sync left frames ahead of
it off the device. A put whose sync failed can be absent; it answered its error. With the service as the holder and
no second process, a kill inside the failed sync of the log of its source's blob compartment, with that log's pages
gone inside the next start, left the compartment's file malformed on the default branch, each start unhealthy with
stores at its open or at its first delivery, and a delivery that the spool acknowledged without its event, in 8 of 8
rows of the store seat on both roots; under this comparison the store refuses once and the next start opens, in 5 of
5 rows (branch `tod/tod-1/outside/explore-store-sync-faults/bet-19` at `da646107`). The store seat's model cases of
the binary `dropped_log_pages` are read at `8a267ea2` of `tod/tod-1/outside/explore-store-sync-faults/bet-20`.

## What changes for a caller

- A first use beside a log whose bytes are not the admitted ones answers the refusal and quarantines the handle,
  where a first put answered `Ok`, or an engine error of class corrupt at its own probe, with those bytes copied
  into the compartment's file.
- A handle's first `get` of a compartment runs the first-use block under `Full`. It can answer what a first put can
  answer ahead of its statement, and beside a log that holds bytes it writes where the base's `get` wrote nothing.
- On a handle that the block quarantined, a `get` of a compartment whose block has not passed there answers the
  quarantine, and a `get` of a compartment with no file answers the quarantine where it answered `Ok(None)`.
- A healthy log pays the checksum, and a first `get` pays the step.
- The adapter counts the puts a handle took, `puts`, and the service's case
  `a_second_start_puts_no_blob_and_changes_neither_record` reads 0 behind a second start.
- Beside a log that holds bytes and no admitted frame, the step writes and syncs nothing ahead of its pass. From a
  step's read of an index to the close of the last handle on its file, the process holds one open descriptor on
  that index.
- Under `Full`, a first use beside a log that holds bytes, where the index's name holds a regular file of more than
  one link, answers the comparison's refusal (`Unavailable`, the step `compare the log with the engine's index`,
  class other, code 0), quarantines the handle and holds its close checkpoint; a second name of the log's own entry
  answers a usable `Unsupported`, as the 312 entry states.
- Under `Full`, a first `get` or `get_within` whose root comparison holds, beside a log that holds bytes, runs the
  handle's first `pass` where its comparison and sync pass, and that `pass` drops a busy handler that the caller set
  on an adopted connection under the handle's lock. The `adopt` documentation identifies both the put and the read that runs `first_use`.
  A closure whose `Drop` waits on the same handle deadlocks that handle at that `get` too.

## Limits

1. The states of a compartment's log at a first use, and what closes each. A state is closed where the handle
   copies no frame into the compartment's file but one whose bytes the engine admitted.

| State | This entry | The second write | Open |
|---|---|---|---|
| Admitted frames that no sync has made durable, at a handle's first put | keeps it closed | closes it: the step writes the log again and syncs it ahead of the pass | |
| The same, at a handle that reads ahead of its first put | closes it: the first `get` runs the step | no: the handle reads through them | |
| The log's bytes are not the admitted ones: the kernel dropped clean pages ahead of the step's read, a turned-back transaction's frames stand at an admitted put's place, the log is shorter than its admitted frames, or the copied count stands above an admitted count of 1 or more | closes each: the call is refused and nothing is copied | no: it copies the device's bytes, or in the last state copies nothing and empties the log | |
| An index that admits no frame, a count of 0, under salts unlike those of a log that keeps its old header and frames | closed: the step requires nothing of the log and reads and writes none of it, and the engine admits none of its frames | closed | None. Reached on the default branch by five roads beside a holder, run outside the repository; no acknowledged write was absent on any, and a comparison that required the salts at a count of 0 refused a healthy start. |
| A count of 0 with no frame in the log | closed: no step runs where the log holds no byte, and the step at a count of 0 reads nothing of it | closed | None. The case of a peer's truncation ahead of the lock holds it. |
| A handle between its admission and its first use | no | no | It holds frames that no sync of its own covers and copies none: its close checkpoint is held. |
| A stale copied count that later puts have reached or passed | no | no | It reads as a count that a checkpoint left. It needs a writer killed inside the engine's restart of the log while another connection keeps the index. |
| Dropped frames beside a second connection that runs a checkpoint of its own while the index counts them, at its pass, at its close or by the engine's automatic checkpoint | no: a refusal protects the calling handle alone, and every further first use meets it until the last connection on the file has ended | no | That connection copies by the unchecked read. No case runs a peer that copies. Where such a peer copied frames ahead of the drop, a refusal leaves the log in place, and the next first connection's recovery can admit a prefix shorter than the frames the peer copied, whose next pass then copies that prefix over pages the peer had written; at a copied count equal to the admitted count the comparison guards no copy. The state needs a second connection on the compartment's file, and the service opens each compartment once. |

The last two rows need a second connection on the compartment's file. With one process and one handle on a root,
every state of the table that can arise is closed once the handle's first call on that compartment has returned.

2. Bytes 8 to 23 of a frame header, and a change that the checksum cannot tell. The engine's checksum covers a frame
   header's first 8 bytes and its page, and no frame's salts or stored checksum. A frame of an earlier generation
   with the admitted frame's page number, commit mark and page passes the comparison, and so does a change of a
   page that leaves the engine's sum equal, as the moved cases of the cached pages make one. The log header's stored
   checksum, its bytes 24 to 31, stands outside the comparison's refusals: behind a verified chain the step writes it
   anew, as the checksum of the header's first 24 bytes in two big-endian words, ahead of the log's sync, so a stop
   inside the pass leaves a header the engine's recovery admits. The step writes each frame's bytes 8 to 23 back as
   it read them, so a frame whose salts or stored checksum are not the ones the engine's recovery computes for it,
   a frame of an earlier generation among them, passes the comparison. Behind a stop inside the pass that leaves
   the log to a recovery that rebuilds the index from it, that recovery admits the frames ahead of such a frame
   alone (`67919` to `67921`, `67944` to `67948`), and a later frame's page stands only where the pass copied it
   into the file ahead of the stop; a pass that ends with the log truncated leaves no log to recover. Read in the
   engine's source, not run.
3. A read ahead of the step. The admission's checks read the file through the index ahead of the first use; where
   the pages left ahead of those reads, a check can answer its own error first.
4. What is read and not measured: the section below.
5. A `get` under a replaced root, and under `NoSync`, runs no block and reads as the base does.
6. The second write's other limits stand, as its entry states them: storage that tears a sector under the second
   write, ext4's default mount, the close of a handle admitted beside an empty log, and a failed `create`.
7. A connection of the same process on a compartment's file that no handle of this crate owns, a caller's
   connection ahead of `adopt` among them. The close of the shared descriptor, with the crate's last connection on
   the file, releases that connection's locks on the index. So does a later handle's close beside a compartment
   admitted with no share. `adopt` takes its share as its first act, ahead of its configuration calls and its wait
   for the handle's lock, and the close of a descriptor that `header` opened waits for the file's last share; from
   the connection's first read to `adopt`'s entry the duty stays the caller's, and a last share that drops in that
   span releases the connection's locks all the same.
8. An index kept in the process's memory. Under a file system layer of the engine that keeps the index there, the
   step reads the regular file at the index's name, which is no index of that connection. Where no file stands
   there, a step beside a log that holds bytes refuses. Beside a file that an earlier connection left, the step
   compares the log with that file's header, and it passes where that header is initialized, its checksum holds and
   the log matches it; at that header's count of 0 the step reads none of the log, and the pass copies what the
   connection's own index admitted. `adopt`'s duty to open the connection on the engine's default file system, and
   the lazy open's own connection on that file system, keep the store out of this state.
9. Frames that a batch spilled stay in the log behind a refused or an ended batch, and under a later commit they are
   what the device holds: the first-use step refuses over them and copies nothing.
10. A writer's update of the index header that outlasts the engine's retries. The step's `BEGIN IMMEDIATE` answers
    the engine's protocol error, code 15, and the block quarantines, where the base's reading answered busy.
11. A handle that a put quarantined outside the block, at the root's sync or at a write, still runs an owed block at
    a `get`. Where that block refuses, the fault stays the earlier one and each further `get` of that compartment
    runs the block again. The put that fails at the root's sync is the put whose block is then owed, so one handle of
    one process reaches this state, and each further `get` costs one step under the write lock. No case holds this.
12. A first use whose comparison and sync pass and whose truncating pass an older reader holds back answers busy
    with the block still owed, so each retried `get` or put that takes the write lock reads, writes back and syncs
    the admitted log again and waits for its connection's busy timeout again, as the second write's limit 3 states
    for a retried first put. A first `get` beside N admitted frames reads and writes back 32 + N x (page size + 24)
    bytes under the write lock, syncs the log, runs the truncating pass and syncs it again; the service's start
    pays it at its first read of a compartment. The description times a first put beside an empty log and beside
    one log of about 1,000 frames, as medians with no spread, and reports no timing of a first `get`, whose one
    comparison it withdrew, of a call retried behind a held pass, or of the service's start to readiness.
13. A name that holds another file's index. Where a writer outside the crate moves another file's index, of one
    link, onto a compartment's index name ahead of the step's read of that name, the step reads that header as the
    compartment's and keeps that descriptor in the file's entry, which closes it at the drop of the file's last
    share; that close releases the process's locks on the other index while that index's connections stand. The
    step's checks read the name ahead of the open and refuse a second name that stands at that read. The root's
    namespace duty, which the crate text places on the caller, keeps the store out of this state. The case
    `a_descriptor_on_a_replaced_index_stays_open_until_the_files_last_share` moves a compartment's own index to
    another name under its connections and leaves another file with the same header at the index's name; no case
    moves another file's index onto a compartment's index name.

## Read in the engine's source and not measured

The engine's lines of the sections on the index header, on the log's own chain and on what a refusal leaves are read
in its source. The cases write the device's copy over the log through the test's own descriptor at the step's
`BEGIN IMMEDIATE`; no case drops a page from a page cache, cuts power or fails a device. The cases of a failed sync
of the written log and of a refusal by the checksum, and the moved case of a failed final sync, reach the block's
sync through its function argument; the case `a_first_get_syncs_the_log_through_the_handles_sync_ahead_of_the_pass`
reaches it through a first `get` and the handle's sync, and the case
`a_changed_stored_checksum_of_the_log_header_is_written_anew_ahead_of_the_sync` reads the log header at that sync
behind a change of its stored checksum; no case stops the process inside the pass and runs the engine's recovery
over the header it leaves. The case `a_stray_on_another_files_index_closes_once_no_share_stands` places a
descriptor on another file's index in `STRAYS` through the list's own function and drops the requesting file's
last share ahead of the other file's; no case changes an index's name between the step's read of it and its open,
so no case reaches `header`'s retention in `STRAYS`. The engine of this host writes a log whose magic number has
its low bit clear, so the case `a_log_whose_magic_names_big_endian_checksums_is_summed_big_endian` builds its log
of one frame and its index header itself, by the engine's lines above, and no engine wrote them. The cases' reads
of the kernel's lock table and of
`/proc/self/fd` ran on one kernel and one file system, Linux on aarch64 over XFS. A rebuild of the index behind the
`ROLLBACK` needs a writer that changed the header in between, whose frames stand behind its own sync; that is read
in the engine's source and not run. A log at its bound, all admitted and none copied behind a peer that reads for
long, is unmeasured for this store. No bench target of the six measures runs the step beside a log that holds bytes:
`recovery_throughput` puts its blobs into the in-memory blob store beside its SQLite record store on disk; the
footprint pair (`bytes_per_event`, `hot_bytes`) puts through a file store under `NoSync`, which runs no first-use
block; the burst pair's first use meets an empty log, where the block runs no comparison; and
`cost_per_accepted_report` prints a budget and runs no store. So the measure gate's readings observe neither the
comparison's cost nor a first `get`'s step.

The mutation runs of the pull request ran cargo-mutants 27.1.0 with `.cargo/mutants.toml` over the five production
files of the crate that this entry's code changes (`file.rs`, `lib.rs`, `read.rs`, `root.rs` and `write.rs`), each
mutant judged by the crate's cases under nextest, and over the changed lines alone; the run figures stand in the
pull request's text. Every mutant that builds on a line this entry's code changes failed a case before the stage
added one. Sixteen mutants passed every case, each on a line this entry leaves as it was, and the stage added three
cases that seven of them fail. `a_marker_name_made_behind_the_emptiness_check_answers_path_exists` makes the
marker's private name, and in a second leg the marker's name, through the function that opens the root's handle,
behind `create`'s check that the root is empty: `create` answers `PathExists` and leaves the one name it found.
`a_private_marker_name_past_the_path_bound_answers_the_markers_step` creates under a root where the marker's name
fits the path bound of 4,095 bytes and its private name passes it: `create` answers `Failed` at `create the marker`
with code 36 and leaves the root empty. `a_private_name_past_the_path_bound_answers_the_metadata_step_and_stays`
moves a root that holds a builder's private name of 70 bytes under a deep directory where that name passes the path
bound: a `get` answers `Unavailable` at `read a compartment file's metadata` with code 36, and the name stays. The
last two are built on Linux alone. Nine stay. Seven stand as the pull requests of the entries 263, 292 and 294
answer them: the mode test of `opened` (two), the open flags of `open_file` (three), the handler's `<` read as `<=`
in `pass`, and the guard of `empty` read as `true`. Two guards read as `true` differ from the tree only where
another process acts between two lines: the guard of the marker's link in `make`, where the link fails by an error
other than `AlreadyExists`, and the guard of the metadata read in `leftovers`, where a private name leaves the root
between the listing and that read. Two mutants of the handler in `pass` run to the time limit and stand outside
that count, as the pull request of entry 292 states them. The tool lists no mutant for a statement's text, the
order of two calls, a call's argument or a constant's use, so the probe's planted defects stand for those.

## The sentences this entry narrows

The second write's entry is quoted from its landed words in
`294-the-first-use-writes-the-log-again-before-it-copies-a-frame.md`.

| Sentence | How it reads now |
|---|---|
| The second write's entry: "Ahead of the step's pass it reads the log's frame count with `PRAGMA main.wal_checkpoint(NOOP)`", "The frame count is the reading's, taken ahead of the lock", and "A reading whose row has a nonzero status, or a frame count of -1, answers busy with code 5" | The count is the index header's, read under the write lock. The reading and its answers leave the step; the page size is read as before. |
| The same entry: "up to the log's length that the descriptor reads under the lock" and "The clamp takes a log that a writer outside the crate cut short the same way, with no check of why it is short" | Behind a peer's truncating checkpoint the count under the lock is 0, and the step reads and writes nothing. The bound by the file's length leaves: a log shorter than its admitted frames is refused with no byte written. |
| The same entry: "The code judges no frame and holds no checksum." | The step runs the engine's checksum over the log header and the frames it reads, and compares it and the header's salts with what the engine admitted. |
| The same entry, its limit "A rebuild of the index behind the reading": "the rebuild can expose frames past the count" | The count is read under the write lock, with the two copies equal; a rebuild behind the `ROLLBACK` needs a writer that changed the header in between, whose frames stand behind its own sync. Read in the engine's source, not run. |
| The same entry: "So a handle that only reads beside such a log, or whose first use there is still owed, answered busy or failed, closes with no checkpoint" | It holds for a handle that makes no call there, or whose first use is owed, answered busy or failed. A handle's first `get` is its first use and runs the step. |
| The same entry: "The step at a handle's first `get`, which would make a handle that only reads write to the file and to the log, is not taken either.", and its limit "A log left by a reader" | This entry takes the step at a first `get`, and that limit leaves under `Full`: the reader's first `get` empties the log. |
| The same entry, its limit "A page dropped ahead of the write": "the write reads the device's older bytes back, writes them again, and the pass copies them unchecked", and the crate text's "`empty` can copy older bytes" | The step refuses that log, syncs nothing and runs no pass, and a later handle recovers what the device holds. The check of the log's checksums and the step at a first `get`, which the entry's last sentence leaves outside it, are this entry. |
| The crate text, `crates/tod-blob-fs/src/lib.rs`: "The adapter opens the log alone beside the engine"; `38-the-engine-files-stand-at-0600-whatever-the-umask.md` 15 to 17: "closing any descriptor of a file releases every POSIX lock the process holds on it, and the engine holds the locks of the log on the index"; and `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md` 43 to 44: "the lock that marks a live peer stands on the index, which the adapter does not open" | The adapter opens the log and, to read its header, the index, whose descriptor it closes only behind the close of its last connection on that file; it reads no lock of it. The hazard and the repair stand as written. |
| The crate text: "while `get` still answers", of a quarantined handle | A `get` still answers where the compartment's block has passed on that handle, and on a handle that another step quarantined. On a handle that the block quarantined, a `get` of a compartment whose block has not passed answers the quarantine. |
| `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md` 202 to 203, "handle's first put or batch into the compartment runs the step ahead of its probes", and the crate text's "runs the handle's first-use syncs through the path `put` uses" | Behind a `get` that ran the block, a put or a batch runs the root's sync alone. |
| `38-two-durability-modes.md` 49 to 50, on "the checkpoint at the last close of a connection that only read" | Under `Full` a handle that read has run its first use. The sentence holds under `NoSync`, and for a handle that made no call. |
| `312-a-compartment-s-file-is-admitted-by-its-type-its-owner-and-i.md` 107 to 108: "A handle's first put in a compartment syncs the root and, under `Durability::Full`, opens the log's entry by its name to sync it." | A handle's first put syncs the root. Under `Full` the first of a handle's put, `get` or `get_within` on the compartment whose root comparison holds opens the log's entry by its name to sync it; a put behind a `get` whose block passed syncs the root alone. |
| `38-a-restore-places-the-marker-last-behind-the-syncs.md` 24 to 25 and `38-the-root-s-namespace-and-the-engine-files-that-travel-togeth.md` 22 to 24, as the row of `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md` reads them: "The first put of a handle syncs the root and the log, and its checkpoint syncs the file where the index has frames not marked as copied" | Under `Full` the first use of a handle, a first put or a first `get`, syncs the log, and its pass syncs the file where the index has frames not marked as copied; the first put syncs the root. The restore's syncs stay the caller's duty. |
| `38-the-quarantine-and-its-results.md` 14 to 15: "and a later `get` on the compartment opens the file again through the checks; that connection serves reads alone, since the handle puts nothing more" | Where the fault's step stands outside the first-use block, a later `get` opens the file again through the checks and, under `Full` with the block owed and the root in place, runs the block. Where the fault's step is one of the block's three, a `get` of a compartment whose block has not passed on the handle answers the quarantine and opens nothing. |
| `38-two-durability-modes.md` 28 to 29: "Before a handle's first put into a compartment returns, the handle syncs the root and then, under `Full` alone, the compartment's log through a descriptor of its own"; `38-after-a-failed-sync-inside-commit.md` 7: "the first put of each handle into the compartment syncs the log before it acknowledges anything"; and `225-the-compiled-in-engine-is-built-to-call-fdatasync.md` 34 to 35: "on a compartment's log before the first put of each open of it" | Under `Full` the first use of a handle, a first put or a first `get` whose root comparison holds, syncs the log ahead of any acknowledgment. A put behind a `get` whose block passed syncs the root alone, and the log's sync stands behind that `get`. |
| `38-two-durability-modes.md` 31 to 32: "The log is the one engine file the adapter opens beside the engine" | Beside a log that holds bytes the adapter also opens the index to read its header, as the row of the crate text above reads. |
| `294-the-first-use-writes-the-log-again-before-it-copies-a-frame.md` 42 to 44: "a caller's rollback hook on an adopted connection runs at each attempt of a first put under `Full` whose `BEGIN IMMEDIATE` takes the write lock beside a log that holds bytes" | It runs at each attempt of a first use under `Full` whose `BEGIN IMMEDIATE` takes the write lock beside a log that holds bytes, a first `get` whose root comparison holds among them. |
| `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md` 216 to 218: "Beside a reader behind the log's end each retried first put under `Full` releases the unpinned cached pages of the handle's connection, and of its shared cache, since the first use stays owed." | Beside such a reader each retried first use under `Full`, a retried first `get` among them, releases those pages while the first use stays owed. |
| `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md` 161 to 166: "A handle's first put into a compartment under `Full`, beside a log that holds bytes, takes the engine's checkpoint lock and write lock once and waits for readers" and "the next put into the compartment runs the root's sync and its comparison again, and then the step" | A first `get` under `Full` whose root comparison holds, beside a log that holds bytes, takes those locks as a first put does, and behind a busy step the next put or `get` into the compartment runs the block again. |

The lines 29 to 30 of `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md`, on a quarantined handle's close,
stand whole. Its line 4, the first put as the step's place, and line 7 of `38-the-quarantine-and-its-results.md`,
"`get` still answers", read as the rows of `226` and of the crate text above.
