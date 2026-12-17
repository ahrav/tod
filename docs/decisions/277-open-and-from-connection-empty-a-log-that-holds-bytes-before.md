# Open and from_connection empty a log that holds bytes before they return a handle
Area: SQLite record store

This entry changes `36-a-refused-store-keeps-its-files-as-they-were.md` and its successor
`36-a-refusal-closes-without-the-checkpoint-from-the-first-check.md` for a call that its new step refuses, and
completes the order that `37-the-admission-order-as-the-merged-code-runs-it.md` gives in its lines 9 to 20: the
step stands behind the last check of that order and ahead of the handle's return. The landed entries keep their
bytes; the table below quotes the landed sentences that this entry narrows most directly and says how each reads
now. The cleanup of a refused store's empty log, whose current form
`36-a-refusal-before-full-reads-back-keeps-the-close-checkpoint.md` states, gains the three exceptions that the
section on the step's other failures names.

`SqliteStore::open` and `SqliteStore::from_connection` could answer a read, and acknowledge a commit, on rows
that no completed sync covers. After a failed sync of the log inside `COMMIT`, or after any writer that died
without a clean close, the next first connection rebuilds the log's index from the log, and the rows of the last
commits are visible again. The landed calls admitted them: the new handle answered a `get` of such a row as
stored, which the kernel accepts without a write, and its own commits landed behind those frames in the log,
where their sync passed and wrote the new pages alone. A power loss then cut the log at the frame that never
reached the disk, and every commit behind it was gone. A model that fails one sync call at a time, the program
`tod-syncfault` of the branch `tod/tod-1/outside/explore-store-sync-faults/bet-1` at commit `f7457c1`, read an
acknowledged write absent at 6 of the record store's 25 sync calls with one failed call and a kill (its rows
`--store records --data drop --names journal`), and read none on the same rows with a build of this entry's step
applied to that commit's tree; no run of the model read this branch's head. The model's fault index ranges over
the sync calls of its first workload, and its second workload, the recovery open that runs the step, ran with no
fault injected, so no row failed one of the step's own syncs; the unit cases of limit 8 cover that failure.

## The rule

Both private bodies, `enter` and `adopt`, run the same step, in two parts: a gate and the step behind the checks.

The gate reads the log's entry twice. Ahead of the connection's first read of the store file (the statement that
sets `synchronous`), the call reads whether an entry stands at the log's name: `enter` reads it ahead of the
store directory's handle, and `adopt` ahead of the admission. A metadata error other than an absent entry counts
as an entry. Right behind the first read and ahead of the validation, the call reads the log's entry by its name
with no link followed, and judges this second reading:

- No entry ends the step: the call prepares no statement, takes no lock of the engine and syncs no log.
- An entry that is no regular file, that has a second hard link, or that shares its device and inode with the
  store file or the index, is refused with `NotRegularFile`, as `open`'s checks
  by name refuse a linked engine file. `from_connection` read no engine file's kind or link count
  before; this is its one such read, and it keeps the standard library's open of the log, and the engine's
  truncation, off the store file and the index. A failed read answers `Failed` at `read a store file's metadata`,
  the step text of `open`'s checks by name.
- An entry of 0 bytes where none stood ahead of the first read ends the step too: this call's first read, or a
  peer's, made it.
- An entry of 0 bytes that stood ahead of the first read is opened read-only, synced and closed, with no
  statement. A log of 0 bytes does not show that its truncation is durable. The loss that this sync closes needs
  three faults: an earlier failed sync that left frames of the log unwritten; a step killed between its
  truncation and its sync, or a caller's own truncating checkpoint with no sync behind it; and a power loss ahead
  of the log's next sync, behind which the old log stands again in front of a newer file.
- An entry that holds bytes owes the rest of the step.

