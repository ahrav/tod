# The first open compares the log with the engine's index
Area: Intake spool

The step that `278-an-open-that-finds-no-live-connection-empties-a-log-that-hol.md` gives `IntakeSpool::open`,
and that `295-the-first-open-writes-the-log-again-before-it-copies-a-frame.md` gives its second write, now
compares what it reads of the log with what the engine admitted before it syncs the log or copies a frame. The
step runs where it ran: at a first handle's open, and at an open under the shared lock whose check found no
engine connection on the file, beside a log that holds bytes. Its function `rewrite` does these things in this
order:

1. It reads the page size with `PRAGMA main.page_size`.
2. It runs `BEGIN IMMEDIATE` on the kept connection, which takes the engine's write lock under the connection's
   busy timeout.
3. It reads the 100 bytes at the head of the engine's index (`spool.db-shm`): both copies of the index header
   and the copied count behind them. Where the two copies differ, where the header's version word is not
   3007000, its byte 12 is not 1 or its checksum over its first 40 bytes differs from its words at bytes 40 and
   44, or where the index cannot be read, it refuses.
4. Where the header admits no frame, it reads and writes nothing of the log.
5. Else, where the copied count stands above the admitted count, or the log's file is shorter than its header
   and the admitted frames, it refuses and writes nothing.
6. Else it reads the log's header of 32 bytes, refuses where its salts differ from the index header's, writes it
   back and starts the engine's running checksum over its first 24 bytes.
7. It reads the admitted frames in pieces of whole frames, of at most 1 MiB and of at least one frame. Each frame
   of a piece enters the running checksum over its frame header's first 8 bytes and its page, and then the piece
   is written back at its own offset from the buffer that was summed, with no second read of it.
8. Behind the last piece it refuses where the running checksum differs from the index header's checksum, and
   else syncs the log through the function that takes the open's other syncs.
9. It runs `ROLLBACK` on every path behind the `BEGIN IMMEDIATE`.

Where every comparison held, the step runs its truncating checkpoint and syncs the emptied log, as entries 278
and 295 have them. A refusal answers `OpenError::Failed` at "compare the log with the engine's index" with code
0, runs no sync of the log and no checkpoint, and closes the kept connection with its close checkpoint held, as
entry 278's failures of the step do. The other answers stand: a busy `BEGIN IMMEDIATE` answers `Failed` at "empty
the spool's log" with code 5 and the spool usable, an engine error of the page size, of `BEGIN IMMEDIATE` or of
`ROLLBACK` answers there with the engine's code, and a failed read, write or sync of the log, its length's read
among them, answers `Failed` at "sync the spool's log" with the system's code, 0 for a log that ends inside a
piece behind the length's read. The new step text was weighed against the step's two texts: a log that differs
from what the engine admitted is neither an engine error nor a failed read, write or sync. No variant, field or
public item is added. The step's read of one byte through the log's descriptor, by which entry 278 finds a log
that holds bytes, does not change.

## The loss it ends

An append's sync of the log can fail and leave the failed pages clean, in the page cache and not on the device.
Where the process then ends with the log in place, the next first open's kept connection admits the log's
frames from the cache at its first read. Where the kernel drops those clean pages between that read and the
step's own read of the log, as memory pressure alone can, the step read what the device held, wrote it back and
synced it, and its checkpoint copied what the log then held at each frame that the index names. With no power
loss every later append of that spool then failed at a read with an engine error of the class corrupt. An
outside harness (the branch `tod/tod-1/outside/explore-store-sync-faults/bet-15` at `d76152b6`, the cases of its
test binary `dropped_log_pages` whose names hold `spool`) measured that loss on the default branch by three
roads: one holder, a second producer that keeps the log, and an append that a kill ended. The same roads with no
drop lost nothing. A fourth road needs no second process: the service alone can leave the spool's file
malformed behind a kill inside the failed sync of its acknowledgement, where the spool's log pages leave
between the next start's recovery and the second write's read; every append then answered `Unavailable` and
every start returned 1, in 4 of 4 rows. The model case
`the_service_alone_opens_where_the_spools_log_pages_leave_behind_a_kill_inside_the_failed_sync_of_its_acknowledgement`
of that harness's test binary, on the branch `tod/tod-1/outside/explore-store-sync-faults/bet-19` at `ceae726e`,
is red over the spool crate of the default branch and green over this entry's. Under this entry the step
refuses that log and copies none of it.

