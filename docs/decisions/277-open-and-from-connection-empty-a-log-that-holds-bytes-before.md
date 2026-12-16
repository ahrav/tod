# Open and from_connection empty a log that holds bytes before they return a handle
Area: SQLite record store

This entry changes `36-a-refused-store-keeps-its-files-as-they-were.md` for a call that its new step refuses, and
completes the order that `37-the-admission-order-as-the-merged-code-runs-it.md` gives in its lines 9 to 20: the
step stands behind the last check of that order and ahead of the handle's return. The landed entries keep their
bytes; the table below quotes each landed sentence that this entry narrows and says how it reads now.

`SqliteStore::open` and `SqliteStore::from_connection` could answer a read, and acknowledge a commit, on rows
that no completed sync covers. After a failed sync of the log inside `COMMIT`, or after any writer that died
without a clean close, the next first connection rebuilds the log's index from the log, and the rows of the last
commits are visible again. The landed calls admitted them: the new handle answered a `get` of such a row as
stored, which the kernel accepts without a write, and its own commits landed behind those frames in the log,
where their sync passed and wrote the new pages alone. A power loss then cut the log at the frame that never
reached the disk, and every commit behind it was gone. A model that fails one sync call at a time read an
acknowledged write absent at 6 of the record store's 25 sync calls with one failed call and a kill, and read
none with a build of this entry's step.

## The rule

Both private bodies, `enter` and `adopt`, run the same step, in two parts: a gate and the step behind the checks.

The gate reads the log's entry twice. Ahead of the connection's first read of the store file (the statement that
sets `synchronous`), the call reads whether an entry stands at the log's name: `enter` reads it ahead of the
store directory's handle, and `adopt` ahead of the admission. A metadata error other than an absent entry counts
as an entry. Right behind the first read and ahead of the validation, the call reads the log's entry by its name
with no link followed, and judges this second reading:

- No entry ends the step: the call prepares no statement, takes no lock of the engine and syncs no log.
- An entry that is no regular file, or that has a second hard link, is refused with `NotRegularFile`, as
  `open`'s checks by name refuse such an engine file. `from_connection` read no engine file's kind or link count
  before; this is its one such read, and it keeps the standard library's open of the log from following a link
  to the store file or to the index.
- An entry of 0 bytes where none stood ahead of the first read ends the step too: this call's first read, or a
  peer's, made it.
- An entry of 0 bytes that stood ahead of the first read is opened read-only, synced and closed, with no
  statement. A log of 0 bytes does not show that its truncation is durable. The loss that this sync closes needs
  three faults: an earlier failed sync that left frames of the log unwritten; a step killed between its
  truncation and its sync, or a caller's own truncating checkpoint with no sync behind it; and a power loss ahead
  of the log's next sync, behind which the old log stands again in front of a newer file.
- An entry that holds bytes owes the rest of the step.