Behind the checks, with every pending layout step and the raise of a lower form level committed, and ahead of
the handle's making, the call reads the log's entry by its name again and judges its kind, its links and its
file as the gate does. Where none stands by then, the step ends.
Where it holds 0 bytes (a peer's complete checkpoint emptied the log meanwhile), the call syncs the entry as the
gate does and ends the step. Else it opens the log by its name, read-only, through the standard library; runs one
truncating checkpoint on the connection, the statement `PRAGMA main.wal_checkpoint(TRUNCATE)`; syncs the log
through the descriptor it opened ahead of the checkpoint, whatever the checkpoint answered, which makes a
truncation durable; closes that descriptor; and goes on to the handle only where the sync passed and the answer's
one row reads 0, 0 and 0, no busy lock and a log of no frames. Where the sync fails, the call answers at
`sync the store's log`, whatever the checkpoint answered; where the sync passes and the checkpoint failed, the
call answers the checkpoint's error. The
log's syncs run through the function that `enter` and `adopt` take for the directory's sync, so a unit case
observes each of them. The store directory's sync, as landed, follows the step. The step sets no setting of the
connection, and `create` runs no step: its layout's commit is synced by the engine.

The engine gives the answer 0, 0 and 0 to this statement only where the log holds no frame left to copy and the
log is truncated to no bytes. Where frames were left to copy, this statement synced the log, copied them and
synced the file through the connection's own descriptor before the engine stored the copied count. The engine
does not sync the log it truncated, so the step does. Every row visible at the call's first read then stands in
the file behind a sync, with no older log in front of it, within the limits below; that statement holds for one
process on a store, and limit 9 states what a second process can leave. A row committed later stands
in the log behind its commit's sync, as before.

The call cannot tell a recovered log from a live peer's, so a live peer's log that holds bytes is emptied too,
and the peer's next commit starts its log again: it writes and syncs a new log header, and its commits extend
the log from 0 bytes.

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
kernel accepts a stored record on a read alone. The order is the one that the blob store's ticket (#263) gives
its step: the connection's first read, the log's open, the checkpoint, the sync, the close.

Why the file's sync alone is not enough. A checkpoint with no truncation leaves the log's older valid prefix on
the disk, and after a power loss the engine reads a page from that prefix ahead of the file's newer page: rows
gone again, or a file the engine refuses as malformed. A build that accepted a full checkpoint where it copied
every frame left the power-loss image of the unit case of `open` (the store file as it stands beside the log cut
to a length saved behind record A, with no index) holding record A and not record B. The disk holds the same
state while a truncation is not yet durable, which is why the step syncs the emptied log, and an empty entry that
stood, before the call returns.

## A busy step

The step is busy where the engine cannot take a lock the checkpoint needs, by one of four causes:

- A peer inside a write transaction holds the write lock, and a peer inside a read of the log holds back the log's
  restart. For both the engine calls the connection's busy handler, so the statement waits as long as the
  connection's busy timeout allows (5 seconds on a connection that `open` made, the caller's on an adopted one)
  and then answers busy 1 with the log's frame counts.
- A peer inside a read of the file alone, begun while the log was empty or fully copied, holds the read lock that
  the copy needs. The engine calls the busy handler for it and then answers busy 1 with the log's frame counts,
  having copied no frame.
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
wait of the blob store's ticket (#263); adapters share no code, so the loop is this crate's own.

A step that is still busy answers `OpenError::Failed` at the step string `empty the store's log`, with the class
`Busy` and the code 5; an engine error of the statement whose class is busy is the same answer with the engine's
code. The call returns no handle. The store stays usable: every other handle goes on, nothing is quarantined, and
the next `open` or `from_connection` finds the log's bytes and runs the step again, except where the opening
checkpoint's write ended short (limit 10). A busy step has acknowledged nothing.

A busy step can have written the file. It leaves one of three states: nothing copied, where the checkpoint lock
was busy or a reader of the file alone held the read lock that the copy needs; every frame copied and the file synced, with the log kept, beside an idle writer or a reader at the
log's end; or a prefix copied with the file not synced, behind a reader's mark or a writer's commit during the
pass. No later checkpoint makes that prefix good: the engine marks the frames of the prefix as copied, and a later
checkpoint skips frames that are marked copied, so a later sync of the file does not write again a page whose
writeback failed. That state is a limit of this ticket (limit 3). Issue 291 closes it with a function that copies
every frame of the log or none; its body records the measure on a build with this ticket alone, 576 of 700
acknowledged commits absent in 2 of 32 fault runs of an opener.
In both legs of the unit case of the busy step, beside a writer and beside a reader, the log keeps its bytes and
the file's bytes change: the engine copied the frame before it answered. The first limit below says what such a
state means under a power loss.