A failed append's close: the append answered its error, and where the spool's last connection closes cleanly
the log leaves with it, the failed commit's frames among them, so the next open finds no log. What keeps the log
is a connection that does not close cleanly, the process's end inside the append among them, and another
process's handle on the spool, beside which the failed handle's close is not the last.

## How the step reads the index header

Lines of the engine are given as `sqlite3.c:line` of the binding the workspace compiles in, SQLite 3.54.1.

- The engine keeps what it admitted in `struct WalIndexHdr` (`sqlite3.c:67193` to `67205`), 48 bytes, in two
  copies at bytes 0 to 47 and 48 to 95 of the index file (`67183`). Recovery (`68420` to `68476`) and each
  commit (`71210` to `71217`) set them.
- The count of admitted frames (`mxFrame`) is the 32-bit word at byte 16 and the checksum of the last admitted
  frame (`aFrameCksum`) the two words at bytes 24 and 28, each in the host's byte order: the engine writes the
  structure as a copy of its memory (`67855`, `67857`). The salts (`aSalt`), bytes 32 to 39, hold the log
  header's bytes 16 to 23 as they stand in the file (`68361`), so the step compares them byte for byte. The
  running checksum is the engine's (`walChecksumBytes`, `67760`): over pairs of 32-bit words, `s1 += w0 + s2`
  and then `s2 += w1 + s1`, wrapping, with the words big-endian where the log header's magic number has its low
  bit set and little-endian otherwise (`68358`, `67941`). It starts over the log header's first 24 bytes
  (`68364`) and goes on, for each frame, over the frame header's first 8 bytes and the page (`67942`, `67943`).
- The engine restarts the index header first, with new salts and a count of 0, and touches the log's file
  second: in a truncating checkpoint (`69337`, `69338`) and ahead of a writer's first frame (`70854`, `71046`).
  A process that ends between the two, or a truncation that fails, leaves a log with its old header and frames
  beside an index that admits none of them while a connection keeps it. So at a count of 0 the comparison
  requires nothing of the log: it reads no byte of it, its length included, and the step goes on to its
  checkpoint, which copies no frame.
- Bytes 96 to 99 hold the engine's count of frames that checkpoints have copied into the file (`nBackfill`,
  `67267`), a word in the host's byte order, which the engine keeps at or under the admitted count (`67214`). A
  writer that starts the log again publishes a header with the count 0 and only then clears the copied count
  (`69114`, `69115`); killed between the two, it leaves a stale copied count while a connection holds the index,
  and frames that a later writer commits at numbers under it are not copied by a checkpoint (`69176`, `69208`)
  and are dropped by a truncating one all the same (`69315` to `69338`). The step refuses where the copied count
  stands above an admitted count of 1 or more. At an admitted count of 0 it goes on, and its checkpoint, which
  starts the index header again, clears the copied count (`69337`).
- The engine writes both copies under the write lock (`67846` to `67858`), and a reader that finds them unequal
  runs recovery under that lock (`69573`, `69668` to `69684`). Two copies that differ under the step's lock are
  no state the engine leaves, so the step refuses them, at a count of 0 too.
