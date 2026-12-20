# The first-use step compares the log with what the engine admitted
Area: SQLite record store

Behind a failed sync of the log the kernel can hold the failed pages clean: they stand in its cache and not on the
device. The process ends with the log in place, and the next `open`'s connection admits the log's frames from the
cache at its first read. Where the kernel drops those pages between that read and the step's own read of the log, as
memory pressure alone can, the second write of
`293-the-first-use-step-writes-the-log-again-before-it-copies-a-f.md` reads what the device holds, writes it back
and syncs it, and its pass copies what the log's file then holds at each frame that the index names. With no power
loss the store then lacks acknowledged commits at every later start. An outside harness measured it on the default
branch: 39 of 39 acknowledged commits absent, with the open answering `Ok`; and on a build of the second write with
the drop behind its first MiB, 33 of 322 absent. The same stops with no drop lost nothing. That entry states the
state as its limits 8 and 13 and leaves it to a ticket of its own, in the form that the decision panel ruled on 17
December; this entry is that ticket's.

The comparison holds this: through the step's pass, no frame of a commit that never wrote its commit mark enters the
store file, and every frame that the pass copies either sums to the checksum that the engine admitted or belongs to a
peer's commit behind the step's `ROLLBACK`. The sum is the engine's 64-bit running checksum, no cryptographic check.

## The rule

`rewrite`, the function of the second write, does these things in this order beside a log that holds bytes, for
`open` and for `from_connection` alike, and `compare`, `index_header` and `rewrite_prefix` hold its comparison:

1. It reads the page size with `PRAGMA main.page_size`. The NOOP reading `PRAGMA main.wal_checkpoint(NOOP)` leaves
   the step, and its statement and the helper `row` are private to `store.rs` again.
2. It runs `BEGIN IMMEDIATE`, which takes the write lock under the connection's own busy handler, and requires that
   `main` stands in a write transaction.
3. It reads both copies of the engine's index header and the copied count behind them, the first 100 bytes of the
   index file, through the descriptor of the section below. It takes the count of admitted frames, the log's salts
   and the checksum of the last admitted frame from the header. Where the two copies differ, where the first copy's
   byte 12 is 0, where its own checksum does not hold, or where its first word, the index's format version, is not
   3007000, it refuses.
4. Where the admitted count is 0, it requires nothing of the log and reads and writes none of it.
5. Else, where the copied count stands above the admitted count, or the log's file is shorter than its header and
   that many frames, it refuses and writes nothing.
6. Else it reads the log's header of 32 bytes through the descriptor that the step opened and compares its salts
   with the index header's. Where they are equal it writes the header back and starts the running checksum over the
   header's first 24 bytes; where they differ it refuses and writes nothing.
7. It reads the frames in pieces of whole frames, of at most 1 MiB (`PIECE`) and of at least one frame. Each frame
   of a piece enters the running checksum, and then the piece is written back at its own offset from the buffer that
   was summed. No second read of a piece stands between its sum and its write.
8. Behind the last piece it compares the running checksum with the index header's. Where they are equal it syncs the
   log through the step's sync function; where they differ it refuses.
9. It ends its transaction on every path behind the `BEGIN IMMEDIATE` by `ROLLBACK`, as the `293` entry has it.
10. Where every comparison held, the step runs the pass and the sync of the emptied log, as
    `291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`,
    `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md` and the `293` entry have them. Where one
    failed, the call answers the refusal and runs no sync and no pass.

What it answers. A comparison that fails, an index file that cannot be opened or read, a store file that has no entry
in the crate's list, and an index whose name is gone or names another file than the list's descriptor answer
`OpenError::Failed` at the new step text `compare the log with the engine's index` (`COMPARE`), with the class `Other`
and the code 0. It was weighed against the step's two texts: `empty the store's log`, an engine error's and a busy
step's answer, and `sync the store's log`, a failed read, write or sync of the log. A log that differs from what the
engine admitted is neither: the device has not failed at this call, and a retry beside a live peer meets the same
refusal. No variant, field or public item is added. A failed read, write or sync of the log, and a failed read of its
metadata under the lock, answer `Failed` at `sync the store's log` with the system's code, as the `293` entry has it. A
busy `BEGIN IMMEDIATE` is the step's one busy answer ahead of the pass: `Failed` at `empty the store's log` with the
class `Busy` and the code 5, with the store usable, the step still owed and no byte written. An engine error of the
page size, of a `BEGIN IMMEDIATE` that is not busy or of the `ROLLBACK`, a `BEGIN IMMEDIATE` that leaves `main`
without a write transaction, and a transaction still open behind the step answer at `empty the store's log`, as the
`293` entry has them. Where more than one applies, the order is the `BEGIN`'s answer, the log's failed read, write or
sync, the comparison's refusal, the `ROLLBACK`'s answer. Each returns no handle and closes the connection with the
close checkpoint held, by the landed rule of the `277` entry: "A refused call closes its connection as every refusal
does, with the close checkpoint held, so the log keeps what it holds." That close matters here: the engine's close
checkpoint copies by the same unchecked read as the pass (`sqlite3.c:69488`), and it does not run where the setting
holds it (`63202`).

A commit that a peer makes behind the step's `ROLLBACK` and ahead of its pass stands behind that peer's own commit and
its sync, or, for a peer that syncs no commit, behind the engine's sync of the log ahead of the pass's copy: the pass
copies its frames with no second write by this call, as the landed step copied a peer's frames that came behind its
reading. The count that the step compares is the count under its lock, so a commit that lands ahead of the `BEGIN
IMMEDIATE` is read, written back and synced with the rest.

## How the step reads the index header

Each fact is read in the engine's source, SQLite 3.54.1 as the workspace's binding compiles it in; lines are given as
`sqlite3.c:line` of that binding.

- **Where it stands.** The engine keeps what it admitted in `struct WalIndexHdr` (`sqlite3.c:67193` to `67205`), 48
  bytes, in two copies at bytes 0 to 47 and 48 to 95 of the index file (`67183`). Recovery (`68420` to `68476`) and
  each commit (`71210` to `71217`) set them.
