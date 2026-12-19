# A handle's first use compares the log with the engine's index and refuses where they differ
Area: Local blob store

Where the kernel drops the clean cached pages of a compartment's log between a handle's admission of that
compartment and the end of its first-use step, the step of "The first use writes the log again before it copies a
frame" (`294-the-first-use-writes-the-log-again-before-it-copies-a-frame.md`) reads what the device holds, writes it
back and syncs it, and its pass copies those bytes at each frame that the index names: the store then lacks
acknowledged payloads at every later start, with no power loss. A put's sync of the log fails and leaves the failed
pages clean; the process ends with the log in place; a connection of the next process admits the log's frames from
the cache at its first read; the kernel drops those pages under memory pressure. The step ran at a handle's first
put, so for a handle that reads first that span lasted as long as it read. The store-sync seat's harness (branch
`tod/tod-1/outside/explore-store-sync-faults/bet-15` at `4eb7281c`) read 16 of 30 acknowledged payloads absent with
the drop inside the step and 30 of 30 with the drop behind a handle's reads, and none with no drop.

The same window reaches the service alone, with no second process. The store seat showed on the default branch
that a kill inside the failed sync of a compartment's log, where the log's pages leave inside the next start, can
leave that compartment's file malformed: each start then ends `unhealthy` with `stores` at its open or at its first
delivery, and a delivery that the spool acknowledged stays without its event (8 of 8 rows). The comparison closes
that road too: under it the seat's prototype refused once and the next start opened (5 of 5). The seat's model
cases of that road (the binary `dropped_log_pages` on its branch `tod/tod-1/outside/explore-store-sync-faults/bet-19`)
build over this entry's head when it was written (`ebc6a998`, with the production code of `645b02c1`, ahead of the
review's change of the header read in `16c4e9f1`) and pass there; on the builder's host they passed on the seat's own head without this
change too, so they did not tell the two apart there, and the probe step holds that row.

The form. The step runs at a handle's first use of a compartment, a `get` or a `put`, and compares what it reads with
what the engine admitted. `rewrite` reads the page size with `PRAGMA main.page_size`, runs `BEGIN IMMEDIATE` on the
compartment's connection and reads that the connection left autocommit, and then, in `compare`: it reads both copies
of the index header and the copied count behind them, and refuses where the two copies differ, where the header's
byte 12 is not 1 or where its own checksum differs; where the admitted
count is 0 it requires nothing of the log and reads, writes and syncs none of it; else it refuses a copied count
above the admitted count and a log file shorter than its header and that many frames, with nothing written; it
reads the log's header of 32 bytes and refuses salts unlike the index header's, and else writes the header back and
starts the running checksum over its first 24 bytes; it reads the frames in pieces of whole frames, at most 1 MiB
and at least one frame, sums each frame of a piece and writes the piece back at its offset from the buffer that was
summed; behind the last piece it compares the running checksum with the index header's and syncs the log only where
they are equal. `ROLLBACK` runs on every path behind the read of autocommit. Where every comparison held, the block
runs the pass and the sync of the log, as before; where one failed, the call answers `Unavailable` with the detail
`compare the log with the engine's index failed: other error, code 0`, the handle is quarantined at that step with
the class other and the code 0, and no sync, no pass and no checkpoint runs: the close checkpoint stays held by the
block's landed hold. The reading `PRAGMA main.wal_checkpoint(NOOP)` leaves the step, and with it the function that
read its row as a 32-bit count; the guard in `copy` reads both of the engine's counters as 32-bit counts through the
private function `due` (commit `8e50832c`), and a -1 in the mark alone runs no pass: the case
`a_pass_is_due_by_the_engines_32_bit_counts` holds its eight rows. The busy answer that the reading gave for a row
with no frame count leaves with the reading, so the ruling that it release the connection's cached pages has no
code left to change; the step's other busy answers release them as before.