- The engine's reader takes a header only where its copies are equal, its `isInit` byte 12 is not 0 and the
  checksum over its first 40 bytes, with the words in the host's byte order, equals its `aCksum` words at bytes
  40 and 44 (`69573` to `69582`); every write of the header sets `isInit` to 1 and the version word at byte 0
  to 3007000 (`67851` to `67853`). The step requires equal copies, the checksum and the two values that every
  write stores, byte 12 at 1 and the version at 3007000, which is stricter than the reader's test of byte 12,
  so a header of zeros or of other malformed bytes refuses where it would read as a count of 0. These checks
  refuse malformed bytes alone: they do not bind the file the step reads to the engine's mapping of it, and a
  stale header that is valid in itself passes them. The step's positioned read meets the engine's stores
  through that mapping because the system keeps one page cache for a file's mapping and its reads.
- A connection whose locking mode was exclusive at its first read of the log keeps the index in its own memory
  (`68626`, `67684`) and cannot leave that mode (`66370`). The kept connection is opened with no locking mode
  set, so it holds an index file. The connection of the open's check beside a log that holds bytes is in the
  exclusive locking mode and keeps its index in memory; it closes ahead of the kept connection's first read and
  runs no step. Where the index file cannot be opened or read all the same, the step refuses.
- Every write of the header stands under the write lock (recovery `68309`, `68476`; a commit `71016`, `71217`;
  a restart of the log by a writer `70833` or by a checkpoint `69312`, `69106` to `69114`), which
  `BEGIN IMMEDIATE` takes (`70682`), failing where the header moved since the connection's own read of it
  (`70693`). So from its `BEGIN IMMEDIATE` to its `ROLLBACK` the step reads a header that no connection changes:
  the admitted count, the salts and the checksum it compares stand, and its checkpoint copies up to that
  admitted count, but for a commit between the `ROLLBACK` and the checkpoint, which its writer syncs. The
  copied count behind the header is no part of it: a second connection's checkpoint can move it without the
  write lock, the open state of limit 1, and it never moves above the admitted count.

The engine holds its locks on the log as `fcntl` record locks on the index file (`unixShmSystemLock`, `45405`),
and the system releases every such lock of a process on a file when the process closes any descriptor on it. In
the outside harness a live producer died by a bus error behind such a close in 7 of 7 runs, against 0 of 4 with
the descriptor kept. Entry `161-an-opener-holds-spool-lock-for-the-length-of-open.md` names the hazard in its
lines 56 to 58, and that rule stands: the crate closes its descriptor on the index only behind the close of its
last connection on the spool's file. So the crate shares its descriptors on the index of each spool file among
its handles on that file: a list of the crate holds one entry for each such file, keyed by the file's device
and inode, with a count of shares and the descriptors that a step opened. Each attempt of an open
takes a share ahead of its first connection and gives it up at its end, and `create` takes one behind its making
of the file. The admission of a kept connection takes that connection's own, step or no step, while the
attempt's share stands, and keeps it to the connection's close; a refused open gives its shares up behind the
close of its connections. The step finds the entry by the file's device and inode, opens the index into it where
it holds no descriptor of the file at the index's name, and reads the 100 bytes through that descriptor with a
positioned read; where it finds no entry, or the index's name is gone, it refuses. The last share's drop removes
the entry and closes its descriptors under the list's lock, since a close outside that lock can fall behind a
new call's open of a second descriptor. A call that can take no share goes on, and a step then refuses. Where
the index keeps one inode while an entry lives, the entry holds one descriptor. Where the engine removes the
index's name at its last connection's clean close (`sqlite3.c:46193`) and a later connection makes a new index
while a share stands, the next step opens a descriptor on the new inode and the entry keeps the old one beside
it. In the engine's own removal no connection holds the old inode, and a close of it would release no lock; the
step cannot tell that state from an index name that another actor removed or replaced under a live connection,
where the close would release that connection's record locks, so it closes neither. The cost is those open
descriptors on the index, and the blocks of a removed index that a kept descriptor holds allocated, from a step's
read of each to the drop of the last share, an open's attempt share among them, which comes behind the close of
the last handle on the spool.

Weighed and not taken:

- A descriptor on the index closed inside the step: the close drops the process's record locks on the index.
- A list that keeps the descriptor while the index has a name: two cases of the package `tod` refuse a
  descriptor left under the data directory.