- **The byte order of each field.** The count of admitted frames (`mxFrame`) is the 32-bit word at byte 16 and the
  checksum of the last admitted frame (`aFrameCksum`) the two words at bytes 24 and 28, each in the host's byte order:
  the engine writes the structure as a copy of its memory (`67855`, `67857`). The salts (`aSalt`), bytes 32 to 39,
  hold the log header's bytes 16 to 23 as they stand in the file (`68361`), so the step compares them byte for byte.
  The running checksum is the engine's (`walChecksumBytes`, `67760`): over pairs of 32-bit words, `s1 += w0 + s2`
  and then `s2 += w1 + s1`, wrapping, with the words big-endian where the log header's magic number has its low bit
  set and little-endian otherwise (`68358`, `67941`). It starts over the log header's first 24 bytes (`68364`) and
  goes on, for each frame, over the frame header's first 8 bytes and the page (`67942`, `67943`).
- **Where the admitted count is 0.** The engine restarts the index header first, with new salts and a count of 0, and
  touches the log's file second: in a truncating checkpoint (`69337`, `69338`) and ahead of a writer's first frame
  (`70854`, `71046`). A process that ends between the two, or a truncation that fails, leaves a log with its old
  header and frames beside an index that admits none of them, while a connection keeps it. So at a count of 0 the
  comparison requires nothing of the log: it reads no byte of it, its length included, and the step goes on to its
  pass, which copies no frame.
- **The copied count.** Bytes 96 to 99 hold the engine's count of frames that checkpoints have copied into the file
  (`nBackfill`, `67267`), a word in the host's byte order, which the engine keeps at or under the admitted count
  (`67214`). A writer that starts the log again publishes a header with the count 0 and only then clears the copied
  count (`69114`, `69115`); killed between the two, it leaves a stale copied count while a connection holds the
  index, and frames that a later writer commits at numbers under it are not copied by a checkpoint (`69176`,
  `69208`) and are dropped by a truncating one all the same (`69315` to `69338`). The step refuses where the copied
  count stands above an admitted count of 1 or more. At an admitted count of 0 it goes on, and its pass, which starts
  the index header again, clears the copied count (`69337`).
- **Where the two copies differ.** The engine writes both under the write lock (`67846` to `67858`), and a reader that
  finds them unequal runs recovery under that lock (`69573`, `69668` to `69684`). Two copies that differ under the
  step's lock are no state the engine leaves: the step refuses, at a count of 0 too.
- **A header that the engine would not take.** A reader takes a header only where its two copies are equal, its byte
  12 (`isInit`) is not 0, and the running checksum over its first 40 bytes, of words in the host's byte order from a
  sum of 0, equals its two words at bytes 40 and 44 (`aCksum`); else it runs recovery under the write lock
  (`walIndexTryHdr`, `69573` to `69582`). Behind a header it takes, a reader refuses the open where the header's first
  word, the index's format version in the host's byte order, is not 3007000 (`WALINDEX_MAX_VERSION`, `67150`,
  `69700`). The step takes the header by the same rules and refuses another, at a count
  of 0 too, so an index page of zeros reads as a refusal and not as a count of 0. The rule tells a malformed header
  from a whole one at the read; it tells no stale header that is whole from a fresh one, as limit 11 states.
- **Where the connection holds no index file.** A connection whose locking mode was exclusive at its first read of the
  log keeps the index in its own memory (`68626`, `67684`) and cannot leave that mode (`66370`). `from_connection`
  refuses a connection whose main locking mode is not normal, at `check the main locking mode`, and `open` sets no
  locking mode, so no handle's connection holds its index in memory by that mode. A connection on the engine's
  `unix-excl` file system also keeps its index in its own memory, and it passes that check; the binding's interface
  names no connection's file system, so the crate cannot refuse it, and a caller of `from_connection` uses the
  default `unix` one. Beside such a connection the step reads the file at the index's name: a stale file there can
  pass the comparison or, at a count of 0, skip it, and a missing file is refused. Where the index file cannot be
  opened or read, the step refuses and copies nothing.
- **Why the read is stable under the write lock.** Every write of the header stands under the write lock (recovery
  `68309`, `68476`; a commit `71016`, `71217`; a restart of the log by a writer `70833` or by a checkpoint `69312`,
  `69106` to `69114`), which `BEGIN IMMEDIATE` takes (`70682`), failing where the header moved since the
  connection's own read of it (`70693`). So from its `BEGIN IMMEDIATE` to its `ROLLBACK` the step reads a header
  that no connection changes, and the count it compares is the count its pass copies, but for a commit between the
  `ROLLBACK` and the pass, which its writer syncs. The copied count behind the two copies can rise under the lock: a
  peer's checkpoint that falls back to a passive one beside it (`71315` to `71322`) copies by the plain read and
  stores its count (`69291`), never above the admitted count, so the refusal of a copied count above it stands.

## The descriptor on the index is shared, and closes with the last handle

The engine holds its locks on the log as `fcntl` record locks on the index file (`unixShmSystemLock`, `45405`), and
the system releases every such lock of a process on a file when the process closes any descriptor on it. In the
outside harness a live producer died by a bus error behind such a close in 7 of 7 runs, against 0 of 4 with the
descriptor kept. So the crate holds at most one descriptor on the index of each store file, shared among its handles
on that file. The list `SHARES` of `src/lib.rs` holds one entry for each such file, keyed by the file's device and
inode, with a count of shares and the descriptor that a step opened. Each `create`, `open` and `from_connection`
takes a share, step or no step: `create` behind its making of the store file, `open` behind its checks by name and
ahead of its connection, and `from_connection` at its entry, on the file that the engine names. The handle keeps its
share beside its connection and gives it up behind that connection's close, and a refused call behind the close of
its own. A share is taken ahead of the connection's open, since a last handle's close between a connection's first
read and a later take would drop that connection's lock.

The step finds the entry by the store file's device and inode, opens the index read-only into it by the index's name
where the name stands for a regular file and the entry holds no descriptor, and reads the 100 bytes through that
descriptor with a positioned read. Where it finds no entry, where the index's name is gone or stands for no regular
file, or where the name stands for another file than the entry's descriptor, it refuses. The last share's drop removes the entry and closes its descriptor under the list's lock,
since a close outside that lock can fall behind a new call's open of a second descriptor. A file-backed store needs
its own share before admission. If the first metadata lookup fails and admission reaches the main-file check, it
retries before reading the schema. A second failure refuses admission; a connection handed over in a transaction
keeps its transaction refusal. As required by `from_connection`, the caller keeps the store's name and directory
entries in place. The crate's function that names the log also names the index by appending `-shm` to the store
file's path; for an adopted connection this is the path that the engine names. The
cost is one open descriptor for each store file on which a step ran, while a handle on it is open.