How the step reads the index header, each fact read in the engine's source (SQLite 3.54.1, `sqlite3.c:line` of the
workspace's binding). The engine keeps what it admitted in `struct WalIndexHdr` (67193 to 67205), 48 bytes, in two
copies at bytes 0 to 47 and 48 to 95 of the index file (67183); recovery (68420 to 68476) and each commit (71210 to
71217) set them. The admitted count (`mxFrame`) is the 32-bit word at byte 16 and the last admitted frame's checksum
(`aFrameCksum`) the two words at bytes 24 and 28, in the host's byte order, since the engine writes the structure as
a copy of its memory (67855, 67857). The salts (`aSalt`, bytes 32 to 39) hold the log header's bytes 16 to 23 as they
stand in the file (68361), and the step compares them byte for byte. The running checksum is the engine's
(`walChecksumBytes`, 67760): over pairs of 32-bit words, `s1 += w0 + s2` and then `s2 += w1 + s1`, wrapping, with
big-endian words where the log header's magic number has its low bit set and little-endian words otherwise (68358,
67941), started over the log header's first 24 bytes (68364) and carried, for each frame, over the frame header's
first 8 bytes and the page (67942, 67943). The engine restarts the index header first, with new salts and a count of
0, and touches the log's file second, in a truncating checkpoint (69337, 69338) and ahead of a writer's first frame
(70854, 71046); a process that ends between the two, or a truncation that fails, leaves a log with its old header
and frames beside an index that admits none of them, so at a count of 0 the step reads no byte of the log. Bytes 96
to 99 hold the engine's count of frames that checkpoints copied (`nBackfill`, 67267), which the engine keeps at or
under the admitted count (67214); a writer that starts the log again publishes a count of 0 and only then clears it
(69114, 69115), and frames that a later writer commits under a stale copied count are not copied by a checkpoint
(69176, 69208) and are dropped by a truncating one all the same (69315 to 69338), so the step refuses a copied
count above an admitted count of 1 or more, and at a count of 0 its pass clears it (69337) where no peer commits between the step's
`ROLLBACK` and the pass (limit 1's table). The engine writes both
copies under the write lock (67846 to 67858), the second copy first and the first copy last, and a reader that finds
them unequal runs recovery under that lock (69573, 69668 to 69684); `BEGIN IMMEDIATE` compares only the first copy
with the connection's snapshot (70693), so a writer killed between its writes of the two copies, behind the step's
read of the header at its `BEGIN IMMEDIATE`, leaves them unequal under the step's lock, and the step refuses there.
The step refuses as well a header whose byte 12 (`isInit`) is not 1, or whose own checksum, the engine's sum in the
host's word order over bytes 0 to 39 (67853), differs from the words at bytes 40 and 44, two of the checks of the
engine's own read of the header (69575 to 69581), whose read also checks the version word at byte 0: an all-zero
file at the index's name fails them. These checks establish the header's form and its internal consistency; a
well-formed header copied from another index passes them, and the root's namespace contract, under which processes
of this binary alone create or replace entries in the root, rules such a file out. A
connection in the exclusive locking mode at its first read keeps the index in its own memory (68626, 67684) and
cannot leave that mode (66370); the admission refuses a main locking mode other than normal and the lazy open sets
none, and an index file that cannot be opened or read all the same is refused. Every write of the header stands
under the write lock (recovery 68309, 68476; a commit 71016, 71217; a restart by a writer 70833 or by a checkpoint
69312, 69106 to 69114), which `BEGIN IMMEDIATE` takes (70682), failing where the header moved since the connection's
own read of it (70693): from `BEGIN IMMEDIATE` to `ROLLBACK` no connection changes bytes 0 to 95 that the step
reads, a peer's passive checkpoint can only raise the copied count at bytes 96 to 99 and never above the admitted
count (69291), and a commit that publishes its header between the `ROLLBACK` and the pass has passed its writer's
sync (limit 1's table names the rebuild that admits frames there with no such sync). Since that raise can fall
inside the step's read, the step reads bytes 96 to 99 one byte at a time behind its read of bytes 0 to 95, the most
significant byte first, so a raise during the read leaves the count it compares at or under the count at that read's
end, and a count that a checkpoint raised in that span stays at or under the admitted count; a stable stale count
above an admitted count of 1 or more reads as it stands and is refused.

The shared descriptor. The engine holds its locks on the log as `fcntl` record locks on the index file
(`unixShmSystemLock`, 45405), and the system releases every such lock of a process on a file when the process closes
any descriptor on it; in the outside harness a live producer died by a bus error behind such a close in 7 of 7 runs,
against 0 of 4 with the descriptor kept. So the crate holds at most one descriptor on the index of a compartment's
file, shared among its handles on that file: the crate's list `INDEXES` holds one entry for each such file, keyed by
the file's device and inode, with a count of shares and the descriptor that a step opened. Each admission takes a
share, step or no step: the lazy open ahead of its connection's open, keyed by the metadata of its own check of the
file's entry, on a file that the making of a new compartment has published by then, and `adopt` at its entry. The
open compartment keeps the share as the field behind its
connection and gives it up behind that connection's close; a refused admission gives it up behind the close of its
own connection. The step finds the entry by the file's device and inode. It keeps the entry's descriptor where that
descriptor names the file at the index's name; it opens the index read-only into the entry where the entry holds no
descriptor, or holds one on a file that has no link left; and it refuses where the entry's descriptor cannot be
read or names another file that still has a link, so a descriptor on an index that the engine may still map stays
open. It reads the 100 bytes through that descriptor with a
positioned read; where the index's name is gone, or the open or the read fails, it refuses. The last share's drop
removes the entry and closes its descriptor under the list's lock. The index's name is the file's path with `-shm`
appended, by the crate's function that names the log, for an adopted connection too. The cost is one open descriptor
for each compartment's file on which a step ran, from that step's read to the close of the last handle on the file.
An index whose name names another file than the entry's descriptor arises on one road of two handles of one process
on one file: handle 1's first use ran the step; handle 2 took its share ahead of its connection's first read; handle
1 was dropped and the engine removed the log and the index; handle 2's connection made a new index. There the step
opens the new index into the entry, and the old descriptor, on an index that no connection uses, closes.

Weighed and not taken, one line each. A descriptor closed inside the step: it drops the process's locks on the index.
A list that keeps the descriptor while the index has a name: two cases of the package `tod` refuse a descriptor left
under the data directory. The reading's count with the last frame's commit mark: it passes a failed put over an
earlier failed put of the same length. The engine admitting the log again, on a connection in its exclusive locking
mode with the close checkpoint held: built outside the repository, it lost nothing in 60 device recordings, but it
answers busy to every second connection beside a log with a frame and has no form for an adopted connection.

The first use at a `get`. The first-use block is the function `first_use`, with its lines as before, and it sets the
mark `used` on the open compartment's entry once it has passed. The first put, a batch among them, calls it behind the
root's sync where the block has not passed; a put behind a `get` whose block passed runs the root's sync and no block,
so the block runs once for a handle and a compartment. Under `Full` a `get` or `get_within` of a compartment, both
through the private function `read` of `src/read.rs`, calls the block ahead of its statement where it has not passed
on that handle and the entry at the root's path, no link followed, is the directory that the handle's kept root handle
names by device and inode: the comparison that the root's sync makes for a put, as the function `rooted` with no
sync. A handle that kept no root handle, or whose root's entry is another, runs no block at a `get` and answers from
its connection as before, and its first put answers the root's landed refusal; without that comparison a first `get`
on an adopted handle whose root was moved away with another store at its path would write that store's log and empty
it unchecked. Under `NoSync` a `get` runs no block. Where the handle's fault carries one of the block's three step
texts, `sync the compartment's log`, `empty the compartment's log` and `compare the log with the engine's index`, a
`get` of a compartment whose block has not passed on that handle, an unopened compartment among them, answers the
quarantine as a put does, `Unavailable` with the detail `the handle is quarantined by its first fault:` and the fault,
ahead of any open, block or statement; where the block has passed, a `get` answers as before. A block that ran again
at each `get` behind a refusal would read and write back the admitted log under the write lock each time, and one
that then passed would give the close setting back on a handle whose puts stay refused.

What it answers, for a `get` as for a put. A comparison that fails (salts that differ, a checksum that differs, a
log shorter than its admitted frames where the block's probe read its first byte, a copied count above an admitted
count of 1 or more, two copies of the index header that differ, a header whose byte 12 is not 1 or whose own checksum
differs, or an index file that cannot be opened or read, or
whose name names another file than the entry's descriptor while that descriptor's file keeps a link) answers the
refusal above. The port's sentence
on a read, "`get` returns `Some(bytes)` for a matching `(compartment, hash)` and `None` for a missing key", binds no
error, and `get` returns the port's `Result`: a refused or a busy first `get` answers through it. Every other answer
is the base's: a failed read, write or sync of the log quarantines at `sync the compartment's log` with the system's
code; a busy `BEGIN IMMEDIATE`, and an engine error of class busy of the page size or of the `ROLLBACK`, is the step's
busy answer, `empty the compartment's log failed: busy error, code 5`, with the handle usable, the first use still
owed and no byte written; any other engine error of those statements quarantines at `empty the compartment's log`. A
first use whose pass answers busy leaves the first use owed, and a later `get` or put of that compartment repeats the
locked read, sum, write-back and sync where it again finds a log that holds bytes and an index that admits frames; a
busy answer can follow the pass's truncation, and the retry then syncs the empty log with no write lock. That cost is
read in the code, not measured. A
`get` beside a peer's write lock answers busy behind the connection's busy timeout, 5 seconds on a lazy open. A
quarantining failure beside a log that held bytes holds the connection's close checkpoint, which copies by the same
unchecked read as the pass (69488) and does not run where the setting holds it (63202).

Why the index header and not the log's own chain. A log can hold frames that check against its own header and that
the engine never admitted: a transaction larger than the pager's cache writes frames into the log ahead of its
commit (`pagerStress`, 63662), each with the header's salts and the running checksum (67873 to 67890); a rollback
leaves them in the file (70742), and the next transaction writes its frames at the same offsets (71045, 71094). So
where the kernel wrote a turned-back transaction's frames out and the next put, of no more frames, failed its sync
with its pages left clean, the device holds the turned-back frames where the engine admitted the put's; a check of
each frame against the log's own chain passes them, and the comparison refuses them, since the checksum that the
engine admitted is not theirs. The outside harness reached that state by two roads of a batch; a chain check lost
every acknowledged payload on both, and the comparison none.

What a refusal leaves, and what a later handle reads. A refused call has copied no frame: the compartment's file
keeps its bytes, no checkpoint ran, the pieces that the step wrote back hold the bytes it read with no sync behind
them, and the handle's close leaves both files as they are. Once the last connection on the file has ended, the next
one truncates the index (45556) and runs recovery (69684) over what the device and the cache then hold; it admits a
prefix of the log that ends at a commit (68420) and no frame of a turned-back transaction. Every put that the device
holds whole, with every frame ahead of it, stands in that prefix: a put whose own sync passed, unless an earlier
put's failed sync left frames ahead of it off the device. A put whose sync failed can be absent; it answered its
error.

The block's sync of the log is a function argument, in the form of the root's sync: `first_use` takes a function of
type `SyncLog` that syncs the log's descriptor, and the put and the `get` pass `File::sync_all`. The step's sync of
the written log and the block's last sync go through it, so the unit cases reach both; the base's line compiled for
tests alone, which swapped the log's descriptor for a file of the test ahead of the last sync, leaves, and the case
`a_failed_final_sync_after_truncation_leaves_first_use_owed` fails that sync through the argument, with the shipped
block and the tested block the same lines.

What changes for a caller. A first use beside a log whose bytes are not the admitted ones answers the refusal and
quarantines the handle, where a first put answered `Ok`, or an engine error of class corrupt at its own probe, with
those bytes copied into the compartment's file. A handle's first `get` of a compartment runs the first-use block
under `Full` beside its kept root: it can answer what a first put can answer ahead of its statement, and beside a log that holds bytes it
writes where a `get` wrote nothing. On a handle that the block quarantined, a `get` of a compartment whose block has
not passed there answers the quarantine, and a `get` of a compartment with no file answers the quarantine where it
answered `Ok(None)`. A healthy log pays the checksum, and a first `get` pays the step: by a release build of the
production code of `645b02c1` against the base `f2858b2b`, ahead of the review's change of the header read in
`16c4e9f1`, which no run timed, on the builder's host at a load average of 11 to 15 on 32 cores (medians of 7 runs a
side, each a fresh store opened beside a log that its peer left with the close checkpoint held; the record does not
say whether a timed span held the lazy admission and the close), a first `get` took 1.27 ms
against the base's 0.26 beside an empty log and 9.64 ms against 0.98 beside 1,005 frames, and a first put 1.29 ms
against 1.23 and 9.65 ms against 9.62. A log at its bound, all admitted and none copied
behind a peer that reads for long, is unmeasured for this store. Beside a log that holds bytes and no admitted frame,
the step writes and syncs nothing ahead of its pass. From a step's read of an index to the close of the last handle
on its file, the process holds one open descriptor on that index.

Sentences that read narrower now. The second write's entry is quoted in its landed words.

| Sentence | How it reads now |
|---|---|
| `294-the-first-use-writes-the-log-again-before-it-copies-a-frame.md`: "Ahead of the step's pass it reads the log's frame count with `PRAGMA main.wal_checkpoint(NOOP)`", "The frame count is the reading's, taken ahead of the lock", and "A reading whose row has a nonzero status, or a frame count of -1, answers busy with code 5" | The count is the index header's, read under the write lock. The reading and its answers leave the step; the page size is read as before. |
| The same entry: "up to the log's length that the descriptor reads under the lock" and "The clamp takes a log that a writer outside the crate cut short the same way, with no check of why it is short" | Behind a peer's truncating checkpoint the count under the lock is 0, and the step reads and writes nothing. The bound by the file's length leaves: a log shorter than its admitted frames, where the block's probe read its first byte, is refused with no byte written; a log cut to 0 bytes ahead of the probe stands in limit 1's table. |
| The same entry: "The code judges no frame and holds no checksum." | The step runs the engine's checksum over the log header and the frames it reads, and compares it and the header's salts with what the engine admitted. |
| The same entry, its limit "A rebuild of the index behind the reading": "the rebuild can expose frames past the count" | The count is read under the write lock, with the two copies equal; a rebuild behind the `ROLLBACK` needs a writer that changed the header in between. A writer killed inside its own commit stands behind its own sync. A writer killed inside its restart of the log there, between its writes of the two header copies, forces a rebuild that admits the old log, a commit whose sync failed past the compared count among it, and the pass copies those frames unchecked; such a restart killed between its store of the header and its store of the copied count leaves a copied count above a later commit's count, which the pass reads unchecked. Both stand in limit 1's table. Read in the engine's source, not run. |
| The same entry: "So a handle that only reads beside such a log, or whose first use there is still owed, answered busy or failed, closes with no checkpoint" | It holds for a handle that makes no call there, or whose first use is owed, answered busy or failed, or skipped under a replaced root. A handle's first `get` under `Full` beside its kept root is its first use and runs the step; where that first use passes, the handle gives the close setting back. A busy answer can follow the pass's truncation, so the log can be empty there while the first use stays owed and the close checkpoint stays held. |
| The same entry: "The step at a handle's first `get`, which would make a handle that only reads write to the file and to the log, is not taken either.", and its limit "A log left by a reader" | This entry takes the step at a first `get`, and that limit leaves under `Full` where the first use passes: that reader's first `get` empties the log. Under a replaced root (limit 5), and where the first use answers busy or a refusal, the log stays, and a connection that admission found beside a nonempty log keeps its close checkpoint held. |
| The same entry, its limit "A page dropped ahead of the write": "the write reads the device's older bytes back, writes them again, and the pass copies them unchecked", and the crate text's "`empty` can copy older bytes", whose sentence this change takes out of the crate text with the sentence ahead of it | The step refuses that log, syncs nothing and runs no pass, and a later handle recovers what the device holds. The check of the log's checksums and the step at a first `get`, which that entry's last sentence leaves outside it, are this entry. |
| The crate text, `crates/tod-blob-fs/src/lib.rs`: "The adapter opens the log alone beside the engine", which this change takes out of the crate text; `38-the-engine-files-stand-at-0600-whatever-the-umask.md` 15 to 17: "closing any descriptor of a file releases every POSIX lock the process holds on it, and the engine holds the locks of the log on the index"; and `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md` 43 to 44: "the lock that marks a live peer stands on the index, which the adapter does not open" | The adapter opens the log and, to read its header, the index, whose descriptor it closes only behind the close of its last connection on that file; it reads no lock of it. The hazard and the repair stand as written. |
| The crate text: "while `get` still answers", of a quarantined handle, which this change takes out of the crate text | A `get` still answers where the compartment's block has passed on that handle, and on a handle that another step quarantined. On a handle that the block quarantined, a `get` of a compartment whose block has not passed answers the quarantine. |
| `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md` 202 to 203: "handle's first put or batch into the compartment runs the step ahead of its probes", and the crate text's "runs the handle's first-use syncs through the path `put` uses" and "the first put of a handle syncs the root and the log" | Behind a `get` whose block passed, a put or a batch runs the root's sync alone; that `get` synced the log. |
| `38-two-durability-modes.md` 49 to 50: "the checkpoint at the last close of a connection that only read" | Under `Full` a `get` beside the handle's kept root runs its first use, and a `get` under a replaced root or with no kept root handle runs none. A connection that admission under `Full` found beside a log that holds bytes keeps its close checkpoint held until a first use passes, whether it made a call or not, so the sentence holds where the close setting was given back: under `NoSync`, at an admission beside no log or an empty one, and behind a first use that passed. |
| `38-the-quarantine-and-its-results.md` 13 to 15: "a later `get` on the compartment opens the file again through the checks; that connection serves reads alone, since the handle puts nothing more" | Under `Full` the connection that such a `get` opens runs the first-use block ahead of its statement where the root's entry is the kept root handle's directory, which writes the log back and runs the pass beside a log that holds bytes. Where the handle's fault carries one of the block's three step texts, the `get` answers the quarantine and opens nothing. |
| `313-the-blob-store-port-reads-within-a-bound-and-the-trace-path.md` 20: "For `Longer`, SQLite can read an overflow payload's byte count from its record header", and `crates/tod-core/src/ports/blob_store.rs` 12: "check the stored length before copying bytes" | The bound governs `get_within`'s statement and the bytes it returns: the statement reads an overflow payload's byte count from its record header and answers `Longer` with the stored length. Under `Full` a handle's first `get_within` of a compartment beside its kept root runs the first-use block ahead of that statement, which reads, writes back and checkpoints every admitted frame of the log, an oversized payload's overflow pages among them, through a buffer of at most 1 MiB whatever the payload's length. |

`263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md` 29 to 30, on a quarantined handle's close, "its close
then copies no frame and keeps the log, and a later open rebuilds the index and checks each frame", stands whole: a
refused first use is such a failure. Its line 4, "a handle's first put into a compartment runs one step", reads as
the row of entry 226 above: the step runs at a handle's first `get` or `put`. `38-the-quarantine-and-its-results.md`
7, "`get` still answers", reads as the crate text's row above.

## Limits

1. The states of a compartment's log at a first use, and what closes each. A state is closed where the handle copies
   no frame into the compartment's file but one whose bytes the engine admitted.

| State | This entry | The second write | Open |
|---|---|---|---|
| Admitted frames that no sync has made durable, at a handle's first put | keeps it closed | closes it: the step writes the log again and syncs it ahead of the pass | |
| The same, at a handle that reads ahead of its first put | closes it: the first `get` beside the kept root runs the step (cases 5, 6) | no: the handle reads through them | |
| The log's bytes are not the admitted ones: the kernel dropped clean pages ahead of the step's read (cases 1, 3, 5); a turned-back transaction's frames stand at an admitted put's place (case 7); the log is shorter than its admitted frames (case 14); or the copied count stands above an admitted count of 1 or more (case 13) | closes each: the call is refused and nothing is copied | no: it copies the device's bytes, or in the last state copies nothing and empties the log | |
| A log cut to 0 bytes ahead of the block's probe, beside an index that admits frames | no: the probe of the log's first byte reads none, so the block runs no step, syncs the empty log, gives the close setting back and sets `used` | no step | A checkpoint that reads an admitted frame past the log's end meets the engine's short-read error and copies no frame (44231, 69271 to 69272) while the log stays shorter than that frame; a later commit by any connection writes its frames behind the admitted count, at frame `mxFrame` + 1, and leaves zeros at the admitted frames' places, which a pass or a close checkpoint then copies unchecked. Read in the engine's source, not run; no case reaches it. |
| An index that admits no frame, a count of 0, under salts unlike those of a log that keeps its old header and frames | closed: the step requires nothing of the log and reads and writes none of it, and the engine admits none of its frames (case 15) | closed | None. Reached on the default branch by five roads beside a holder, run outside the repository: a failed truncation inside a first-use step, or inside the pass at the log's bound; a writer that ends, or whose write fails, between the index header's restart and the log header's write; and a failed sync of the new header whose pages are dropped. No acknowledged write was absent on any, and a comparison that requires the salts at a count of 0 refused a healthy start. |
| A handle between its admission and its first use | no | no | It holds frames that no sync of its own covers and copies none: its close checkpoint is held (moved case 8). |
| A stale copied count that later puts have reached or passed | no | no | It reads as a count that a checkpoint left. It needs a writer killed inside the engine's restart of the log while another connection keeps the index; no case reaches it. |
| A copied count above the admitted count at the pass: a writer killed inside the engine's restart of the log, between its store of the header and its store of the copied count, while another connection keeps the index, ahead of the step at a count of 0, which the step accepts, or between the step's `ROLLBACK` and its pass; then a peer's commit below that count between the `ROLLBACK` and the pass | no: the step reads the count under its lock alone, and at a count of 0 requires nothing of it | no | The pass reads it unchecked, copies no frame at or under it and truncates the log, the peer's acknowledged commit with it; the engine's readers skip those frames already (70213, 70545). It is the state of limit 9 of `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, which one owning process for a root rules out; no case reaches it. |
| A rebuild of the index between the step's `ROLLBACK` and its pass: a writer killed inside the engine's restart of the log, between its writes of the two header copies, while another connection keeps the index | no: the step compared the frames that the index admitted under its lock | no | The next reader rebuilds the index from the log, which keeps its old header, and admits the old frames with a commit whose sync failed past the compared count, and the pass copies those frames unchecked: the pass's sync of the log writes no clean page that an earlier failed sync left. Read in the engine's source, not run; no case reaches it. |
| Dropped frames beside a second connection that runs a checkpoint of its own while the index counts them, at its pass, at its close or by the engine's automatic checkpoint | no: a refusal protects the calling handle alone, and every further first use meets it until the last connection on the file has ended | no | That connection copies by the unchecked read. No case runs a peer that copies. |

   The last four rows need a second connection on the compartment's file, and the row of a log cut to 0 bytes a
   writer outside the engine. With one process and one handle on a root,
   every state of the table that can arise is closed once the handle's first call on that compartment has returned.
2. Bytes 8 to 23 of a frame header, and a change that the checksum cannot tell. The engine's checksum covers a frame
   header's first 8 bytes and its page, and no frame's salts or stored checksum. A frame of an earlier generation with
   the admitted frame's page number, commit mark and page passes the comparison, and so does a change of a page that
   leaves the engine's sum equal, as moved cases 9 to 11, 18 and 21 make one. The log header's own stored checksum,
   its bytes 24 to 31, is not compared either, and the step writes it back as it reads it: the engine writes those
   bytes once for each generation of the log with bytes 0 to 23, which the running checksum covers.
3. A read ahead of the step. The admission's checks read the file through the index ahead of the first use; where
   the pages left ahead of those reads, a check can answer its own error first.
4. What is read and not measured. The engine's lines of this entry are read in its source. The cases write the
   device's copy over the log through the test's own descriptor; no case drops a page from a page cache, cuts power
   or fails a device; cases 20 and 21 and moved case 23 reach the block's sync through its function argument, and no
   put or `get` does. The cases' reads of the lock table ran on one kernel and one file system.
5. A `get` under a replaced root, and under `NoSync`, runs no block and reads as before.
6. The second write's other limits stand, as its entry states them: storage that tears a sector under the second
   write, ext4's default mount, the close of a handle admitted beside an empty log, a failed `create`, and its limit
   10, a rebuild of the index, for the span between the step's `ROLLBACK` and its pass (limit 1's table).