Behind the checks, with every pending layout step and the raise of a lower form level committed, and ahead of
the handle's making, the call reads the log's entry by its name again. Where none stands by then, the step ends.
Where it holds 0 bytes (a peer's complete checkpoint emptied the log meanwhile), the call syncs the entry as the
gate does and ends the step. Else it opens the log by its name, read-only, through the standard library; runs one
truncating checkpoint on the connection, the statement `PRAGMA main.wal_checkpoint(TRUNCATE)`; goes on only
where the answer's one row reads 0, 0 and 0, no busy lock and a log of no frames; syncs the log through the
descriptor it opened ahead of the checkpoint, which makes the truncation durable; and closes that descriptor. The
log's syncs run through the function that `enter` and `adopt` take for the directory's sync, so a unit case
observes each of them. The store directory's sync, as landed, follows the step. The step sets no setting of the
connection, and `create` runs no step: its layout's commit is synced by the engine.

The engine gives the answer 0, 0 and 0 to this statement only where the log holds no frame left to copy and the
log is truncated to no bytes. Where frames were left to copy, this statement synced the log, copied them and
synced the file through the connection's own descriptor before the engine stored the copied count. The engine
does not sync the log it truncated, so the step does. Every row visible at the call's first read then stands in
the file behind a sync, with no older log in front of it, within the limits below; a row committed later stands
in the log behind its commit's sync, as before.

The call cannot tell a recovered log from a live peer's, so a live peer's log that holds bytes is emptied too,
and the peer's next commit starts its log again.

Why two reads, and why there. Behind a connection's first read the log is never absent, since the engine makes
it there, so whether an entry stood is read ahead of that read; a build that synced every entry of 0 bytes turned
eight landed cases of the directory's sync red. The length is read behind the first read, since from that read on
the connection holds the index's shared lock and no later opener can rebuild the index behind the gate; a build
that judged the length from the earlier read left a peer's commit of that interval in the log. A gate behind the
validation would make a call that migrates copy its own synced commit; with the gate at the first read, the
landed kill case of the raise, `raise_at_open_is_whole_after_a_kill::kills_at_three_sites`, keeps its one frame of
4,152 bytes in the log and passes unedited.

Why the step stands behind the checks and ahead of the return. A store that the checks refuse keeps its file's
and its log's bytes, as the landed refusals promise. No read and no commit is answered before the step, since the
kernel accepts a stored record on a read alone. The order is the blob store's: the connection's first read, the
log's open, the checkpoint, the sync, the close.

Why the file's sync alone is not enough. A checkpoint with no truncation leaves the log's older valid prefix on
the disk, and after a power loss the engine reads a page from that prefix ahead of the file's newer page: rows
gone again, or a file the engine refuses as malformed. A build that accepted a full checkpoint where it copied
every frame left the power-loss image of the unit case of `open` (the store file as it stands beside the log cut
to a length saved behind record A, with no index) holding record A and not record B. The disk holds the same
state while a truncation is not yet durable, which is why the step syncs the emptied log, and an empty entry that
stood, before the call returns.

## A busy step

The step is busy where the engine cannot take a lock the checkpoint needs, by one of three causes:

- A peer inside a write transaction holds the write lock, and a peer inside a read of the log holds back the log's
  restart. For both the engine calls the connection's busy handler, so the statement waits as long as the
  connection's busy timeout allows (5 seconds on a connection that `open` made, the caller's on an adopted one)
  and then answers busy 1 with the log's frame counts.
- A peer's running checkpoint, an automatic one or another call's step, or a peer's rebuild of the index, holds
  the checkpoint lock. For that lock the engine calls no busy handler and answers at once: busy 1 with -1 and -1, the answer in which it read no
  frame count, copied no frame and tried no sync. The engine gives that answer also where it held that lock, gave
  up the write lock after the busy timeout and could not read the index's header beside the writer.

On the answer busy 1 with -1 and -1, and on no other, the call runs the statement again until the connection's
busy timeout has passed since the step began. It reads that timeout from the connection with
`PRAGMA busy_timeout` behind each such answer, keeps it nowhere and sets none, so an adopted connection keeps its
own and a zero timeout gives the answer after one run of the statement. The pause between two runs is one named
constant, `PAUSE`, 1 millisecond, and the loop reads a monotonic clock and nothing else. `PRAGMA busy_timeout`
answers 0 for a connection that carries a busy handler of the caller's own, so there the wait ends at once. The
clock bounds the start of a run: a run that begins inside the timeout can wait the engine's timeout once more for
a writer or a reader, so the step can take about twice the busy timeout, about 10 seconds in `open`. This is the
blob store's wait (`263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md`); adapters share no code, so the
loop is this crate's own.

A step that is still busy answers `OpenError::Failed` at the step string `empty the store's log`, with the class
`Busy` and the code 5; an engine error of the statement whose class is busy is the same answer with the engine's
code. The call returns no handle. The store stays usable: every other handle goes on, nothing is quarantined, and
the next `open` or `from_connection` finds the log's bytes and runs the step again. A busy step has acknowledged
nothing.

A busy step can have written the file. It leaves one of three states: nothing copied, where the checkpoint lock
was busy; every frame copied and the file synced, with the log kept, beside an idle writer or a reader at the
log's end; or a prefix copied with the file not synced, behind a reader's mark or a writer's commit during the
pass, which the next complete checkpoint makes good, since it syncs the whole file before it stores its count.
In both legs of the unit case of the busy step, beside a writer and beside a reader, the log keeps its bytes and
the file's bytes change: the engine copied the frame before it answered. The first limit below says what such a
state means under a power loss.