The checks of `310-open-admits-a-standing-file-by-its-type-its-owner-and-its-on.md` stand ahead of the take in `open`,
whose share is taken behind its last check by name and its repair of a masked mode. In `from_connection` the share is
taken at the entry and `preflight`'s checks of the main file's count of names and owner and of the log's length stand
behind it: a call that they refuse drops its share behind the close of its connection, and the case of the shared
descriptor reads no entry and no link of the index behind such a refusal.

Weighed and not taken, one line each:

- A descriptor closed inside the step: its close drops the process's locks on the index.
- A list that keeps the descriptor while the index has a name: two cases of the package `tod` refuse a descriptor left
  under the data directory behind the last handle.
- A read of the engine's mapping of the index through the process's memory file: it reads on Linux alone.
- A read through the engine: no interface of 3.54.1 gives the salts or the checksum.
- The reading's count with the last frame's commit mark: it passes a failed commit over an earlier failed commit of
  the same length.
- The engine admitting the log again, on a connection in its exclusive locking mode with the close checkpoint held:
  built outside the repository for all three stores, it lost nothing in 60 device recordings, but answered busy,
  behind the 5 seconds of the busy timeout, to every second connection on the record store and the blob store beside
  a log with a frame; 58 of 1,027 cases of the store crates and the package `tod` read red, 49 by that answer, and it
  has no form for an adopted connection.

## Why the comparison is with the index header and not with the log's own chain

A log can hold frames that check against its own header and that the engine never admitted. A transaction larger
than the pager's cache writes frames into the log ahead of its commit (`pagerStress`, `sqlite3.c:63662`), each with
the header's salts and the running checksum (`67873` to `67890`) until the transaction overwrites one of its own
frames (`71113`), behind which the engine writes them with zeros at bytes 8 to 23 until the commit (`67895`, `71135`);
a rollback leaves them in the file (`70742`), and
the next transaction writes its frames at the same offsets (`71045`, `71094`). So where the kernel wrote a
turned-back transaction's frames out and the next commit, of no more frames, failed its sync with its pages left
clean, the device holds the turned-back frames where the engine admitted the commit's. Their salts are the header's
and their chain holds, so a check of each frame against the log's own chain passes them, and the pass would copy them
into pages that the index names for other frames. The checksum that the engine admitted is not theirs, so the
comparison refuses them. The case of a refused commit's frames holds that difference, and the cases of a drop
cannot: zeros behind the device's copy's end fail any chain.

## What a refusal leaves, and what a later start reads

A refused call's step has copied no frame: the store file keeps the bytes it held at the step, no checkpoint ran in
the step, and the log's file holds what
the step read. The pieces that the step wrote back hold the bytes it read, with no sync behind them. The engine's
index still counts the frames it admitted while a connection holds it. Once the last connection on the file has
ended, the next connection is the first: the engine truncates the index (`sqlite3.c:45556`), finds its header bad
and runs recovery (`69684`) over what the device and the cache then hold. That recovery sets its count at commit
frames alone (`68420`), so it admits a prefix of the log that ends at a commit and no frame of a turned-back
transaction. Every commit that the device holds whole, with every frame ahead of it, stands in that prefix. A commit
whose own sync passed is such a commit, unless an earlier commit's failed sync left frames ahead of it off the device.
A commit whose sync failed can be absent; that commit answered its error. Where it is the store's creation, the later
`open` answers `ApplicationId { found: 0 }`, as three recordings of the outside harness show. Behind a refused first
use, the next recovery admits a dead writer's whole commit where the device holds it, which stands within the record
store port's text for an unknown outcome. Where another connection's checkpoint had already copied the differing
frames into the store file by the unchecked read (limit 6, and the last row of limit 1's table), the refusal leaves a
log whose later recovery reads older frames over newer pages of the store file; the base truncated such a log where
its copied count equalled its admitted count.

## The roads of a second process and of the service alone

The rows below are of the campaign's outside seat on store sync faults; its harness stays outside the workspace, and
no verdict of this entry rests on a row of a prototype. Each figure "under the comparison" below is an outside
observation of the seat on a store build that this entry does not name, and no run of this entry's head made it.
Each row's mechanism is the seat's: a row "on a device" ran
over a device that fails its writes, a row of "sector cuts" replays a device's write log at each cut, as the `293`
entry's section on the evidence describes the harness, and a model case drops the log's pages by the harness's
model of the page cache. The lane reads the model cases of the seat's binary
`dropped_log_pages` on the branch `tod/tod-1/outside/explore-store-sync-faults/bet-20` at `8a267ea2`, in place of
every earlier commit that the rows below name. At the earlier commits those cases stop behind the second write of the
first-use step, so on a base that holds the `293` entry's step they read green on the base and on the head and say
nothing of this entry. At `8a267ea2` each case stops ahead of the step's read of the log, the record store's second
one-byte read of `store.db-wal`, reads red on the default branch at `3e01c4cb` and has a control that reads green at
the same stop with no drop.

- **A second process that a kill ends inside a commit, beside a holder.** The row is the seat's first-frame case: a
  commit of one note that a kill ends behind its first whole frame. On the default branch the store opens, is
  malformed and holds 31 of 31 acknowledged commits unreadable; under the comparison the open refuses, with 0 of 31
  absent. A row built from two small commits of one table is green on the base and says nothing, so it is not that
  row. The road has three ends: a one-frame dead commit, with nothing acknowledged absent; a dead commit whose first
  frame is another page, with every acknowledged commit unreadable; and four notes, with 11 of 51 absent. The seat's
  cases stand on `tod/tod-1/outside/explore-store-sync-faults/bet-17` at `8ddc4f11` (`dropped_log_pages`, the cases
  of a kill that ended a transaction).
- **The holder's end of that road.** Where the service's loop returns behind the failed write, its close finds an
  index that counts no frame, copies nothing and removes the log, and every later start reads whole (48 of 48 rows of
  the seat on a device). Where a kill ends the service inside the failed sync, the default branch's record store can
  end as a file that no start opens (32 of 32 on a root of 32 deliveries) or pass with the first frame of a command
  that wrote no commit mark; under the comparison the open refuses once and the next start opens (8 of 8). The seat's
  scripts stand beside its report on `tod/tod-1/outside/explore-store-sync-faults/bet-18`.
- **A command that commits nothing as the first opener.** Behind a kill of the service inside a failed sync, where
  the first process to open the record store is a command that commits nothing (`tod status`), the landed step
  copies a frame that the device never held and the page of the table `meta` is zeros; from then on no open of the
  store passes its validation and every acknowledged event is unreadable (4 of 4 rows of the seat on a device, branch
  `tod/tod-1/outside/explore-store-sync-faults/bet-18`). Under the comparison the first-use step refuses with nothing
  copied, the command answers that the stores did not open, and the service's next start opens with every event (4 of
  4).