- A read of the engine's mapping of the index through the process's memory file: it stands on Linux alone.
- A read through the engine: nothing of 3.54.1 gives the salts or the checksum of the index header.
- The reading's count with the last frame's commit mark: it passes a failed append over an earlier failed
  append of the same length.
- The engine admitting the log again, on a connection in its exclusive locking mode with the close checkpoint
  held: built outside the repository for all three stores, it lost nothing in 60 device recordings, but every
  second connection on the record store and the blob store met a busy answer behind the 5 seconds of the busy
  timeout wherever a log held a frame, and 58 of the 1,027 cases of the three store crates and the package `tod`
  were red under it, 49 by that answer, the port's conformance case of two handles among them. It has no form for
  an adopted connection, and in the spool a handle that joins a live one runs no step under either form.

## Why the comparison is with the index header

A log can hold frames that check against its own header and that the engine never admitted. A transaction larger
than the pager's cache writes frames into the log ahead of its commit (`pagerStress`, `sqlite3.c:63662`), each
with the header's salts and the running checksum (`67873` to `67890`); a rollback leaves them in the file
(`70742`), and the next transaction writes its frames at the same offsets (`71045`, `71094`). So where the kernel
wrote a turned-back transaction's frames out and the next append, of no more frames, failed its sync with its
pages left clean, the device holds the turned-back frames where the engine admitted the append's. Their salts are
the header's and their chain holds, so a check of each frame against the log's own chain passes them, and the
checkpoint would copy them into pages that the index names for other frames. The checksum that the engine
admitted is not theirs, so the comparison refuses them. The outside harness lost the spool so under a check of
the chain alone.

## What a refusal leaves and what a later open reads

An open that the comparison refuses has copied no frame: the spool's file keeps its bytes, no checkpoint ran, and
the log's file holds what the step read. The pieces that the step wrote back hold the bytes it read, with no sync
behind them. The
engine's index still counts the frames it admitted while a connection holds it. Once the last connection on the
file has ended, the next connection is the first: the engine truncates the index (`sqlite3.c:45556`), finds its
header bad and runs recovery (`69684`) over what the device and the cache then hold. That recovery sets its count
at commit frames alone (`68420`), so it admits a prefix of the log that ends at a commit and no frame of a
turned-back transaction. Every append that the device holds whole, with every frame ahead of it, stands in that
prefix. An append whose own sync passed is such an append, unless an earlier append's failed sync left frames
ahead of it off the device. An append whose sync failed can be absent; that append answered its error.

While another connection of the engine holds the file, a first handle's open stops at its check ahead of the step
with the code 5 behind its retries to the busy timeout, as
`67-the-spool-directory-s-own-lock-admits-a-handle.md` has it, and the next open that reaches the step runs
behind the last connection's end.

Beside the drop the comparison refuses two states that the step met before it:

- A copied count above an admitted count of 1 or more. The step before this entry ran its checkpoint there, which
  copies nothing and empties the log.
- A log shorter than its admitted frames. The step before this entry refused it at "sync the spool's log" behind a
  write-back of the bytes ahead of the cut; it is now refused at the comparison's step text ahead of the log's
  first read, with no byte written.

## The sentences this entry narrows