## Every other failure of the step

Every other failure refuses the call, with the store's files left as the failure found them: an engine error of
the statement that is not busy (an interrupt, an error of the checkpoint's own writes or syncs, a statement that
an authorizer denies), at `empty the store's log` with the error's class and code, or `Damaged` where the engine
reads the file as damaged; an answer that is not busy and does not read 0, 0 and 0, at the same step with the
class `Other` and the code 0; a failed read of the log's entry behind the checks, at the same step; and a failed
open or sync of the log, the empty entry's among them, at the step string `sync the store's log`. A refused call
closes its connection as every refusal does, with the close checkpoint held, so the log keeps what it holds.
Behind a failed sync of the emptied log, the landed cleanup of a refusal beside an empty log runs: where the
refused connection was the store's last and the caller's settings permit it, a cleanup connection removes the
emptied log and its index under the exclusive lock. A later call then finds no log and syncs the store directory
before it returns a handle; where the cleanup did not run, a later call finds an entry of 0 bytes and syncs it.

## The log's descriptor and the engine's locks

The landed rule that while a connection is open the adapter opens no store file through the standard library,
"since closing such a descriptor drops the process's locks on that file", reads for the files on which the engine
holds a lock: the store file and the index. In SQLite 3.54.1, the engine that the workspace's binding compiles in,
three grounds hold. The Unix layer opens every file but the main database file (the log among them, which it
opens as the write-ahead-log type) with the `UNIXFILE_NOLOCK` flag and the `nolockIoMethods` methods, whose lock
and unlock calls lock nothing. The pager's locks go to the main file's descriptor, and the log's locks
(`WAL_WRITE_LOCK`, `WAL_CKPT_LOCK`, the read marks) are taken on the index's descriptor, through
`unixShmLock` on the shared-memory node's handle. No caller hands the log's descriptor to a lock function. So the
close of the step's descriptor drops no lock, and the unit case `the_engine_holds_no_lock_on_the_log` reads the
system's lock lines of the process's descriptors (`/proc/self/fdinfo`) and fails on an engine that takes one.
Line numbers move with a version, so this entry names the grounds and no lines.

## What changes for a caller

- An `open` or `from_connection` beside a log that holds bytes takes the engine's checkpoint lock and write lock
  once and waits for readers of the log. Where the step stays busy, the call answers `Failed` with the class `Busy`
  and returns no handle; the landed call returned a handle with no lock taken.
- Under the write lock that call pays the copy of the log's frames that the file lacks, and it makes five sync
  calls where the landed call makes one: the engine's sync of the log, its one unchecked sync of the directory
  behind the first sync of a log that the connection opened with the create flag, its sync of the file, the step's
  sync of the emptied log, and the landed sync of the store's directory. Beside an entry of 0 bytes that stood
  before the call, a call makes one sync of that entry more than the landed call, and beside an absent log two
  metadata reads more.
- This is an exception to the specification's catalog entry B3.3, "Opening does work that does not grow with
  history": beside a log that holds bytes, an open's work grows with the log's length. The engine's automatic
  checkpoint keeps that length near 1,000 frames, or the largest transaction. A log grows past it on two roads,
  which two landed entries name for the log that the first open after a killed writer reads
  (`36-create-apart-from-open-the-check-order-one-reason-for-a-dama.md` 61 to 64;
  `37-the-record-store-s-adapter-after-its-first-review.md` 13 to 17): a reader whose snapshot holds the log's
  restart back while writers commit, and an adopted connection whose caller turned the automatic checkpoint off.
  An open now copies that log whole under the write lock as well as reading it.
- For an adoption beside a log that holds bytes this entry supersedes one sentence of the specification: "the
  constructor refuses a connection inside a transaction, sets no checkpoint pragma and leaves the caller's hooks,
  limits and cache size as it received them". The constructor now runs one checkpoint, which empties the caller's
  log whatever the caller's setting for the checkpoint on close. It still sets no setting: `wal_autocheckpoint`,
  the close checkpoint, the busy timeout, the cache size and the page limit read behind it as the caller set
  them, which the unit case of the adoption reads back. A caller's authorizer sees one checkpoint pragma for each
  run of the statement and, behind each answer of a peer's checkpoint, one read of `busy_timeout`; a denial of the
  pragma refuses the adoption, which a unit case shows, and a denial of the read refuses it by the same path. The
  ticket's probe of a build outside the repository read the rest: a progress handler's interrupt refuses the
  adoption with no frame copied, the commit, rollback, update and log hooks are not called, and the copy is
  bounded by the log's page count whatever the connection's page limit.
- A handle that `from_connection` returns quarantined, behind a failed sync of the store's directory, has emptied
  the log by then; the log's name stands, as `160-the-record-store-syncs-its-directory-at-open-and-quarantines.md`
  has it, with no frame of before the adoption.
- A store whose log or index the engine opened read-only opens and refuses the handle's first write. Beside a log
  that holds bytes the step's checkpoint is now the call's first write; by the engine's source it answers
  read-only there, which the call returns as `Failed` at `empty the store's log`. No case runs it.