- **The service's own start as the opener that ends ahead of its first commit.** Behind a kill of the service inside a
  failed sync, a later start that ends between the record store's first use and its first commit (it returns 1 for
  its spool, is killed, or loses power in its start-up) leaves the page of the table `meta` as zeros for good on the
  landed step: by a power loss in 25 of 238 sector cuts of the seat, and by its own return or a kill in 4 of 4 rows
  each, with no command of an operator. Under the comparison the seat's prototype loses at 0 of 3,629 cuts. The rows
  stand on `tod/tod-1/outside/explore-store-sync-faults/bet-19`.
- **The service alone on a root.** A kill behind its failed commit, and the log's pages gone behind the next start's
  validation, leave the page of the table `meta` as zeros, and no start opens again, every acknowledged event
  unreadable (5 of 5 rows of the seat on the default branch, both roots). The lease of issue #305 excludes a command
  beside the service and none of this. Under the comparison the store refuses once and the next start opens (3 of 3).
  The rows stand on `tod/tod-1/outside/explore-store-sync-faults/bet-19` at `da646107`; the model cases are those of
  the binary `dropped_log_pages` whose name holds `the_service_alone`.

## What changes for a caller

- An `open` or a `from_connection` beside a log whose bytes are not the admitted ones answers `Failed` at `compare
  the log with the engine's index` and returns no handle, where it answered `Ok` and copied those bytes into the
  store file.
- The refusal stands while another connection holds the index, a peer handle's or another program's (limit 1); a
  further call can also fail earlier, at a read of its own that meets the dropped pages (limit 3).
- Each `open` and `from_connection` beside a log that holds admitted frames runs the engine's checksum over the bytes
  it reads to write back; the section on the cost states the figures.
- The step makes one statement fewer ahead of its lock: an adopted connection's authorizer sees no compilation of the
  reading. Beside a log that holds bytes and no admitted frame, the step writes and syncs nothing ahead of its pass.
- The process holds one open descriptor on the index of each store file on which a step of this crate ran, from that
  step to the close of the last handle on the file.

## What stays

1. **The states of a log at a first use, and what closes each.** A state is closed where the step copies no frame
   into the store file but one whose bytes the engine admitted. The column "The second write" is the base, the
   step of the `293` entry.