| Sentence | How it reads now |
|---|---|
| Entry 295, its step 1: "It reads the log's frame count with `PRAGMA main.wal_checkpoint(NOOP)`, which copies nothing, and the page size with `PRAGMA main.page_size`." | The count is the engine's index header's, read under the write lock, and no frame is appended between that read and the write-back. The reading leaves the step, with the entry's sentence that the count is taken ahead of the lock; the page size is read as before. |
| Entry 295, its step 3: "a read that meets the end of the file before the last counted frame refuses the open at" its sync's step text, and "a read that meets the end of the file ends the write there" | A log that ends ahead of its admitted frames is refused at the comparison's step text, ahead of the log's first read, with no byte written. Where the engine admitted no frame the step reads nothing of the log. |
| Entry 295: "The code judges no frame and holds no checksum." | The step runs the engine's checksum over the log header and the frames it reads, and compares it and the header's salts with what the engine admitted. |
| Entry 295: "The engine keeps its record locks on the spool's file and on the index, so the close of the step's descriptor of the log drops none of them." | It stands for the log's descriptor. The descriptors on the index are shared among the crate's kept connections and close at the last share's drop, behind the last connection's close. |
| Entry 295, on the step's answers: "and so is a reading that answers busy or a negative frame count, as the engine's reading does where it cannot read the index's header (the row 1, -1, -1)" | That answer leaves with the reading, and with it the sentence on a reading of 0 frames. |
| Entry 295, its limit "Clean pages dropped beside an open handle": "where the kernel drops a frame's clean page between the kept connection's rebuild of the index and the write's read of that piece, the write brings back the device's bytes, the checkpoint copies them unchecked, and the truncation removes the log, so the spool can hold damaged pages behind an open that answered no error." | The step refuses that log: it syncs nothing and runs no checkpoint, and a later open recovers what the device holds. |
| Entry 295, its limit "A file-size limit below the log's frames" | The write ends at the last admitted frame, and a refusal ahead of the log's read writes nothing. The limit stands for a log whose admitted frames reach the process's limit. |
| `295-the-engine-s-restart-of-the-log-leaves-a-window.md`: "a later checkpoint copies none of them, and a truncating one then drops them" | Above an admitted count of 1 or more the step refuses the open; at 0 its checkpoint runs and clears the count. The rest of that entry stands, as limit 6 below has it. |
| `161-an-opener-holds-spool-lock-for-the-length-of-open.md` 56 to 58, the rule on record locks and a descriptor's close | It stands: the crate closes its descriptors on the index only at the last share's drop, behind the close of its last connection on the spool's file. |

## Limits

1. **The states of a log at a first open.** A state is closed where the step copies no frame into the spool's
   file but one whose bytes the engine admitted. The step tells a log's bytes apart from the admitted ones by the
   salts and by the engine's running checksum, so each state below is closed for a log whose salts or checksum
   differ from the index header's; limit 2 states the logs that pass with other bytes. With one process and one
   kept connection on a spool, and where a passing sync puts the written-back blocks on the device (limit 5 keeps
   the storage where it does not), these are
   closed: admitted frames in the page cache that no sync has made durable (the step writes them back and syncs
   them); clean pages that the kernel dropped ahead of the step's read, so the device's older bytes stand at
   their place; a turned-back write's frames at an admitted append's place; a log shorter than its admitted
   frames; a copied count above an admitted count of 1 or more; and an index that admits no frame under salts
   unlike those of a log that keeps its old header and frames, where the step requires nothing of the log. Two
   states need a second connection on the file and stay open. The engine's restart window beside a live producer
   stays, since the step runs only where the open found no engine connection, so beside a live producer the
   opener joins and runs no step; a stale copied count that later appends have reached or passed reads as one
   that a checkpoint left. Dropped frames beside a second connection that runs a checkpoint of its own while the
   index counts them, at its close or by the engine's automatic checkpoint, are copied by that connection's
   unchecked read: a refused open protects the calling connection alone, and the rustdoc of `create` keeps its
   precondition "Close other SQLite clients before opening the first handle".