- For `create` the calls, the locks and the syncs are the landed ones.

## The two edited landed cases

The step turns two landed cases of `from_connection` red, and each keeps its obligation in a form that the step
does not defeat: the frame that the case needs in the log is committed behind the adoption in place of ahead of
it.

- `a_quarantined_handle_over_a_connection_that_holds_its_close_checkpoint_keeps_the_log` (`src/tests.rs`) holds
  the sentences of `160-the-record-store-syncs-its-directory-at-open-and-quarantines.md` 43 to 50: the drop of a
  quarantined handle over a connection whose close checkpoint is held keeps the log with its frames, the drop of a
  handle that `open` made removes it, and the record then reads. It committed the record through a first adopted
  connection and then adopted a second under a sync function that fails every call; beside the record's frames
  that adoption's step now syncs the log through the same function, and in its landed form on this build the case
  fails with `the store opens: Failed { step: "sync the store's log", class: Io, code: 5 }`. Its five
  lines of the quarantined adoption move ahead of the first adoption, and nothing else changes: the quarantined
  adoption stands first, beside no log; the record is committed through a second adopted connection while the
  quarantined handle lives; and from there the case asserts what it asserted. The `open` that follows now copies
  the log inside the call, and its drop removes the emptied log.
- `adoption_preserves_the_callers_close_checkpoint_policy` (`tests/store_file.rs`) holds the sentence that an
  admitted handle takes back the setting for the checkpoint on close that its connection had before the call
  (`36-a-refused-store-keeps-its-files-as-they-were.md` 11 to 12): behind the handle's drop the log stands, with
  frames, exactly where the caller held the close checkpoint. It committed a frame through the caller's
  connection ahead of the adoption, which the step empties; in its landed form on this build the case fails at
  `assert!(fs::metadata(wal).expect("stat the closed WAL").len() > 0)`. Now a peer connection commits the frame
  while the handle lives, the peer closes, and the handle's drop is the last close; both assertions stand as they
  are.

## The landed sentences this entry narrows

Each landed sentence below stands in its file's bytes; this entry says how it reads now.