| State | This entry | The second write | Open |
|---|---|---|---|
| Admitted frames stand in the page cache and no sync has made them durable | keeps it closed | closes it: the step writes the log again and syncs it ahead of the pass | |
| The kernel dropped such frames' clean pages ahead of the step's read, so the device's older bytes stand at their place | closes it: the call is refused and nothing is copied | copies the device's bytes | |
| The device holds a turned-back transaction's frames at an admitted commit's place | closes it | copies them: their own chain holds | |
| A log shorter than its admitted frames | closes it, with no byte written | syncs the short log and runs the pass into the engine's short read | |
| A copied count above an admitted count of 1 or more | closes it | copies nothing and empties the log | |
| An index that admits no frame, a count of 0, under salts unlike those of a log that keeps its old header and frames, beside a holder of the index | closed: the step requires nothing of the log and reads and writes none of it, and the engine admits none of its frames | closed | None. Reached on the default branch by five roads beside a holder, run outside the repository: a failed truncation inside a first-use step, or inside the pass at the log's bound; a writer that ends, or whose write fails, between the index header's restart and the log header's write; and a failed sync of the new header whose pages are dropped. No acknowledged write was absent on any, and a comparison that requires the salts at a count of 0 refused a healthy start. |
| A dead commit of a second process beside a holder: one frame, a first frame of another page, or four notes | closes each end, by the end state that `a_refused_commit_s_frames_in_the_place_of_a_later_commit_s_are_refused` holds and by the engine's recovery as the section on a later start reads it: the open refuses, and the next start behind the last holder's close admits the prefix of whole commits that the device holds; no case runs the road of two processes or kills a process | one frame: nothing absent; a first frame of another page: every acknowledged commit unreadable; four notes: 11 of 51 absent (the seat's rows on the default branch) | |
| A stale copied count that later commits have reached or passed | no | no | It reads as a count that a checkpoint left. It needs a writer killed inside the engine's restart of the log while another connection keeps the index; the `291` entry's limit 9 stands. |
| Dropped frames beside a second connection on the file that runs a checkpoint of its own while the index counts them: another handle of this adapter at its pass or its close, the engine's automatic checkpoint, a last close with the close checkpoint on | no: a refusal protects the calling connection alone and stands until the last connection on the file has ended | no | That connection copies by the unchecked read; the `291` entry states it as its limits 1 and 3. No case runs a peer that copies. |

   The row of a count of 0 needs a holder of the index, as the last three rows need a second connection on the store
   file. With one process and one connection on a root, every state of the table that can arise is closed for the
   connection that `open` makes, which sets `wal_autocheckpoint` to 0, and for an adopted connection whose automatic
   checkpoint is off and whose caller ran no checkpoint ahead of the hand-over. An adopted connection's automatic
   checkpoint, at a pending layout step's or the raise's commit among others, and a checkpoint that its caller ran
   ahead of the hand-over copy by the unchecked read ahead of the comparison, as limit 6 states.
2. **Bytes 8 to 23 of a frame header.** The engine's checksum covers a frame header's first 8 bytes and its page, and
   no frame's salts or stored checksum. A frame of an earlier generation of the log with the admitted frame's page
   number, commit mark and page passes the comparison with other bytes there; a later recovery would end its prefix
   ahead of that frame. No run showed such a log.
3. **A read ahead of the step.** The call's checks read the file through the index ahead of the step. Where the pages
   left ahead of those reads, a check can answer its own error first, `Damaged` among them, with nothing copied.
4. **The evidence.** The cases write the device's copy over the log through the test's own descriptor; no case drops a
   page from a page cache, cuts power or fails a device. No case fails a sync or kills a process: the writer closes
   with its close checkpoint held, and each later start is a later connection of the same process once its last
   connection on the file has closed, whose first read rebuilds the index as a new process's would. The copies hold
   zeros past a durable prefix or a turned-back transaction's frames; no case puts an earlier generation's frames, a
   block's stale bytes or a partial drop there, and the comparison's refusal of those is read from its checksum over
   the admitted range. The cases ran on Linux 6.18 on XFS, on aarch64, and their reads of the lock lines of the
   process's own descriptors on the index, from `/proc/self/fdinfo`, ran on that kernel and that file system alone.
   A first form of those reads counted the same rows in the kernel's whole lock table, `/proc/locks`, which is no
   steady reading under parallel test jobs: three of 64 seeded runs were red at `5c642934`, and the same reading
   lost one line in 2 of 90 runs on another lane.
   An `index_header` that closes the entry's descriptor behind its read turns
   `a_drop_beside_a_peer_that_keeps_the_index_is_refused_until_the_peer_ends` red at
   `the peer keeps its lock behind the refusal` (left 0, right 1) and the other two cases of the lock lines red
   ahead of those lines, at the equality on the entry's descriptor; one that puts a new descriptor in its place
   keeps the first case red at that line and turns
   `a_handle_that_ran_no_step_keeps_its_locks_behind_a_second_handle_s_drop` red at
   `behind the second drop; created: false` (left 0, right 1) and the child of
   `a_handle_whose_close_fails_behind_an_ignored_rollback_keeps_its_share` at
   `the engine's descriptor and its lock on the index stand: the close failed` (left `(2, 0)`, right `(2, 1)`),
   each in one run on that kernel and file system.
   The outside harness ran an earlier build of this form over the record store
   and the blob store: 0 acknowledged records absent in 56 recordings, each start answering the step's failure.
5. **A healthy log pays the checksum,** as the section on the cost measures.
6. **The second write's other limits stand,** as its entry states them: storage that tears a sector under the second
   write; ext4's default mount; a copy ahead of the second write's sync by the automatic checkpoint of an adopted
   connection or of a peer, which runs ahead of the comparison and by the unchecked read, with that entry's remedy
   for a caller, `wal_autocheckpoint` set to 0 before the call; the span between the pass's truncation and the sync of
   the emptied log; the open of the log by its name; and a rollback hook at a close with the transaction open.
7. **The engine's restart window** stands as the table of limit 1 has it, in its rows on the copied count. No run
   killed a writer between the engine's two stores.
8. **A connection of the same process on the store file that no handle of this crate owns,** a caller's connection
   ahead of its hand-over among them. Where the crate's last handle on the file closes beside it, the close of the
   shared descriptor releases that connection's locks on the index. The unit cases make this state with raw connections
   of their own process beside a handle's drop; the cases of a peer and of a holder that keeps the index take a share of their own for the
   peer's life, so its lock on the index stands through the refusal, which the case of a peer reads in the lock
   lines of the process's own descriptors on the index, from `/proc/self/fdinfo`. No run puts a second process on
   the index in this state. A second thread's take inside the span
   between a last handle's close, which can unlink the index, and that handle's share drop keeps the descriptor of the
   unlinked index, so every later step of the process on that store file refuses until its last handle drops; the
   refusal copies nothing, and no case makes that span. A handle whose `ROLLBACK` left its transaction open closes
   its connection and drops its share where that close succeeds; where the close fails, the engine's handle and its
   locks on the index stand, and the share stays to the handle's drop. That drop, where it holds the last share,
   closes the shared descriptor and so releases the process's locks on the index while the engine's handle that the
   failed close left still counts on them; the handle's drop of its connection, `settle`'s refused close and the
   adoption's early returns also drop their share behind a close that fails. An `Ok` from the close of a connection
   that does not own its engine handle, one wrapped by `Connection::from_handle`, closes nothing: the engine's handle,
   its transaction and its locks on the index stand, and the share drops all the same. The early drop rests on
   `from_connection`'s duty that the caller's connection owns its handle.
   Where another program removes and creates the index again under a live connection, the step reads a header that
   its write lock does not hold still, as every connection of the engine then does.
9. **An index kept in the process's memory.** A connection in the engine's exclusive locking mode keeps the index in
   its own memory and leaves an index file of an earlier session at the name untouched: the step then reads that file,
   or refuses where none stands; a stale header whose salts and sums match a prefix of the log passes, and the pass
   then copies what the memory index admits by the plain read. No handle of this crate opens in that mode, since
   `from_connection` refuses it and
   `open` sets none. A connection on the engine's `unix-excl` file system keeps its index the same way and passes
   `from_connection`'s check, as the section on the index header states; the caller's use of the default `unix` file
   system stands in place of a refusal.
10. **An index header under a writer's update that does not end.** The step's `BEGIN IMMEDIATE` answers the engine's
    protocol error, code 15, behind about 10 seconds of the engine's own retries, as every read of the store does
    there; the base's reading answered busy at once. A writer leaves the copies different only between its two writes
    of them.
11. **The index's own pages.** The comparison trusts the index header as the engine's record of what it admitted, and
    the engine syncs no page of the index. Where the kernel's write-back of an index page fails and memory pressure
    then drops it, a later read finds the page as the device last held it: zeros, which the engine's recovery
    rebuilds, or an older header that is whole. Under an older header with a count of 0 the step reads nothing of the
    log; under an older count with the log's salts, the shorter prefix passes. Either way the truncating pass copies
    no frame behind that count and empties the log, and the call answers `Ok`, so commits behind the older count that
    the store file does not yet hold are lost, where the engine still reads that count at the truncation. The header
    rule tells a malformed header from a whole one and detects no older whole header. The base has the same exposure
    at every checkpoint; no case or run drops the index's pages.
12. **A refusal behind a copy outside the step.** It needs a connection that copies the log's frames into the store
    file outside the adapter's step, by the engine's unchecked read: another program's checkpoint, the engine's
    automatic checkpoint, or another handle's pass or close. Where such a copy has already carried the frames that
    now differ, and the step refuses, including at a copied count equal to an admitted count of 1 or more, the log
    stays, and a later recovery reads older frames over newer pages of the store file; the base truncated that log
    where its copied count equalled its admitted count. By the lead's ruling of 19 December the form stays, and the
    state goes to the stores' list to be made and measured ahead of any change of the form.

Also out: the blob store and the intake spool, whose tickets of the same rule stand beside this one; one crate for
what the three adapters' log functions share; the rewrite ahead of the engine's first read; a rule of the deployment
in place of the comparison.

## What is read in the engine's source and not measured

The engine's lines of the sections on the index header, on the log's own chain and on what a later start reads are
read in its source and not measured: the layout and byte order of the index header and the copied count, the order of
the header's restart ahead of the log's, the stability of the header under the write lock, the recovery's count at
commit frames, and the spill and rollback that leave a turned-back transaction's frames in the log. One case reads
two of these fields against the engine: bytes 16 and 96 of an index that the engine wrote hold the admitted and the
copied count of its NOOP reading, 2 and 1, in the host's byte order. No case ran a
writer killed inside the engine's restart of the log, an index header under an update that does not end, or an index
kept in memory; the cases' fixtures make each other state through the test's own descriptors.

## The landed sentences this entry narrows

The landed entries keep their bytes. Each row quotes a sentence and says how it reads now.

| Sentence | How it reads now |
|---|---|
| `36-a-refused-store-keeps-its-files-as-they-were.md`: "The adapter leaves the judgment of a log's frames to the engine" and "`open`'s rustdoc states the rule and its reason." | The whole-page length rule still applies even when SQLite could recover the partial page. The adapter also compares the WAL with the index before the first checkpoint. The length rule is documented under `from_connection`. |
| The `291` entry: "its close keeps the log, which the next `open` empties." | A later `open` can refuse the retained log. After a comparison refusal, it leaves the WAL and index in place. |
| The `293` entry, its step 2: "`rewrite` reads the log's frame count with the reading `PRAGMA main.wal_checkpoint(NOOP)`, through the helper `row` of `store.rs`" | The count is the engine's index header's, read under the write lock, and no frame is appended between that read and the write-back. The reading leaves the step, with the entry's sentence that the count is taken ahead of the lock and with its limit 9, "A busy reading": an index header under a writer's update now meets the step's `BEGIN IMMEDIATE` and the engine's own retries. The helper and its statement are private to their module again. |
| The same entry: "The bound by the file's length covers a peer whose truncating checkpoint emptied the log between the reading and the lock: the write then puts back what the file holds and no byte past it." | Behind such a checkpoint the count under the lock is 0, and the step reads and writes nothing. The bound by the file's length leaves: a log that ends ahead of its admitted frames is refused, with no byte written. |
| The same entry: "The code judges no frame and holds no checksum." | The step runs the engine's checksum over the log header and the frames it reads, and compares it and the header's salts with what the engine admitted. |
| The same entry, its limit 8, "Pages dropped ahead of the second write's read": "Where the kernel drops the failed pages inside that span, the second write reads what the device holds and makes it durable, and the pass copies it unchecked, since the step checks no frame and holds no checksum." | The step refuses that log: it syncs nothing and runs no pass, and a later start recovers what the device holds. |
| The same entry, its step 1: "The engine holds its locks on the store file and on the index, so this descriptor's close drops none of them." | It stands for the log's descriptor. The descriptor on the index is shared among the crate's handles on the file and closes with the last. |
| The last sentence of the same entry's section "What stays": "The blob store and the intake spool, whose tickets of the same rule stand beside this one, a repair on ext4, the power cut on the deployment's class of volume and a check of the log's checksums are no part of this entry." | The check of the log's checksums against what the engine admitted is this entry. |
| The same entry, its limit 6: "The engine's restart window stands as well" | It stands but for one state: a step that meets a copied count above an admitted count of 1 or more refuses. A stale count that later commits have reached or passed reads as a count that a checkpoint left, and the `291` entry's limit 9 stands for it. |
| The same entry, its limit 11, "A soft file-size limit": "The second write writes at offsets up to the end of the range it covers" | The write ends at the last admitted frame, and a refusal ahead of the log's read writes nothing. The limit stands for a log whose admitted frames reach the process's limit. |
| `36-what-a-refusal-leaves-unchanged.md` 12 to 13: "While a connection is open, the adapter opens no store file through the standard library, since closing such a descriptor drops the process's locks on that file." | The adapter opens the index for reading through the standard library at a step and closes that descriptor only behind the close of its last connection on the store file, so no lock of its connections is dropped. |
| The `277` entry, "The log's descriptor and the engine's locks": the landed rule "reads for the files on which the engine holds a lock: the store file and the index" | It reads so still: the one close stands behind the last connection's. |

Two places of the `293` entry's section "The cases" are stale, and that entry keeps its bytes. It says that a read and
a write of each piece at one repeated or wrong offset turns no case red, where its cases
`the_second_write_puts_each_piece_back_at_its_own_offset` and `the_second_write_puts_back_no_piece_longer_than_1_mib`
hold it; this entry renames the first, below. And it names none of the cases added behind its writing, among them
`a_busy_begin_with_an_extended_code_is_the_steps_busy_answer`, `the_second_write_puts_each_piece_back_at_its_own_offset`
and `the_second_write_puts_back_no_piece_longer_than_1_mib`.

## The cases

The new cases stand in the module of the `291` entry's cases in `src/tests.rs`, beside the second write's cases and
on their fixture and seams: a connection that the case hands to `adopt`, whose authorizer marks the checks'
`journal_mode` pragma and stops at the step's `BEGIN IMMEDIATE`, the first `BEGIN` behind that mark; a sync function
that records each call with the log's length and whether the log's modification time has moved; and the crate's list
`SHARES`, which the cases of the shared descriptor read. At the stop the connection has read the file and admitted
the log's frames, and the step has read one byte of the log's header and none of its frames. The fixture is a
cleanly closed store beside a log that
one writer, with its close checkpoint held, filled in two or more acts, and the case keeps the log's bytes as they
stood between two of them. The device's copy is that earlier state with zeros up to the live log's length, which the
case writes over the log at the stop. The helper `refused` holds a refused call by five equalities: the answer at
`compare the log with the engine's index` with the class `Other` and the code 0, no sync, no checkpoint statement
compiled behind the stop, the store file's bytes of before the call, and the log's bytes as the case left them. Each
later `open` that a case names passes the engine's integrity check before it reads the records. The frame counts and
byte figures of the cases below are those of layout 3, and a later layout step moves them with the cases.

- `a_drop_ahead_of_the_step_s_read_is_refused_and_the_same_stop_with_no_drop_passes`: beside a log of 4 admitted
  frames in 16,512 bytes, the same stop with no drop answers `Ok` with the log's sync at 16,512 bytes with its time
  moved, the emptied log's and the directory's, one checkpoint statement and records 1 to 3 whole; with the device's
  copy of the first two frames the call is refused, and a later `open` reads records 1 and 2 whole and no record 3.
- `a_drop_behind_the_step_s_first_piece_is_refused_with_the_pieces_written_back_as_read`: a log of 955 frames in
  3,934,632 bytes, four pieces, whose device's copy equals the log through an offset behind the first piece and lacks
  the last commit. The call is refused, the pieces written back hold the bytes read, the log's modification time has
  moved, the step's thread wrote 3,934,632 bytes between the stop and the call's return, the whole admitted range,
  and a later `open` reads record 1
  and the large records 2 to 5 whole and no record 6.
- `the_second_write_puts_back_a_log_of_several_pieces_byte_for_byte`, a moved case, passes with every equality as it
  stands, among them the bytes written between the step's `BEGIN` and the log's first sync.
- `a_drop_beside_a_peer_that_keeps_the_index_is_refused_until_the_peer_ends`: beside a second connection that has read
  the file, holds its close checkpoint and stands under a share of its own, the same stop with no drop answers `Ok`
  with the control's syncs and one checkpoint statement; with the drop the call is refused, the lock lines of the
  process's own descriptors on the index, from `/proc/self/fdinfo`, still list the peer's shared byte, a further
  `open` while the peer stands answers the same refusal and
  copies nothing, and once the peer has ended an `open` reads records 1 and 2 whole and no record 3.
- `a_refused_commit_s_frames_in_the_place_of_a_later_commit_s_are_refused`: through the store's own calls a batch of
  four large records whose last put conflicts answers `Conflict` and leaves frames that the engine's cache spilled;
  record 3's commit takes the places of the first two of them, the log's third and fourth frames, and the device's
  copy holds a spilled frame at each of the two, as the fixture's guards read. The call is refused, and a later
  `open` reads records 1 and 2 whole, no record 3 and a count of 2.
- `a_log_header_of_other_salts_whose_checksum_holds_is_refused_with_no_byte_written`, in three legs, each a header
  whose sum over its first 24 bytes stands, in the checksum's word order: the checkpoint sequence plus 1 with 1 taken
  from each salt; the first salt alone plus 1, with 1 taken from the page size and the sequence plus 1; and the
  second salt alone plus 1, with the page size plus 1 and 2 taken from the sequence. Each call is refused, and the
  log's modification time has not moved.
- `an_index_whose_name_is_gone_at_the_step_is_refused`: the case removes the index's name at the stop; the call is
  refused and a later `open` reads records 1 and 2.
- `a_commit_that_lands_at_the_stop_is_synced_and_read_under_the_lock`: a peer commits at the stop; the call answers
  `Ok`, the step syncs the log at 20,632 bytes, and the handle reads the clock mark that the peer committed.
- `a_copied_count_above_the_admitted_count_is_refused`: at the stop the case writes the admitted count plus 1 at bytes
  96 to 99 of the index, through a descriptor of its own that it closes once no connection of the process stands.
  The call is refused, and a later `open` reads records 1 and 2.
- `a_log_cut_inside_its_last_admitted_frame_is_refused_with_no_byte_written`: the case cuts the log to 8,172 bytes
  or zero at the stop. Both lengths produce a comparison refusal. Neither refusal syncs or removes the WAL.
- `an_index_that_admits_no_frame_under_other_salts_beside_its_holder_passes`: a holder runs a truncating checkpoint and
  stays open, and the case writes the log's old bytes back, which leaves an admitted count of 0, index salts unlike
  the log header's and a log longer than its header. The call answers `Ok`, its syncs are the emptied log's and the
  directory's, and records 1 and 2 read.
- `the_shared_descriptor_closes_with_the_last_handle_and_behind_a_refusal`: behind an `open` that ran the step the
  store file's entry holds one share and one descriptor, and two links of `/proc/self/fd` name the index, the
  engine's and the crate's; behind the handle's drop there is no entry and no link. A call that the comparison
  refuses beside no handle holds one share and no descriptor at the stop, and no entry and no link behind the
  refusal; so does a `from_connection` that `preflight` refuses for a store file of two names.
- `a_handle_that_ran_no_step_keeps_its_locks_behind_a_second_handle_s_drop`, on Linux, in two legs: a first handle
  opens a store beside no log, or creates the store, and commits; a second `open` runs the step and is dropped. The
  lock lines of the process's own descriptors on the index, from `/proc/self/fdinfo`, list its shared byte 128 ahead
  of the second open and behind the second
  handle's drop; the first handle then commits and reads, and behind its drop the list holds no entry and no link
  names the index.
- `the_comparison_takes_an_index_header_only_where_the_engine_would` calls `compare` over files of the case's own,
  with no connection on them: the checksum of four words is 7 and 14 in the big-endian order and 7 and 14 times
  2^24 in the little-endian one; a call with no share answers the refusal and makes no entry; an index of a count
  of 0 beside a copied count of 5 answers `Ok` with no sync; a header of zeros, one whose byte 12 is 0 and that holds
  the version, two equal copies of another checksum, two copies that differ and two sealed copies of another version
  are refused; with the entry's descriptor held, another file
  renamed onto the index's name and the name removed are refused with the descriptor kept, each read in the entry;
  and a symbolic link at
  the index's name is refused with no descriptor in the entry.
- `the_rewrite_reads_the_checksum_order_from_byte_3_of_the_log` calls `rewrite_prefix` over a log of one frame of 32
  bytes, once with the low bit of byte 3 set and once with it clear, each with asymmetric words and the frame
  header's bytes 8 to 23 at 0xff: each leg sums to 41 and 64, worked out by hand, and leaves the file's bytes as they
  were. It covers the parser's choice of order; no store of this host writes the big-endian order.
- `a_handle_that_closes_its_connection_behind_an_ignored_rollback_drops_its_share`: a handle whose open ran the step
  is left in a transaction whose `ROLLBACK` its authorizer ignores; its commit answers `Unavailable`, the handle
  closes its connection, and the list holds no entry and no link names the index while the handle stands. A writer
  then commits record 3 beside the closed handle, and a later `open` beside that log reads it.
- `the_last_share_stands_through_its_connection_s_close`: an adopted connection with a close trace is the last share
  on a store whose adoption ran the step and opened the descriptor, so a second share masks no early drop. At the
  engine's close event the list holds one share and one descriptor; behind the handle's drop it holds no entry, and
  on Linux no link names the index. It reads the close event alone, and no concurrent take.
- `the_engine_keeps_its_copied_count_at_byte_96_of_the_index_and_the_step_passes_it`: a writer commits record 2, a
  reader stands behind the log's end, the writer's passive checkpoint copies the two frames, and the writer commits
  record 3, so the engine's NOOP reading gives 4 admitted frames and 2 copied. Bytes 16 and 96 of the index, read in
  a child process, hold 4 and 2. With the reader's transaction ended, the stop with no act answers `Ok` with the
  log's sync at 16,512 bytes, the emptied log's and the directory's, one checkpoint statement and records 1 to 3
  whole.
- `a_drop_beside_a_log_whose_every_frame_a_pass_copied_is_refused_and_no_drop_passes`: a writer commits record 2 and
  its passive checkpoint copies the two frames, so the NOOP reading gives 2 admitted and 2 copied. The same stop with
  no drop answers `Ok` with the log's sync at 8,272 bytes, the emptied log's and the directory's and one checkpoint
  statement; with the device's copy of the log's header alone the call is refused, and behind the writer a later
  `open` reads records 1 and 2 whole.
- `a_committed_batch_that_outgrew_the_cache_passes_beside_its_writer_and_behind_recovery`: under a cache of 16 pages
  a writer commits one batch of four large records and four events. A commit hook keeps the log as it stood ahead
  of the commit, and the fixture's guard reads a place of that log that holds the same page number and other page
  bytes behind the commit. The stop with no act answers `Ok` with the log's sync at its full length, the emptied
  log's and the directory's, one checkpoint statement and every record whole, in one leg beside the open writer,
  whose commit wrote the index header, and in one leg behind the writer's close, where recovery wrote it.
- `a_handle_whose_close_fails_behind_an_ignored_rollback_keeps_its_share`, in a child process: a prepared statement
  of the handle's connection stays unfinalized, so the close behind the ignored `ROLLBACK` fails. The commit answers
  `Unavailable`, the entry holds one share and one descriptor while the handle stands, and on Linux two links name
  the index and the lock lines of the process's own descriptors on it, from `/proc/self/fdinfo`, list its shared
  byte 128; behind the handle's drop there is no
  entry. The parent then opens the store and reads records 1 and 2 whole and no record 3.
- `a_share_across_a_close_that_unlinks_the_index_refuses_each_later_step_until_it_drops`: a share of the case's own
  stands across the drop of a handle whose close unlinks the index, so the entry keeps the descriptor of the
  unlinked file. A second handle that ran no step commits record 3 beside an index of another inode, and two later
  `open` calls each answer the comparison's refusal with both files' bytes unchanged. Behind the drop of the second
  handle and of the share there is no entry, and an `open` reads records 1 to 3 whole.
- `a_failed_read_or_write_of_the_log_ends_the_rewrite_with_the_system_s_error` calls `rewrite_prefix` over a file of
  the case's own that fails one read or one write with the code 5: the header's read, the header's write, the
  second piece's read and the second piece's write each answer that error, the first two with 0 bytes written and
  the last two with 1,046,512; with no failure the call answers the sum and writes the whole range.
- `beside_a_log_that_a_peer_emptied_behind_the_gate_the_step_takes_no_write_lock`: a peer's truncating checkpoint
  empties the log at the checks' `read_uncommitted` pragma, behind the gate. The call answers `Ok`, and the
  authorizer sees no `BEGIN` behind the checks' `journal_mode` pragma.

The case over a file of holes, `the_second_write_puts_each_piece_back_at_its_own_offset` on the `293` branch, is
renamed `a_refusal_by_the_salts_writes_nothing_into_a_file_of_holes` for what it holds: a refusal by the salts writes
nothing, and the file's count of blocks is unchanged. The case of a busy reading and the case of a reading with no
frame count leave with the reading; what the first held beyond the engine's code stays held by the leg of a denied
`BEGIN` in `a_denied_statement_of_the_second_write_refuses_the_step_ahead_of_the_pass`.

A piece written back from a second read of it through the step's descriptor, behind its sum, turns
`the_second_write_puts_back_no_piece_longer_than_1_mib` red at `next read offset` (left 32, right 1,046,512): that
case's file checks the offset of each read. A change of the log's bytes between two reads of one piece inside the
step has no case, since the crate gives a case no call between them; the diff shows each piece written from the
buffer that was summed. No case holds the index header's two copies differing under the write lock, which the engine
repairs at the step's `BEGIN IMMEDIATE` behind the crate's last stop; the direct case reads them differing in files
of its own. No case reads the big-endian order on a log, since no store of this host writes it; the direct cases
hold both orders of the checksum and of `rewrite_prefix`'s choice by byte 3. No case holds a
share dropped outside the list's lock or taken behind the connection's open, each of which needs another thread's take
or last drop on the file inside that span.

## The cost

Each `open` and `from_connection` beside a log that holds admitted frames runs the engine's checksum over the bytes it
reads to write back. No measure of the workspace times the step: the bench of `recovery_throughput` opens its
successor's store ahead of its timed span, beside a store just created, and the other benches create their stores, so
the measure gate's reading is no evidence on the step's cost; the direct timings of `open` below are. A bench of an
open beside a log of admitted frames needs a bench target, which this ticket's files leave out. A refused call that
passes the index, length and salts checks does the passing call's read, checksum and write-back of the admitted range
under the write lock, with no sync and no pass, so its cost stays under a passing call's; a refusal ahead of the
salts check writes nothing, and a retry over an unchanged log and index does the same work over the same pages. The
ticket's author measured, on release builds of the outside harness: against the default
branch of that time, which had no second write, the step's time about doubled with the log's length (13.4 ms against
9.3 at 351 frames, 21.9 against 13.0 at 938, 239 against 121 at 15.6 MB and 712 against 357 at 46.6 MB, 10 runs a
cell); against the second write's earlier head, a release build of this form read 18.4 ms against 14.6 beside 1,000
frames and 1,662 ms against 1,687 beside 255.6 MiB (medians of 7 runs a side on a loaded host), the checksum alone
0.56 ms and 36 ms; and at the log's bound, 65,215 frames, all admitted and none copied, a first use took 4.03 s on the
default branch and 6.09 s under a prototype of the comparison.

The builder read the figure again on this entry's build: a release program outside the workspace times
`SqliteStore::open` over a copy of a cleanly closed store beside a log of one-frame commits, all admitted and none
copied, built once against the base and once against the head, on an aarch64 host with a load average of 1 to 3. Two
alternating rounds of 7 runs a side read, as medians of each round: beside 1,000 frames (4,120,032 bytes) 62.0 and
62.2 ms on the base against 62.1 and 62.1 ms on the head, and beside 65,215 frames (268,685,832 bytes) 4,097.7 and
4,101.5 ms on the base against 4,098.1 and 4,101.3 ms on the head. At both sizes the whole open tracks the log's bytes
at about one rate on both sides, and these whole-open timings cannot resolve a cost the size of the checksum alone:
the runs did not time the checksum apart from the open, and they recorded no state of the device or the page cache.