## Every other failure of the step

Every other failure refuses the call: an engine error of
the statement that is not busy (an interrupt, an error of the checkpoint's own writes or syncs, a statement that
an authorizer denies), at `empty the store's log` with the error's class and code, or `Damaged` where the engine
reads the file as damaged; an answer that is not busy and does not read 0, 0 and 0, at the same step with the
class `Other` and the code 0; a failed read of the log's entry behind the checks, at the same step; an entry that
the step's own read judges as the gate does, `NotRegularFile`; and a failed
open or sync of the log, the empty entry's among them, at the step string `sync the store's log`. Where the
checkpoint and the sync of the log both fail, the sync's error answers. The step's own effects follow its phase.
The gate runs ahead of the validation, so a refusal there follows no layout step and no statement that writes. A
refusal behind the checks follows them, so a migration or raise that the call committed stands; ahead of the
checkpoint statement it copies no frame and changes no byte itself. The checkpoint can write the main file before
any error it answers: a busy pass, an error of its own writes, of a full disk or of its syncs, and an interrupt
during the copy can leave a prefix written with the file not synced, and a short write at the file's end can
leave part of a page, which the next call refuses as `Damaged` until the store is repaired with the engine's
tools, as `open`'s rule on a cut page has it. An interrupt that the engine reports behind the truncation leaves
the frames copied and the log emptied, and the step's sync of the log runs ahead of the refusal, which a unit case
reads. A busy answer, and a refusal at `sync the store's log`, are retried as they stand, apart from a store whose
last page a short write cut (limit 10); an error of the
checkpoint's own writes or syncs puts the storage in doubt. A refused call
closes its connection as every refusal does, with the close checkpoint held, so the log keeps what it holds.
Behind a refusal at `sync the store's log` the landed cleanup of a refusal beside an empty log does not run, so
the emptied entry keeps its name and a later call finds an entry of 0 bytes that stood and syncs it before it
returns a handle; behind every other refusal that cleanup runs, it leaves an empty log that has a second link
where it stands, and it removes an empty log only behind a passed sync of it through the function that `enter`
and `adopt` take for their syncs, and leaves the entry where that sync fails. A later `from_connection` refused
behind its `synchronous` readback and ahead of its gate, as the store's last connection, runs that cleanup too,
which syncs a kept entry of 0 bytes and then removes it, or keeps it where the sync fails, with the refusal the
call had. Where the cleanup removed the log, its truncation was durable before its name went, and the next call
finds no log and syncs the store directory before it returns a handle, which makes the removal durable.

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
system's lock lines of the process's descriptors (`/proc/self/fdinfo`) inside a raw write, at the step's sync of
the emptied log with the step's descriptor open, and behind the step, and fails on an engine that holds a lock
on a descriptor of the log at one of those three reads. Where the descriptor table cannot be read, the case fails
unless the variable `TOD_NO_PROC_LOCKS` is set, and with it set the case judges the log's length alone and no
lock; the ground rests on a run with the variable unset. That read of a variable is the one exception, for this
unit case alone, to the sentence of `36-one-host-and-the-compiled-in-engine-alone-on-a-live-store.md` (20) that
"no code of `src/` reads an environment variable at run time"; the production code of `src/` reads none.
Line numbers move with a version, so this entry names the grounds and no lines.

## What changes for a caller

- An `open` or `from_connection` beside a log that holds bytes takes the engine's checkpoint lock and write lock
  once and waits for readers of the log and, where frames are left to copy, for a reader of the file alone that
  holds the read lock that the copy needs. Where the step stays busy, the call answers `Failed` with the class `Busy`
  and returns no handle; the landed call returned a handle with no lock taken.