| Landed sentence | How it reads now |
|---|---|
| `36-a-refused-store-keeps-its-files-as-they-were.md` 12 to 13: "A refused handle or connection then closes without the checkpoint, so the main file keeps its bytes and the log keeps every frame it held." | It holds for a refusal by the checks. A call refused at the step keeps the records, the layout and the log's bytes; where its checkpoint copied frames, the main file's bytes moved, synced where the copy reached the log's end and not where it ended short; and the call is retried as it stands. |
| `36-what-a-refusal-leaves-unchanged.md` 4: "A refusal of `open` runs no SQL statement that writes.", and 12 to 13: "While a connection is open, the adapter opens no store file through the standard library, since closing such a descriptor drops the process's locks on that file." | The first holds for a refusal by the checks; a call refused at the step has run a checkpoint. The second holds for the files on which the engine holds a lock, the store file and the index; the step opens the log, on which the engine holds none, read-only, syncs it and closes it. |
| `190-the-store-s-form-level-is-raised-at-open.md` 81 to 83: "a later open that recovers that frame finds the store settled, writes nothing and admits writers, and a power loss can then cut the log at that frame and drop the commits behind it. No procedure of this adapter proves those bytes durable." | A later open that recovers that frame copies it into the file behind a sync, empties the log and syncs it before it returns a handle, within the limits of this entry. The host's duty of the sentences behind it stands: after an I/O error of a commit the storage is in doubt, and a frame that the page cache dropped is copied unchecked. |
| The same entry, 52 to 54: "so where the log already holds frames at the engine's threshold, the raise's `COMMIT` can also copy earlier pages into `store.db` and sync it before `open` returns" | Beside a log that holds bytes at the call's first read, the call's step copies every frame, the raise's own among them, before it returns. Beside an empty log the raise's one frame stays in the log, as that entry's figure of 4,152 bytes has it. |
| The same entry, 70 to 71: "An `open` of a store at both the binary's layout and its form level starts no `BEGIN IMMEDIATE`"; 73 to 74: "Where that policy gives up under a peer's held write lock, the call fails with that step text and the class `Busy` and writes nothing."; 127 to 128, that such a `from_connection` "takes no write lock" | The first stands, and the third holds beside an absent or empty log; beside a log that holds bytes the step takes the checkpoint lock and the write lock. The second speaks of the migration; the step's busy answer has its own step text and can have copied frames. |
| `36-four-rules-from-the-second-delta-round-on-the-store-file.md` 42 to 47: a store whose log or index is read-only "opens ... and the engine refuses the handle's first write", and "`open` runs no probe write for the rest"; `190-the-store-s-form-level-is-raised-at-open.md` 74 to 76 has the same of a settled store | Beside a log that holds bytes the step's checkpoint is the call's first write, on a store that a caller may have opened only to read, and such a store fails the call at the step. |
| `160-the-record-store-syncs-its-directory-at-open-and-quarantines.md` 43 to 47: "A connection that came to `from_connection` with its close checkpoint held, or with a persistent log, keeps the log at the quarantined handle's drop", and the caller "opens it with `open` and drops that handle as the last connection, which folds the log into the main file and removes it" | It keeps the log's name, and every frame that a peer committed behind the adoption; the frames that stood at the adoption are in the file by then. In the caller's way out, the `open` now copies the log inside the call and its drop removes the emptied log. |

The specification's sentences read with the step: the constructor's sentence on what it sets and leaves, which
this entry supersedes for an adoption beside a log that holds bytes, as above; the two sentences of the
specification on the refusal's statements and on the descriptors of store files, read as the first two rows of the
table read their landed forms; the catalog's B3.3, to which the step is an exception; and the limit of decision
6, "a later recovery of the file may apply it", behind which the open that admits such a transaction now makes it
durable first.

## What stays

1. **The file ahead of the log.** A power loss, or a kill inside the step followed by a reboot of the host,
   between the checkpoint's first write to the file and the sync of the emptied log, beside a log some of whose
   frames an earlier failed sync left unwritten, so that the engine's sync of the log ahead of the copy passes
   without writing them, can leave the lost rows gone again or, where the lost commit grew the file, the whole
   store unreadable until a restore. The deployment keeps no copy of a store. The call that runs the step has
   returned no handle by then, and a later call that finds the emptied entry syncs it before it returns one. Where
   the step ends in one call, that window is the inside of the call. A step that is busy behind its copy leaves
   that state standing until a later call empties the log or a writer starts the log again, and a store that is
   not opened again leaves it so. The landed build has this exposure from the engine's own checkpoint of a
   recovered log until the log next starts again, and has none while that log stays below the automatic checkpoint
   threshold and its connections stay open; beside such a log the step is worse than the landed build, since it
   brings the copy forward to the open. A frame that the page cache dropped behind the failed sync is copied
   unchecked, since the step checks no frame: the engine checks a frame's checksum when it rebuilds the index and
   not again when it copies the frame. The damage need not grow the file: a power loss in that window leaves each
   page that the surviving older frames name at its older version beside the file's newer pages, so rows can be
   gone again, a partial index can disagree with the record table and answer indexed reads wrongly with no error,
   or the tree can read as malformed. `open`'s checks compare no index with the table, so they admit such a store,
   and the next call's step copies those frames over the file and empties the log, which makes the state
   permanent; with no copy of the store there is nothing to restore it from.