7. A connection of the same process on a compartment's file that no handle of this crate owns, a caller's connection
   ahead of `adopt` among them. The close of the shared descriptor, with the crate's last connection on the file,
   releases that connection's locks on the index. So does a later handle's close beside a compartment admitted with
   no share.
8. An index kept in the process's memory. Under a file system layer of the engine that keeps the index there, the
   step finds no index file, and a step beside a log that holds bytes refuses. No store opens under such a layer.
9. Frames that a batch spilled stay in the log behind a refused or an ended batch, and under a later commit they are
   what the device holds: the first-use step refuses over them and copies nothing.
10. A writer's update of the index header that outlasts the engine's retries. The step's `BEGIN IMMEDIATE` answers
    the engine's protocol error, code 15, and the block quarantines, where the base's reading answered busy.
11. A handle that a put quarantined outside the block, at the root's sync or at a write, still runs an owed block at
    a `get`. Where that block refuses, the fault stays the earlier one and each further `get` of that compartment runs
    the block again. The put that fails at the root's sync is the put whose block is then owed, so one handle of one
    process reaches it, and each further `get` costs one step under the write lock (about 20 ms at the threshold,
    about 3 s near the bound). No case holds this. A first use whose connection stays inside its transaction behind
    one more `ROLLBACK` closes that connection. Where that first use carried no fault, as a busy answer does, and the
    handle held none, the call quarantines at `close a connection left inside its transaction`, a step text outside
    the block's three, so the next `get` of that compartment opens it again and runs the block; where it carried one
    of the block's three faults, the handle keeps that fault, and the next `get` answers the quarantine and opens
    nothing.