- While the step's statement holds the write lock, a peer's commit waits for it through the engine's sync of the
  log, the copy, the sync of the file and the wait for readers; the wait for readers stands also where no frame is
  left to copy. A peer whose own busy timeout passes in that span answers `Unavailable` for that commit.
- Under the write lock that call pays the copy of the log's frames that the file lacks, and it makes five sync
  calls where the landed call makes one: the engine's sync of the log, its one unchecked sync of the directory
  behind the first sync of a log that the connection opened with the create flag, its sync of the file, the step's
  sync of the emptied log, and the landed sync of the store's directory. Five is the count that a system-call trace
  read beside a log of one commit whose frames were left to copy, on a connection that had not yet synced its log;
  the engine's syncs of the log, of the directory and of the file run only where frames are left to copy, and
  beside a log whose every frame a peer had copied the call makes the step's sync of the log and the directory's
  sync alone. Beside an entry of 0 bytes that stood before the call, a call makes one sync of that entry more than
  the landed call; beside an absent log it makes four metadata reads more (the gate's two reads of the log's entry,
  and two that judge the log's file against the store file and the index), and beside a log that holds bytes seven
  (three more in the step: its read of the entry and the same two judgments).
- A step that empties a live peer's log rewrites the index's header and cuts the log, so every peer connection
  drops its page cache at its next transaction, as one commit of another connection makes it do. The next write of
  frames on the store, by whichever connection, writes a new log header and syncs it at a sync level above OFF:
  one sync more than where the landed writer would have appended to the old log. Beside a log whose every frame
  was copied and that no reader uses, the landed writer restarts the log and pays the same sync.
- This is an exception to the specification's catalog entry B3.3, "Opening does work that does not grow with
  history": beside a log that holds bytes, an open's work grows with the log's length. The engine's automatic
  checkpoint keeps that length near 1,000 frames, or the largest transaction. A log grows past it on two roads,
  which two landed entries name for the log that the first open after a killed writer reads
  (`36-create-apart-from-open-the-check-order-one-reason-for-a-dama.md` 61 to 64;
  `37-the-record-store-s-adapter-after-its-first-review.md` 13 to 17): a reader whose snapshot holds the log's
  restart back while writers commit, and an adopted connection whose caller turned the automatic checkpoint off.
  An open now copies the frames of that log that the file lacks under the write lock as well as reading it. The
  write lock also covers the engine's walk of the log's index to order the frames left to copy, which runs also
  where a reader limits the copy to a short prefix; the busy timeout bounds the waits for locks and none of that
  work.
- For an adoption beside a log that holds bytes this entry supersedes one sentence of the specification: "the
  constructor refuses a connection inside a transaction, sets no checkpoint pragma and leaves the caller's hooks,
  limits and cache size as it received them". The constructor now runs one checkpoint, which empties the caller's
  log whatever the caller's setting for the checkpoint on close. The step sets none of the five settings that the
  unit case of the adoption reads back: `wal_autocheckpoint`, the close checkpoint, the busy timeout, the cache size
  and the page limit read behind it as the caller set them, and the same case reads that the call sets the sync
  level to FULL alone, ahead of the checkpoint. A caller's authorizer sees one checkpoint pragma for each
  run of the statement and, behind each answer of a peer's checkpoint, one read of `busy_timeout`, which the unit
  cases of the busy step and of a peer's checkpoint read in order; a denial of the
  pragma refuses the adoption, which a unit case shows, and a denial of the read refuses it by the same path. A
  progress handler's interrupt ahead of the checkpoint's copy refuses the adoption with no frame copied, and one
  behind the truncation refuses it behind the step's sync of the emptied log, which a unit case shows. The
  ticket's probe of a build outside the repository read the rest: the commit, rollback, update and log hooks are
  not called, and the copy is bounded by the log's page count whatever the connection's page limit.
- A handle that `from_connection` or `open` returns quarantined, behind a failed open or sync of the store's
  directory, has emptied the log by then where the gate found bytes in it, which a unit case reads through both
  bodies; the log's name stands, as `160-the-record-store-syncs-its-directory-at-open-and-quarantines.md` has it,
  with no frame of before the adoption. Beside an absent or empty log the call runs no step, and a frame that its
  migration or raise committed stays in the log.
- A settled store whose log or index the engine opened read-only opens and refuses the handle's first write.
  Beside a log that holds bytes the step's checkpoint is now the first write of a call on a settled store; by the
  engine's source it answers read-only there, which the call returns as `Failed` at `empty the store's log`. No
  case runs it. Where a layout step or the raise is pending, the migration's write comes first and fails at `run
  the pending layout steps`, as `190-the-store-s-form-level-is-raised-at-open.md` has it.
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
| `36-a-refused-store-keeps-its-files-as-they-were.md` 12 to 13: "A refused handle or connection then closes without the checkpoint, so the main file keeps its bytes and the log keeps every frame it held.", and its successor `36-a-refusal-closes-without-the-checkpoint-from-the-first-check.md` 16 to 17: "A refused handle or connection now closes without the checkpoint, so the main file keeps its bytes and the log keeps every frame it holds, a peer's frames committed during the checks among them" | Both hold for a refusal by the checks, with the landed caveat on the cache spill of a refused pending step. A call refused at the gate has run no check behind its first read, no layout step and no statement that writes. A call refused behind the checks has passed them, so a migration or raise that it committed stands; ahead of the checkpoint statement it copies no frame. At `empty the store's log` the checkpoint can have written the main file before it answered, as the section on the step's other failures states: a busy pass or an error of its own writes or syncs can leave a prefix written with the file not synced, and an interrupt behind the truncation leaves the log emptied and synced. `sync the store's log` names a failed open of the log, a failed sync of an entry that stood empty and a failed sync behind a complete checkpoint; behind a complete checkpoint the records and the layout stand in the main file and the log is emptied, with its name kept. A busy answer and a refusal at `sync the store's log` are retried as they stand; an error is no evidence that the storage is sound. |
| `36-what-a-refusal-leaves-unchanged.md` 4: "A refusal of `open` runs no SQL statement that writes.", and 12 to 13: "While a connection is open, the adapter opens no store file through the standard library, since closing such a descriptor drops the process's locks on that file." | The first holds for a refusal by the checks; a call refused at the step has run a checkpoint. The second holds for the files on which the engine holds a lock, the store file and the index; the step opens the log, on which the engine holds none, read-only, syncs it and closes it. |
| `190-the-store-s-form-level-is-raised-at-open.md` 81 to 83: "a later open that recovers that frame finds the store settled, writes nothing and admits writers, and a power loss can then cut the log at that frame and drop the commits behind it. No procedure of this adapter proves those bytes durable." | A later open that recovers that frame copies it into the file behind a sync, empties the log and syncs it before it returns a handle, within the limits of this entry. The copy makes no frame that such an error left in doubt durable enough to resume on. The host's duty of the sentences behind it stands whole: after a `Failed` at "run the pending layout steps" of class I/O or of class full, the host keeps every writer and every opener off that store file, in every process and across a restart, keeps its files as they are, removes no log by hand, and takes the store back from the copy at level 1 that the upgrade took, on sound storage; a frame that the page cache dropped is copied unchecked. |
| The same entry, 52 to 54: "so where the log already holds frames at the engine's threshold, the raise's `COMMIT` can also copy earlier pages into `store.db` and sync it before `open` returns" | Beside a log that holds bytes at the call's first read, the call's step copies every frame that the file lacks, the raise's own among them, before it returns. Beside an empty log the raise's one frame stays in the log, as that entry's figure of 4,152 bytes has it. |
| The same entry, 70 to 71: "An `open` of a store at both the binary's layout and its form level starts no `BEGIN IMMEDIATE`"; 73 to 74: "Where that policy gives up under a peer's held write lock, the call fails with that step text and the class `Busy` and writes nothing."; 127 to 128, that such a `from_connection` "takes no write lock" | The first stands, and the third holds beside an absent or empty log; beside a log that holds bytes the step takes the checkpoint lock and the write lock. The second speaks of the migration; the step's busy answer has its own step text and can have copied frames. |
| `36-four-rules-from-the-second-delta-round-on-the-store-file.md` 42 to 47: a store whose log or index is read-only "opens ... and the engine refuses the handle's first write", and "`open` runs no probe write for the rest"; `190-the-store-s-form-level-is-raised-at-open.md` 74 to 76 has the same of a settled store | On a settled store beside a log that holds bytes the step's checkpoint is the call's first write, on a store that a caller may have opened only to read, and such a store fails the call at `empty the store's log`. Where a layout step or the raise is pending, the migration's write comes first and fails at `run the pending layout steps`, as that entry has it. |
| `160-the-record-store-syncs-its-directory-at-open-and-quarantines.md` 43 to 47: "A connection that came to `from_connection` with its close checkpoint held, or with a persistent log, keeps the log at the quarantined handle's drop", and the caller "opens it with `open` and drops that handle as the last connection, which folds the log into the main file and removes it" | Where the gate found bytes in the log, the frames that stood at the adoption are in the file by the quarantined handle's return. At the handle's drop a held close checkpoint keeps the log's name and the frames that the log holds at that drop; a later call's step, or a peer's checkpoint and restart, can have copied a peer's frames into the file and cut the log before then, and their rows stand in the file; a persistent log keeps its name, and its contents can be copied and cut at the last close. Beside an absent or empty log the call runs no step, and a frame that its migration or raise committed stays in the log. The caller's way out stands as landed, with no log removed by hand and `open` again until the log's name is absent; the `open` now copies the log inside the call and its drop removes the emptied log. |
| `36-from-connection-judges-the-file-before-its-first-read.md` 40 to 42: "a rollback-mode file beside a non-empty log opens in write-ahead-log mode, and the next open after a close removed the log refuses it as `JournalMode`" | The first open beside such a log still opens, and its step empties the log. Where the log held no valid frame of page 1 in write-ahead-log form, the main file's header still selects rollback mode behind the step, and the engine reads a log of 0 bytes as no log, so the next `open` or `from_connection` on a fresh connection refuses the store as `JournalMode` while the first handle lives, ahead of any close; a test in `tests/store_file.rs` pins that answer through both constructors beside a log with no valid frame. Where the copied frames give page 1 a write-ahead-log header, the next call opens the store in that mode. |
| `37-the-admission-order-as-the-merged-code-runs-it.md` 20: "The rustdoc of `from_connection` gives the same order." | The rustdoc gives the order up to the last check; this entry holds the gate's two reads and the step behind that order. |

The specification's sentences read with the step: the constructor's sentence on what it sets and leaves, which
this entry supersedes for an adoption beside a log that holds bytes, as above; the two sentences of the
specification on the refusal's statements and on the descriptors of store files, read as the first two rows of the
table read their landed forms; the catalog's B3.3, to which the step is an exception; and the limit of decision
6, "a later recovery of the file may apply it", behind which the open that admits such a transaction now makes it
durable first. The same limit stands in `37-a-failed-writer-is-quarantined.md` 25 to 26, which this entry reads the
same way.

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
   before it records the copied count. A busy pass of the step, or a peer's checkpoint that ends short behind a
   reader's mark or a writer's commit, can leave a prefix copied with the file not synced. The engine marks those
   frames as copied and no later checkpoint copies them again, so a page whose writeback failed stays lost behind a
   later sync of the file, and the step's truncation then drops the log's copy of it. Issue 291 closes that state
   with a function that copies every frame of the log or none; its body records 576 of 700 acknowledged commits
   absent in 2 of 32 fault runs of an opener on a build with this ticket alone.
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
   limit, and the two are settled together. A file mount at the log's name that shows a file other than this store's
   file or index passes the entry's checks: `shared` compares the entry's device and inode with the store file's and
   the index's and reads its link count, and the mounted file has the directory's device, one link and a regular
   type. The step then empties that file at the open, where the base's first commit writes over it. The landed
   precondition of one host and the compiled-in engine alone on a live store
   (`docs/decisions/36-one-host-and-the-compiled-in-engine-alone-on-a-live-store.md`) rules the mount out, and the
   check of a mount is a condition of the first deployment.
8. **A failed sync of the log.** The call answers `Failed` at `sync the store's log` and returns no handle, and the
   refusal's cleanup leaves the emptied entry where it stands. A later call finds an entry of 0 bytes that stood and
   syncs it again before it returns, or refuses again at the same step where that sync fails; that this sync then
   tells the truth rests on the file system and on no act of the adapter. Where the checkpoint and the sync both
   fail, the sync's error answers and the entry keeps its name. A later `from_connection` refused behind its
   `synchronous` readback and ahead of its gate, as the store's last connection, runs the refusal's cleanup, which
   syncs a kept entry and then removes it, or keeps it with the call's refusal where that sync fails; the next call
   then finds the kept entry and syncs it, or finds no log and syncs the store directory, before it returns a
   handle. The unit case of the
   log's sync reads both refusals through both bodies, the kept entry of 0 bytes, and the later call that syncs it
   ahead of the directory and reads the copied record; the late-interrupt case reads the same with a failing sync.
9. **More than one process.** What the step makes durable holds for one process on a store. A writer that is
   killed inside the engine's restart of the log beside a live peer in another process leaves a count of copied
   frames that the peer trusts, and commits acknowledged behind that count can be absent; an outside measurement
   of the campaign read 507 of 2,448 acknowledged writes absent in each of two runs. The step trusts that count as
   every connection of the engine does. The first deployment keeps the condition of one process a store, and
   issue 295 writes the entry on that window for the three stores.
10. **A short write at the open.** A write that ends short while the opening checkpoint extends the file, under a
   file-size limit or on a full device, can leave part of a last page. `check_length` then answers `Damaged` for
   every later `open` and `from_connection`, although the log still holds the whole page, so a failed or busy step
   of that kind leaves no store that the next call opens; it is repaired with the engine's tools, as `open`'s rule
   on a cut page has it. The base's close checkpoint and automatic checkpoint run the same engine write under the
   same limit.
11. **A log longer than the store's frames allow.** A sparse log whose length passes 2^32 frames wraps the engine's
   frame count at its recovery: the landed build then loses the log's committed frames at its close, and this
   ticket's step loses them at the open. No writer of this store makes such a log, since the frame bound stands
   below 2^28 frames (`docs/decisions/67-the-frame-bound-stands-at-the-engine-s-unix-index-limit.md`). A later
   ticket of the stores, on what the record store admits of a standing file, refuses a log longer than the frame
   bound allows ahead of the engine's first read.

## Wrong builds that no case can tell from this one

Five changes of the step turn no case red. The log's descriptor opened behind the checkpoint: the two orders
differ where the entry at the log's name is replaced between the checkpoint and the open, which limit 7 rules
out, and where the open itself fails, at a descriptor limit say, which no case builds: the open behind the
checkpoint then answers after the copy in place of ahead of it, with the same step text.
In `enter`, the gate's second read placed behind the store directory's handle and ahead of the first read: no seam
reaches that interval without a production change, and the diff shows the read behind `synchronous`; in `adopt`
the gate case's peer acts at the first `synchronous` pragma and tells the two apart. Three changes of the wait
differ from this build in how long a busy call waits under a nonzero timeout, and so in whether a call that a
peer keeps busy past that timeout is admitted or refused, which no case reads, since no case holds a wall-clock
bound: a wait that honors the bound at a zero timeout alone, the timeout read as seconds
in place of milliseconds, and the step's start taken again inside the loop. The diff shows that the loop reads the
timeout in milliseconds behind each answer of a peer's checkpoint and compares it with the one start of the step.
The statement run again on every busy answer, the busy timeout read once ahead of the loop, and the sync level
lowered for the step and set back behind it each turn a case red: the authorizer of the unit cases of the busy
step, of a peer's checkpoint and of the adoption reads the order of the checkpoint pragma, the reads of
`busy_timeout` and the settings of `synchronous`.