2. **An index rebuilt while a handle is open**, by a peer killed inside its write of the index's header, can make
   frames visible behind a step that the handle's call has already made.
3. **A peer's checkpoint.** Where a peer's checkpoint had copied every frame, or had emptied the log between the
   gate and the step, the step copies nothing and the rows rest on that peer's sync of the file, and so on every
   connection that checkpoints the file running at a sync level above OFF, at which the engine syncs the file
   before it records the copied count.
4. **Other connections.** A handle of an older build and another program run no step. A connection handed to
   `from_connection` has answered its caller's own reads before the adoption, and a checkpoint that the caller ran
   through it copied at the caller's sync level.
5. **The evidence.** The cases observe that the step calls its syncs, on which file and at which point. No case
   observes what a sync makes durable, a page that the kernel marked clean or a power loss; a device that fails a
   sync under the real engine would, and the crate has none. The engine's syncs inside the checkpoint, of the log
   ahead of the copy and of the file behind it, run outside the recorded function, and no case observes them: that
   they run rests on the engine's source at `synchronous=FULL`, which the checks set and read back before the step,
   and on a system-call trace of this build outside the repository, which read `fdatasync` of the log, of the
   directory and of the file, then the step's `fsync` of the log and of the directory. The power-loss image copies
   the store file as the page cache serves it, beside the log cut to a saved length: it shows the copy and that no
   older frame shadows the file, and nothing of what reached the disk. The kill case covers a process crash behind
   a commit that was synced, with the image as the stand-in for a failed sync; no case kills a call inside its own
   step, and the unit cases build the states such a kill leaves through peers: frames copied with the log kept
   (the busy case) and an emptied entry that stood (the gate case).
6. **A premise.** The step syncs the log through a descriptor opened read-only. That such a sync makes the
   truncation durable on Linux rests on the system's contract for `fsync`, which flushes the file's data and its
   metadata and asks for no write access (https://man7.org/linux/man-pages/man2/fsync.2.html). This sync is the
   barrier for the truncation alone: the verdict on the copied pages is the engine's sync of the file through the
   descriptor that wrote them, which returns before the engine truncates the log. That the size change survives a
   power loss once the sync returns, and that the file stays durable ahead of the truncation, rest further on the
   file system's crash contract and on a device that honors its cache flush: the claims are for a local journaling
   file system that honors file and directory syncs, as the landed entries state; the cases ran on XFS, Linux 6.18,
   aarch64.
7. **The open by name.** The step reads the log's entry and then opens the log by its name, in two acts, and an
   entry replaced between them reaches the open. The landed precondition rules that out: processes of this binary
   alone create or replace entries in the store's directory. The blob store's open of its log by name is the same
   limit, and the two are settled together.
8. **A failed sync of the log.** The call answers `Failed` at `sync the store's log` and returns no handle. A later
   call finds an entry of 0 bytes and syncs it again before it returns, or, where the refusal's cleanup removed the
   emptied log, finds none and syncs the store directory; that this sync then tells the truth rests on the file
   system and on no act of the adapter. Where the cleanup removed the log and the later call's directory sync
   fails, that call returns a quarantined handle that answers reads, as the landed quarantine has it. The unit case
   of the log's sync reads that the refusal's cleanup removed the emptied log where the refused connection was the
   store's last.

## Wrong builds that no case can tell from this one

Five changes of the step turn no case red. The log's descriptor opened behind the checkpoint: the two orders
differ only where the entry at the log's name is replaced between the checkpoint and the open, which limit 7 rules
out; a failed open of the log then also answers behind the copy in place of ahead of it, with the same step text.
The statement run again on every busy answer, and the busy timeout read once ahead of the loop: each differs from
this build in how long a busy call takes and in nothing a case can read without a wall-clock bound, which the
cases hold none of. The sync level lowered to OFF for the step and set back behind it: the engine then copies and
truncates with no sync of the log or of the file, which the recorded function does not see (limit 5); the diff
shows that the step runs no statement that sets a setting. In `enter`, the gate's second read placed behind the
store directory's handle and ahead of the first read: no seam reaches that interval without a production change,
and the diff shows the read behind `synchronous`; in `adopt` the gate case's peer acts at the first
`synchronous` pragma and tells the two apart.