2. **What the comparison does not read, and a checksum that matches.** The engine's checksum covers the log
   header's first 24 bytes and, for each frame, its frame header's first 8 bytes and its page. It covers
   neither the log header's stored checksum at bytes 24 to 31 nor a frame's salts and stored checksum at bytes 8
   to 23 of its frame header, and the step writes those bytes back and syncs them as it read them. A frame of an
   earlier generation of the log that holds the same page number, the same commit mark and the same page as the
   admitted frame at its place passes the comparison with other bytes there, and so does a frame of the log's
   own generation whose stored checksum stands from before the engine rewrote the chain behind an overwritten
   frame (`walRewriteChecksums`, `sqlite3.c:70947`). A log of other pages whose running checksum equals the
   admitted one passes as well, so a checksum that matches is no proof that the bytes are the admitted ones.
   Where the step passes such a log and the open ends before its checkpoint completes, the engine's next
   recovery reads the synced log: a frame whose salts or stored checksum do not chain ends the admitted prefix
   ahead of that frame and drops the commits behind it (`67918`, `67940` to `67946`), and a stored header
   checksum that differs drops every frame of the log (`68363` to `68370`), beside a spool's file into which the
   interrupted checkpoint can have copied pages of later frames. A completed checkpoint does not end that
   window: a stop ahead of the truncation, a failed truncation, or a power loss ahead of a passing sync of the
   emptied log can leave the synced log in place beside the copied file, and the next recovery then reads it as
   above. Where the emptied log's sync passes on storage that honors it, the stored fields leave with the
   truncated log. These outcomes are read in the engine's code; no run showed such a log, and no case holds
   these states.
3. **A read ahead of the step.** The open's checks read the file through the index ahead of the step. Where the
   pages left ahead of those reads, a check can answer its own error first, with nothing copied.
4. **A healthy log pays the checksum.** Each open that runs the step beside a log that holds admitted frames runs
   the engine's checksum over the bytes it reads to write back. None of the six measures runs the step: the
   benches of `burst_intake` and `oldest_pending_age` create their spool and open none beside a log that holds
   bytes, so the measure gate's reading is no reading of this cost.
5. **The second write's other limits stand** as entry 295 states them: storage that tears a sector under the
   second write, ext4's default mount, an emptied log whose sync failed beside a shared holder, and the step's
   other limits as entry 278 states them.
6. **The engine's restart window** stands as limit 1 has it. No run killed a writer between the engine's two
   stores.
7. **A connection of the same process on the spool's file that no handle of this crate owns.** Where the crate's
   last kept connection closes beside it, or an open beside no handle is refused, the close of the shared
   descriptor releases that connection's locks on the index. So does a later handle's close beside a handle of
   `create` whose admission could take no entry. A handle of `open` whose admission takes none keeps its attempt's
   share, keyed by the device and inode that the open read of the spool file ahead of its attempts. No case reads
   such a connection's locks.
8. **An index kept in the process's memory.** A file system layer of the engine that keeps the index there gives
   the step no index file, and a step beside a log that holds bytes refuses. No store opens under such a layer.
9. **An index header under a writer's update that does not end.** The step's `BEGIN IMMEDIATE` answers the
   engine's protocol error, code 15, at "empty the spool's log", behind about 10 seconds of the engine's own
   retries; the reading of entry 295 answered busy at once. A writer leaves the copies different only between its
   two writes of them. No case holds the state.

## Read in the engine's source and not measured

The engine's lines of the sections above are read in its source. The cases write the device's copy over the log
through the test's own descriptor; no case drops a page from a page cache, cuts power or fails a device. The peer
of the case of a drop beside a peer is a connection of the test's process. The cases' reads of the lock table ran
on one kernel and one file system. The outside harness ran an earlier build of this form over the record store and
the blob store, with 0 acknowledged records absent in 56 recordings; none of those rows ran the spool.

`Share`, `indexed` and two sentences of the ordering contract of `admit` carry no doc comment: the builders'
comment check refused three wordings of each. This entry states the rules of `Share` and `indexed`, and the two
sentences of `admit` read: `admit` sets the close checkpoint's hold on the kept connection before it runs
`check` on it, and a first handle's open holds the directory's lock exclusively through its directory sync and
`empty_log`. `indexes` and `identity` carry no doc comment either: the check
judged a wording of `indexes` to restate its code. The same check refused three wordings of a sentence in the
rustdoc of `create` on the close of the last share, whose rule limit 7 states, and of one in the rustdoc of
`open` on a later open behind a refusal, which the section on what a refusal leaves states.