12. The index's map of frames to pages. The pass and every other checkpoint take each frame's page in the file from
    the engine's tables in the index behind its first 100 bytes, which the step does not read; a change of those
    tables beside an intact header and log reaches the file unchecked, as it reaches every reader (69258 to 69277).

Outside this entry: one crate for what the three adapters share, and a rule of the deployment in place of the
comparison.

## What is read in the engine's source and not measured

The layout and byte order of the index header, the salts' copy of the log header, the engine's checksum and its byte
order, the order of the index header's restart and the log's truncation, the copied count and its stale state, the
order of the two copies' writes and the comparison of the first copy alone at `BEGIN IMMEDIATE`, the header's own
checksum and `isInit` byte, the index kept in memory under the exclusive locking mode, the
header writes that stand under the write lock, the spill of a large transaction's frames, the next connection's
truncation of the index and its recovery, the engine's short-read error at a checkpoint's read past the log's end,
the pass's map of frames to pages, and the unchecked read of the pass and of the close checkpoint: each is
read in `sqlite3.c` at the lines cited above. The cases run the engine over each of the first-use states of limit 1
that they name and read its answers; none of them measures the engine's code paths themselves. The harness figures of
the opening paragraph, the five roads to a count of 0 and the 60 device recordings were run outside the repository,
on its authors' builds, and this entry's head reran none of them.