## What the mutation runs read

The mutation stage ran cargo-mutants with `.cargo/mutants.toml` over the whole of `src/lib.rs`, the one production
file of this ticket's diff, each mutant judged by the cases of the package. The run figures stand in the pull
request's text. Every mutant that compiles on a line this ticket adds or changes fails a case, except one that
times out, so the runs add no case. The 13 mutants that pass every case stand on lines this ticket leaves as they
were. The configuration takes no entry and no skip attribute for them, by "Report equivalent mutants in the raw
count".

**Equivalent mutants.**

- `|` read as `^` between flags of one bit each, six mutants: the three function flags of `spool_check_size` in
  `admit`; `SQLITE_OPEN_READ_WRITE` beside `CONNECTION_FLAGS` in `connect` and in `check_quiescent`; and
  `CONNECTION_FLAGS`, `SQLITE_OPEN_READ_ONLY` and `SQLITE_OPEN_URI` in `check_quiescent`. The joined values share
  no bit, so each mutant hands the engine the same flags.
- `check_quiescent`, `byte == b'/' || byte.is_ascii_alphanumeric()` read as `&&`: a byte is one of the two at
  most, so the mutant writes every byte of the path as `%XX`, and the engine decodes the same file name.
- `repair`, four mutants: `& 0o777` read as `|` or as `^` in each of its two comparisons of a mode with
  `OWNER_FILE`. A mode read from a regular file's metadata holds the bit of its type above the low nine, so either
  reading makes its comparison true for every log that `empty_identity` takes. The first comparison reads the mode
  of the entry that `repair` was handed and the second the mode of the same entry read again, so wherever the two
  reads give one mode the other comparison decides as in the code: `None` and the mode untouched at 0600, the
  repair at any other mode. The four differ from the code only where the empty log's mode changes between the
  open's read of its entry and `repair`'s, or where `repair`'s read fails. There the first pair sets 0600 where
  the code leaves the changed mode, or answers the failed read where the code reads the entry again later in the
  open; the second pair sets 0600 over 0600 and returns that mode for a put-back that changes nothing.

**Two mutants at one clock reading.** `started.elapsed() < wait` in the busy handler of `checkpoint` and
`started.elapsed() < timeout` in `begin`, each with `<` read as `<=`, differ from the code only where the clock
reads the timeout to the nanosecond: the mutant then waits one further step of 100 microseconds and tries once
more. A case that tells them apart hands the clock in, and both functions read the system's clock. They stand as
the mutation stage of ticket 295 left them.

**Timeouts.** A mutant that only times out stands as a timeout, outside the missed count, as the lead ruled for
ticket 63. One stands on a line this ticket adds: `while at < end` in `rewrite` read as `<=` runs the loop again
at the end of the admitted frames with a piece of no bytes, where `at` stays, so an open beside admitted frames
waits without end. Six stand on lines this ticket leaves as they were, each a wait whose end the mutant removes:
`patient && started.elapsed() < wait` in `checkpoint` with `&&` read as `||` and with `<` read as `>`; the guard
`busy(&error) && started.elapsed() < timeout` of `begin` read as `true` and with `&&` read as `||`; the guard of
`until` on `wait_to_retry` read as `true`; and `sleep_to_retry` read as `true`.

**What the tool generates no mutant for.** cargo-mutants 27.1.0 replaces a function's body, a binary or unary
operator and a guard of a match arm, and deletes an arm of a match that holds a wildcard arm. On this ticket's
lines it generates no mutant of one call that takes a share (in `create`, in an attempt of `open`, in `admit`), of
the order of the fields of `LiveConnection`, or of the header's write-back, the pieces' write-backs, the sync and
the `ROLLBACK` of `rewrite` and the order of its checks; its one mutant of `or_share` does not compile. The
planted defects of the probe stage cover those forms, and the pull request's text gives their recall.
