# A handle runs every checkpoint itself, and each copies every frame or none
Area: SQLite record store

The record store could lose every acknowledged commit behind one failed sync that no call reported. Each
handle's connection ran the engine's automatic checkpoint inside `COMMIT` once the log held 1,000 frames. That
passive checkpoint ends before the log's end where a peer reads behind the log's end or writes while it copies:
it copies a prefix of the log into `store.db`, stores the prefix as copied in the index (the *mark*), and syncs
nothing. The pass that next reaches the log's end copies the frames above the mark and syncs the file. Where that
one sync fails, the automatic checkpoint reports nothing, every call answers `Ok`, and a later pass copies only
the frames above the mark behind a sync that passes; the log then starts again, and the pages of the first pass
stand in no log and on no disk. A model that fails one sync call at a time bore this out, and so did runs on XFS
over a failing device (issue #291). The loss shows at a power loss, or the kernel dropping the file's cached
pages: runs on XFS with the harness of the branch `tod/tod-1/outside/explore-store-sync-faults/bet-9` at `1d532fe3`
read, on the default
branch at `1b656ea3`, a record store that does not open in 4,370 of 48,476 power-loss images over both
stores, and on the live files with no power loss once the kernel dropped the file's cached pages. Where the early
pass copied into blocks the device already holds, one failed `fdatasync` of `store.db` left a store that opens,
passes the engine's quick check and integrity check, and answers older versions of 856 acknowledged rewrites of
525 records on XFS. The first-use step of
`277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md` could make such an early pass itself, at an
open beside a reader. The ground is decision 6 of the specification: a failed writer is quarantined, and "The
adapter never retries a commit or a sync". The rule is the intake spool's, landed as
`161-every-checkpoint-a-handle-runs-copies-every-frame-or-none.md`; adapters share no code, so the function is this
crate's own.

## The rule

**No automatic checkpoint on a connection the store makes.** `enter` and `make`, the private bodies of `open` and
`create`, set `wal_autocheckpoint` to 0 on their connection and read it back, right behind the statement that
sets `synchronous` and ahead of every statement that can write; the engine then removes its log hook from that
connection. A failed setting answers `Failed` at the step `turn the automatic checkpoint off`. The setting stands
ahead of the validation, so the commit of a pending layout step or of the raise of a lower form level starts no
automatic checkpoint either. `from_connection` sets no checkpoint pragma: an adopted connection keeps the setting
and the log hook that its caller gave it, as the specification has it (#19:109) and the landed case
`open_sets_the_busy_timeout_and_from_connection_keeps_it` holds. A caller that wants this rule on an adopted
connection sets `wal_autocheckpoint` to 0 before it hands the connection over.

**One function runs every checkpoint of a handle.** `store::checkpoint` takes the connection mutably, the
statement (`PRAGMA main.wal_checkpoint(FULL)` or `PRAGMA main.wal_checkpoint(TRUNCATE)`) and whether it is
patient. It reads the busy timeout with `PRAGMA busy_timeout`, installs a busy handler whose closure owns an
interrupt handle of the connection, runs the statement and reads its one row of three columns through the helper
`row`, which the reading behind a commit uses too. On every path behind the handler's installation it puts the
busy timeout back with the binding's call, which puts the engine's own handler back, or none at a timeout of 0,
and reads `PRAGMA busy_timeout` once more, a statement that clears a pending interrupt. The handler gives up at
its first call where the function is not patient; where it is patient it sleeps `PAUSE`, 1 millisecond, and lets
the engine try again until the busy timeout has passed since the function began. Before it gives up it interrupts
its own connection. Its body calls the clock, the pause and the interrupt alone, since the binding answers a
panic of the handler as a give-up with no interrupt.

The answers: one row whose first column is 0 is a *whole* pass, and the function returns the log's frame count
and the copied count; a row whose first column is not 0, and an engine error of the statement whose primary code
is busy or interrupt, are *held back*; every other engine error of the statement, and every error of either read
of the busy timeout, of the handler's installation and of the restore, is the function's error. A peer's running
checkpoint holds the checkpoint lock, for which the engine calls no busy handler and answers at once with the row
1, -1 and -1; the engine gives the same row where it held that lock and could not read the index's header beside a
writer or a peer's recovery, and in both it read no frame count, copied no frame and tried no sync (`sqlite3.c`
71299 to 71352). Where the function is patient and the answer is exactly that row, it waits `PAUSE` and runs the
statement again until the busy timeout has passed; where it is not patient that row is held back at once. This is
the spool's function with two additions and one change: it returns the two counts of a whole pass, its patient
form waits at a peer's checkpoint, and a failed installation of the handler is its error.

Why such a pass copies every frame or none, in SQLite 3.54.1. The engine calls the busy handler at the write
lock, at each reader's mark behind the log's end, and at read slot 0, which a reader that began at an empty or
wholly copied log holds. Once the handler has given up, the engine goes on as a passive checkpoint would, and
tests the interrupt ahead of each frame of the copy loop, so that pass writes no page and stores no mark; a pass
held at slot 0 enters no copy loop. A pass that meets no busy lock holds the write lock, reaches the log's end,
syncs the file, and only then stores the mark. A truncating pass that a reader at the log's end holds at the log's
restart has copied and synced every frame by then. So the mark moves only behind a sync of the file that covers
every frame up to it. That holds for a pass that the handler's own interrupt or a peer's lock ends. An interrupt
that a caller raises on an adopted connection reads as held back as well. Where the copy loop sees it, the mark
stands and the log keeps its frames, and pages copied ahead of it can stand in `store.db` with no sync of the
file; where it comes behind the loop's last test, the pass ends whole, and the statement can still report it, so a
held-back answer then follows a whole pass that may have emptied the log. The copy loop's interrupt test stands behind the log's sync and the engine's size hint for the
file (69231 to 69250): on an adopted connection with `mmap_size` above 0 and no chunk size, that hint can lengthen
`store.db` before the interrupt is seen; no page is written there and no mark moves. The connections of `open` and
`create` keep this build's `mmap_size` of 0.

**Behind a commit.** `commit` reads the log's length once, by the log's name with no link followed, behind the
landed answers for a quarantined handle and for an invalid transaction and ahead of the write transaction; a
connection with no path, an absent entry, or one whose metadata cannot be read counts as 0. The handle keeps the
store file's path as `open` or `create` made it, bytes that need not be UTF-8, and the connection's path for an
adopted connection (which `from_connection` admits only as text), since the binding answers no path for a name that
is not UTF-8; a unit case runs the pass and the bound under such a path. Behind a commit that
passed, where that length was at least `LONG`, 536,000 bytes, which 1,000 frames of the engine's smallest page
fill, the handle reads the frame count and the mark with `PRAGMA main.wal_checkpoint(NOOP)`, which copies nothing
and takes no checkpoint lock of its own; where the index's header needs recovery, the engine takes the write lock
and the checkpoint lock to rebuild the index, and the reading can then meet a writer or a checkpointer, and answer
the engine's busy row, which runs no pass. Where that reading is one row with first column 0, at least `threshold` frames
(1,000) and more frames than the mark, the handle runs the function with the full statement, not patient. A
reading whose first column is not 0 runs no pass, and neither does a busy error of the reading. Whole or held
back, the commit answers `Ok`; a held-back pass runs again behind the next commit whose reading shows the same. A
commit that a guard refuses, one that fails, and the one that carries the log past the length run no reading.

**A failed pass is the answer of the commit that ran it.** An engine error of the reading that is not busy, or of
the pass, quarantines the handle with a fault at `Phase::Checkpoint`, displayed as `checkpoint`, with the
error's class and the engine's extended code, and the commit answers `CommitError::Unavailable`. A failed sync of
`store.db` inside the pass is such an error: the engine returns it ahead of the mark's store, so the mark stands
where it stood and the log keeps every frame. The commit itself stands: its frames are in the log behind the
commit's own sync, every handle reads its records, and a later `open` reads them. That is inside the port's
sentence for `Unavailable`, a commit "that may have applied, so the outcome can be unknown. A later read shows
the current state" (`crates/tod-core/src/ports/record_store.rs`). From then on the landed rule for a quarantined
handle holds: every later commit answers `Unavailable` with no engine statement, the reads and `now` still answer,
and `fault()` names the phase. No variant is added to the port's `CommitError`: answering `Ok` and quarantining
for the next commit would hide the failure from the call that met it.

A handle quarantined at `checkpoint` closes its connection with no checkpoint: the quarantine sets the engine's
setting that `open` holds during its checks (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE`), so its close, as the file's
last, runs no pass from the same cached pages through the descriptor that reported the error, and the log stays.
The next `open` finds a log that holds bytes, and its step empties it. The rule holds for this phase alone. A
handle quarantined at another phase closes as before, one at `commit` by a failed sync of the log among them,
whose frames are not in the index. The caller's way out of a quarantine at `directory sync` rests on the close
that folds the log and removes it; a build that held the close checkpoint at every quarantine turned two landed
cases red (issue #291), the case of a failed directory sync in five legs and the acceptance case
`step_commits_with_resume_state`.

**The bound.** Where the length that `commit` read ahead of its write is at least `bound` bytes, 268,435,456
(256 MiB), the handle first runs the function with the truncating statement, patient. Whole: the log is empty and
the commit goes on. Held back: the commit answers `Unavailable` with no fault and none of its records written, and
the handle stays usable, as behind a busy `BEGIN IMMEDIATE`; the next commit tries again. Beside a reader behind the
log's end the held-back pass has copied no frame; beside a reader at the log's end it has copied every frame and
synced the file before the log's restart held it back. The pass holds the write lock and the checkpoint lock
through its wait, so other handles' commits wait behind it under their own busy timeout. An engine error: the
quarantine above, with none of the commit's records written. So a commit starts its write only where the length it read ahead of its write, before its write lock, was shorter than the bound, or behind a whole truncating pass that the read at the bound ran; neither the read nor the pass reserves room or holds the write lock for the write, a length that cannot be read counts as 0, and the log's
file holds at most the bound and one transaction's frames for each handle that writes by this rule and reads the
length, ahead of its own write. The figure is four times the largest transaction the port admits, 64 puts of
1 MiB, so one transaction always fits behind a whole pass; bytes of the file are what the disk holds, and they
need no read of the page size. The truncation at the bound is not synced by the handle: the engine syncs the log
ahead of the copy and the file ahead of the truncation, so where every sync of the log passed, a log that a power
loss puts back is the whole old log beside a file that holds every frame of it. Behind an earlier failed sync of
the log, the log that a power loss puts back can be an older prefix beside newer pages of the file, which is the
`277` entry's first limit, until a commit that writes a frame syncs a new log's header ahead of that frame, which
carries the truncation; a commit that a guard or a busy start refuses, or one that writes no frame, syncs none.
`threshold` and `bound` are two fields of the handle's inner state, set to
the two figures by every constructor, which the crate's unit tests lower on a live handle, as the spool keeps its
threshold; no public item reads or sets them.

**The first-use step runs through the function.** In the step's function, the truncating statement and the loop
around it are replaced by one call of `store::checkpoint` with the truncating statement, patient (`truncate`).
Whole with the counts 0 and 0: the step goes on, with the sync of the emptied log. Whole with other counts: the
step's answer for an answer that is not busy and does not read 0, 0 and 0. Held back: the step's busy answer,
`Failed` at `empty the store's log` with the class `Busy` and the code 5, the store usable and the step still
owed. An error: the step's answer for an engine error of the statement. A failed sync of the log outranks the
pass's answer, so that refusal keeps the emptied entry for the next call's sync, and the call answers `Failed` at
`sync the store's log` in place of the pass's busy answer, its engine error or `Damaged`; a held-back pass can
leave frames in the log, and an error behind the truncation can leave an entry of 0 bytes. Where the step decides by the log's
emptiness, at the gate's second reading and at its reading behind the checks, it reads one byte at offset zero
through a descriptor on the log (`first_byte`), opened read-only by name behind the check of the entry's kind and
links, in place of the entry's length: no byte is an empty log. An empty entry that stood is synced through that
descriptor behind the read; a failed open or read of it answers as a failed sync of the log. On XFS a length read
by metadata can show 0 ahead of the journal record of a peer's truncation, which a sync through a second
descriptor then leaves out. On XFS a buffered read takes the inode's I/O lock shared, so it waits for a truncation
in flight and the sync behind it covers it; other file systems are unmeasured. No
lock and no statement is added. This rests on a reading of the kernel's source and on one measurement that issue
#291 reports: on XFS at kernel 6.18.65, on one host, the old log stood behind the second handle's sync in 20 of 20
trials with the length's read and in 0 of 20 with the read of one byte. This session did not repeat it.

Beside a reader behind the log's end, and beside a peer inside a write transaction, a busy step now waits as long
as the connection's busy timeout allows and then has copied no frame and moved no mark. Beside a reader at the
log's end it has copied every frame and synced the file, with the log kept.

## What it rests on

`synchronous=FULL`; an engine at 3.51.0 or later, the first with the NOOP mode; and four behaviors of the engine
pinned at 3.54.1, as read there, that its pages do not promise: the copy loop tests the interrupt before its first
write (case `a_pass_that_a_reader_holds_back_marks_no_frame`); a whole pass stores the mark behind the file's sync
(read from the source; the power-loss image of that case is M0 with every saved frame above the saved mark, and it
turns red only on a build that moves the mark); the interrupt stays set until the next statement starts while the
connection has no other active statement (`sqlite3.c` 94109 to 94111; cases
`a_pass_that_a_reader_holds_back_marks_no_frame` and
`at_the_bound_a_held_back_pass_refuses_the_commit_and_a_whole_one_lets_it_through` read `is_interrupted()` as false
behind a held-back pass and turn red at that assertion once the read of the busy timeout behind the restore is
removed, and the handle's statements are each finalized by `query_row`, as `from_connection`'s duties ask
of an adopted connection);
and a busy handler may interrupt its own connection, as the spool's entry reads the engine's page. The handler's
interrupt reaches the engine only on a connection that owns its SQLite handle: the binding's interrupt handle of a
connection that `Connection::from_handle` wraps does nothing, and there a handler that gives up at a reader's
mark behind the log's end lets the pass go on as a passive one, which can copy a prefix and store its mark with no
sync of the store file; a give-up at read slot 0 copies nothing, and one at the log's restart follows a whole
synced copy.

## The costs

Where the log's length cannot be read, the handle runs no pass and no bound. Once the log's file has reached
536,000 bytes, every commit runs one reading. Beside a reader whose snapshot ends above the mark, each commit past
the threshold runs a pass that syncs the log before the interrupt is seen, and copies nothing. Such a pass builds
the engine's iterator over every frame above the mark ahead of that sync, so its work grows with the log up to the
bound; a pass held at read slot 0 builds the iterator and syncs nothing, and a pass beside a reader at the mark
does neither. Beside a peer inside a write, the handler gives up at the write lock and the pass goes on as a
passive one, without the write lock; where it holds the checkpoint lock, reads the index's header and finds a safe
frame above the mark, it can build the iterator, and sync the log where read slot 0 is free and the salts match,
before the interrupt is seen. A checkpoint lock that a peer holds, an unreadable header, or a reader at the mark
ends the pass ahead of the iterator. The held-back pass at the bound can do the same work behind its wait. A whole pass holds
the checkpoint lock and the write lock while it copies, so other handles' commits wait for it under their busy
timeout. A commit beside a log of 256 MiB waits up to the connection's busy timeout for a reader of the log to
leave and for a writer to end, with the handle's lock held, so its reads and `now` wait behind it. One writeback
error of the store file can fail one pass of each open handle, and each such handle is quarantined.

## What changes for a caller

- A commit through a handle of `open` or `create` runs no checkpoint inside `COMMIT`. Behind a commit beside a log
  of 1,000 frames the handle's own pass holds the checkpoint lock and the write lock while it copies, and it copies
  nothing where a peer reads behind the log's end or writes.
- A commit can answer `Unavailable` although it applied, where the pass behind it failed; the handle is then
  quarantined at `checkpoint`, and its close keeps the log, which the next `open` empties. Before this entry that
  failure was reported nowhere.
- A commit beside a log of 256 MiB waits up to the connection's busy timeout and answers `Unavailable` with the
  handle usable where a reader or a writer stays. The port has one answer for both, so a caller reads this refusal
  as a commit that may have applied. Before this entry the log grew with every commit while a reader stood.
- Beside a peer that reads behind the log's end, no frame reaches the file until that reader leaves; before this
  entry the frames up to the reader's mark did.
- An `open` or `from_connection` whose step is busy beside a reader behind the log's end, or beside a writer, has
  copied no frame, and an interrupt of the step's checkpoint statement answers busy; an interrupt of the caller's
  own during the copy can leave copied pages in `store.db` unsynced, with the mark and the log as they stood.
- A connection handed to `from_connection` keeps its checkpoint setting and its busy timeout. A busy handler of the
  caller's own on it is removed at the handle's first pass, the step's inside `from_connection` among them, and from
  then on a commit beside a peer's write answers `Unavailable` at once: `PRAGMA busy_timeout` reads 0 for such a
  connection, the restore at 0 leaves no handler, and the binding gives no read of an installed one.

## Limits

1. **A peer's automatic checkpoint.** A connection that runs the engine's automatic checkpoint beside the store
   can still make an early pass: a handle of an earlier build, an adopted connection whose caller left the setting
   on, or another program's connection, which the landed precondition of the compiled-in engine alone on a live
   store rules out. The loss then needs that peer's early pass and a failed sync of the file in a pass behind it;
   where that pass is this handle's, the failure is reported, and the next checkpoint copies from the peer's mark.
2. **An adopted connection keeps its checkpoint setting,** by the specification's sentence. The handle's own pass,
   the bound and the step's pass run on it all the same.
3. **The close checkpoint is the engine's,** but for a handle quarantined at `checkpoint`, which runs none. At a
   connection's last close the engine copies the log under the file's exclusive lock, removes it and reports no
   result; that the log stays where that copy fails is read from the source and held by no case.
4. **The file system.** On ext4's default mount a second write of the same cached pages behind a failed sync can
   leave them off the disk although its sync passes; the spool's ticket of this cycle states that measurement. The
   quarantine stops this handle's commits and reports the failure, and repairs nothing there: the next open's step
   runs a checkpoint from the same cache through a new descriptor. The handle's passes copy the latest indexed frame
   of each page as the engine's automatic checkpoint and the step did, at the full pass behind a commit and at both
   truncating passes: the engine checks a frame's checksum when it rebuilds the index and not again when it copies
   the frame, so a frame that the page cache dropped behind a failed sync and that a later read returns is copied
   unchecked; a failed read of a frame ends the pass.
5. **The evidence.** No case fails the engine's sync of the store file: the connection stands on the engine's
   `unix` file layer, which leaves the tests no seam for it. The unit case of a failed pass plants a denied
   statement. The case `a_pass_whose_write_the_kernel_refuses_is_the_commit_s_answer` runs a commit in a child
   process under `ulimit -f`, where the pass's write to `store.db` answers `SQLITE_IOERR_WRITE`. The function
   answers every engine error that is
   neither busy nor an interrupt in one arm. The power-loss images of the cases are models: they observe no sync,
   no page the kernel marked clean and no power loss. The probe stage's sync-fault harness (`tod-syncfault` of the
   branch `tod/tod-1/outside/explore-store-sync-faults/bet-2` at commit `eaddead1`) fails the real call.
6. **Costs on the serving path,** as stated above, are not tuned here, and none is measured: the six measures
   and the sync trace of a whole pass ran with no peer transaction open across commits, so no figure reads a
   commit beside a reader above the mark, beside a second handle that commits while a pass holds the write lock,
   or at the bound.
7. **No order among handles.** Peers' transactions that span each commit can hold every pass back until the
   bound, which then refuses commits until a pass is whole. No case measures how often a pass is held back under
   load. `threshold` and `bound` are fixed figures; a setting for either is later work.
8. **A truncation that failed on a realtime inode.** An entry whose length reads 0 while blocks stay allocated
   behind a truncation that failed, as on a realtime inode of XFS at a full device, reads as an empty log to the
   step's read of one byte, which no case of this host can make. The first deployment's data directory stands on
   no realtime device of XFS.
9. **A writer killed inside a restart of the log.** At a restart the engine publishes the new header, with a frame
   count of 0, by `walIndexWriteHdr` before it clears the copied count by `AtomicStore(&pInfo->nBackfill, 0)`
   (`walRestartHdr`, `sqlite3.c` 69106 to 69117). A writer of this binary that is killed between the two leaves a
   peer that lives on, and so keeps the index, trusting a copied count that is stale, with no foreign writer of
   the index; once the peer's commits have grown the log again, a truncating pass of that peer, at the bound or at
   the step, trusts the count and can truncate frames it never copied, as the base's close checkpoint trusts it
   too. The first deployment keeps one process a store, which rules the peer out, and issue #295 writes the entry
   on that window for the three stores; its body records a measurement outside this repository, 540 of 1,111
   acknowledged puts missing in a crash probe of the restart beside a live peer.
10. **A caller's interrupt behind a whole pass.** An interrupt that a caller raises on a connection it handed to
   `from_connection`, behind the row of a whole pass, is cleared by the function's read of the busy timeout behind
   the restore and reaches no statement of the caller. The function keeps the spool's landed form, which reads the
   answer's one row.

## An empty entry that did not stand

The gate syncs an empty entry only where one stood ahead of the connection's first read, as the `277` entry has
it; the reading behind the checks syncs every regular entry it finds through its descriptor, one that a peer
emptied behind the gate's reading among them. An entry that was absent at the gate's first reading and empty at its second, beside a peer that filled the
log and truncated it with no sync between, is not synced. Where every sync of the log passed, no acknowledged row
rests on it, in SQLite 3.54.1.
The engine empties a log by `sqlite3OsTruncate(pWal->pWalFd, 0)` (`sqlite3.c` 69338) only behind a truncating
checkpoint that copied every frame and synced the store file before it stored the mark (69282 to 69291), and by
`walLimitSize(pWal, 0)` (69508) only at a last close whose checkpoint copied and synced every frame under the
file's exclusive lock (69482 to 69496); so a
log that a power loss puts back holds frames that the file already holds behind a sync. A newer page reaches the
file only from a newer log, and a newer log starts with a header that the engine syncs ahead of its first frame
(`if( pWal->syncHeader )`, 71079), which carries the truncation. A read of the new handle answers from the file
or from the newer log behind that sync. Behind an earlier failed sync of the log, the log that a power loss puts
back can hold an older prefix of frames beside newer pages of the file, which is the first limit of the `277`
entry; for an entry that did not stand, that exposure outlasts the call, until a later call finds the entry
standing and syncs it or a commit syncs a new log's header. Neither the read of no byte, nor the directory's
sync, nor a header sync that has yet to run makes the peer's truncation durable. The probe step owns the row that
tests this reading.

## The landed sentences this entry narrows

The landed entries keep their bytes. Each row quotes a landed sentence and says how it reads now.

| Landed sentence | How it reads now |
|---|---|
| `190-the-store-s-form-level-is-raised-at-open.md`: "The handle keeps the engine's automatic checkpoint, so where the log already holds frames at the engine's threshold, the raise's `COMMIT` can also copy earlier pages into `store.db` and sync it before `open` returns; on the base the same checkpoint runs at the handle's first commit that writes frames." | A handle of `open` or `create` runs no automatic checkpoint, so the raise's `COMMIT` copies nothing, and the handle's own pass runs behind a commit beside a log of 1,000 frames. The sentence stands for an adopted connection whose caller left the automatic checkpoint on. |
| The same entry: "busy policy for `from_connection`, which can retry without limit" | It holds until the handle's first pass, the step's among them. From then on the connection holds the engine's handler at the caller's timeout, or no handler where the caller had installed one of its own. |
| `37-the-record-store-s-adapter-after-its-first-review.md`: "The commit path sets no checkpoint", "no rule of this crate bounds them" and "A bound on the retained log is later work." | The commit path runs the handle's own pass, on an adopted connection too, and the bound above is that bound: beside a reader that holds the log back, the log's file grows to 256 MiB and one transaction for each handle that writes, and then a commit answers `Unavailable` until the reader leaves. The sentence of `36-create-apart-from-open-the-check-order-one-reason-for-a-dama.md` that this one corrected, "which the engine's automatic checkpoint keeps near 1,000 pages while no reader holds it back", reads the same way: the handle's own pass keeps the log near 1,000 frames while no reader holds it back. |
| `160-the-record-store-syncs-its-directory-at-open-and-quarantines.md`: "a clean close as the last connection of a handle that `open` made, or of one over a connection whose close checkpoint is on and whose log is not persistent, folds the log into the main file and removes it" | It holds but for a handle quarantined at `checkpoint`, whose close keeps the log, as the close of a connection that came with its close checkpoint held does ("A connection that came to `from_connection` with its close checkpoint held, or with a persistent log, keeps the log at the quarantined handle's drop"). |
| `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md`, of the gate: "judges this second reading", and of the reading behind the checks: "Where it holds 0 bytes" | The entry's kind and links are read so; its emptiness is read as one byte through a descriptor on the log, with the sync of an empty entry that stood behind that read. |
| `37-a-failed-writer-is-quarantined.md`: "The adapter never retries a commit or a sync", and the phases "(`begin`, `meta row`, `guard`, `put`, `clock mark`, `commit`, `rollback` or `read`)" | The phases gain `checkpoint`. "Never retries" stands: a pass that failed is not run again by the handle, and a pass that a peer held back failed nothing and is run again behind a later commit. Inside one patient pass the statement runs again only on the engine's answer that it copied no frame and tried no sync. |
| The same entry: "A `Conflict`, a `Fenced`, an `Invalid` and a busy start quarantine nothing." | A pass held back at the bound is a fifth such answer: the commit has not started. |
| The `277` entry, of a busy step: "or a prefix copied with the file not synced, behind a reader's mark or a writer's commit during the pass", and "In both legs of the unit case of the busy step, beside a writer and beside a reader, the log keeps its bytes and the file's bytes change" | That state leaves for a step that a peer holds back. A busy step has copied nothing, or every frame behind the file's sync; an interrupt of the caller's own on an adopted connection during the copy can leave copied pages unsynced, with the mark and the log as they stood. Beside a writer the busy step's case now reads the file's bytes kept; beside a reader at the log's end the frame is in the file. |
| The `277` entry: "The step sets no setting of the connection", and of the busy timeout: "It reads that timeout from the connection with `PRAGMA busy_timeout` behind each such answer, keeps it nowhere and sets none" | The function installs a busy handler for the length of its statement, reads the timeout once ahead of it and once behind its restore, and sets it back; it sets no other setting. An adopted connection keeps its own timeout, and a zero timeout gives the answer after one run of the statement. |
| The `277` entry: "`PRAGMA busy_timeout` answers 0 for a connection that carries a busy handler of the caller's own, so there the wait ends at once." | It holds, and that handler is removed behind the step's pass. |
| The `277` entry, of the step's other failures: "an engine error of the statement that is not busy (an interrupt, an error of the checkpoint's own writes or syncs, a statement that an authorizer denies)" | An interrupt of the checkpoint statement reads as held back: the call answers the busy answer and the store stays usable. An interrupt of the function's read of the busy timeout, the step's first statement now, or of its read behind the restore, is an engine error and refuses the call, and one of the reading behind a commit quarantines. The other errors refuse as the `277` entry has them. |
| The `277` entry: "For both the engine calls the connection's busy handler, so the statement waits as long as the connection's busy timeout allows" and "and then answers busy 1 with the log's frame counts." | The engine calls the function's handler, which waits as long as that timeout allows. Behind a reader at the log's end the answer is busy 1 with the log's frame counts, every frame copied; behind a reader behind the log's end or a writer it is the engine's interrupt, or busy 1 where the reader holds slot 0; the function reads both as held back, with no frame copied. |
| The `277` entry: "a run that begins inside the timeout can wait the engine's timeout once more for a writer or a reader, so the step can take about twice the busy timeout, about 10 seconds in `open`" | The handler and the loop measure from one start, the function's first line, against the busy timeout read there; once it has passed neither waits again, so the step waits about one busy timeout, about 5 seconds in `open`. Both test the start ahead of the pause, so one more run or lock attempt can begin up to one pause behind it. A run that starts before that point, and the copy and syncs of a pass that meets no busy lock, run to their end, so the figure bounds no call. |
| The `277` entry: "an engine error of the statement whose class is busy is the same answer with the engine's code" | An engine error of the statement whose primary code is busy is held back, and the step answers the code 5. |
| The `277` entry: "The engine's automatic checkpoint keeps that length near 1,000 frames, or the largest transaction." | A handle of `open` or `create` runs no automatic checkpoint; its own pass behind a commit keeps the log near 1,000 frames while no reader holds it back, and the bound holds it below 256 MiB and one transaction for each handle that writes. |
| The `277` entry: "A caller's authorizer sees one checkpoint pragma for each run of the statement and, behind each answer of a peer's checkpoint, one read of `busy_timeout`" | It sees one read of `busy_timeout` ahead of the runs, one checkpoint pragma for each run, and one read of `busy_timeout` behind the restore. |
| The `277` entry, of a refusal at `empty the store's log`: "a busy pass or an error of its own writes or syncs can leave a prefix written with the file not synced" | A busy step has copied no frame, or, beside a reader at the log's end, every frame behind the file's sync; a copy that ended short leaves, but for an interrupt of the caller's own on an adopted connection and an error of the pass's own writes or syncs. |
| The `277` entry, of its wrong builds: "the busy timeout read once ahead of the loop" | That read is the function's form now: it reads the timeout once ahead of the loop and measures each wait from one start. |
| The `277` entry: "`sync the store's log` names a failed open of the log, a failed sync of an entry that stood empty and a failed sync behind a complete checkpoint; behind a complete checkpoint the records and the layout stand in the main file and the log is emptied, with its name kept." | A failed sync of the log behind the step's pass now answers in place of the pass's own answer, so that refusal also follows a held-back pass, which can leave frames in the log, and an engine error, behind which the log can be emptied or not; the entry keeps its name in each. |

Three sentences of the specification read with the rule and keep their bytes. "sets no checkpoint pragma"
(#19:109) holds for `from_connection`; `open` and `create` set `wal_autocheckpoint` on the connection they make,
as they set its busy timeout. "The adapter never retries a commit or a sync" (#19:135) and the catalog's B3.2, "it
never retries; a guard refusal or a busy start does not quarantine" (#19:250), read as the rows on
`37-a-failed-writer-is-quarantined.md` above have them.

## The cases

Eight unit cases in the module `a_handle_runs_every_checkpoint_itself` of `src/tests.rs` hold the rule. Four of
them hold the core of it: a pass
that a reader holds back marks no frame, and its power-loss image holds every record; a failed pass answers its
commit `Unavailable`, quarantines at `checkpoint` and keeps the log across the drop; a step beside a reader behind
the log's end copies nothing; and at the lowered bound a held-back pass refuses the commit with none of its records
written, and a whole one lets it through, and a denied truncating pass at the bound quarantines with the file and
the log as they were. Case 2 runs twice, with the full pass denied and with the NOOP reading denied. The other four
hold a store under a path that is not UTF-8, whose handles of `create` and `open`, and an adopted one, each read
`threshold` 1,000 and `bound` 256 MiB, a
whole pass behind a commit and a log shorter than the bound behind a commit beside a log of exactly the bound; the gate of the pass
behind a commit at its threshold, behind a commit that a guard refuses, on a log that a pass copied and beside frames above the mark; a failed read of the busy timeout or an
interrupted reading behind a commit, which quarantine, beside an interrupted full pass, which is held back; and a
commit in a child process under `ulimit -f`, whose pass meets `SQLITE_IOERR_WRITE`, answers `Unavailable` and
quarantines at `checkpoint` with the mark at 0 and the commit's record in the image and behind a second `open`. Three cases of the `277` entry's step read the order of the reads of
`busy_timeout` around the checkpoint statement; they now read the function's order, one read ahead of the runs
and one behind the restore, and the busy step's case reads the file's bytes kept beside a writer. Three cases
beside the step's cases hold a failed sync of the log behind an interrupt of the read behind the restore, an
interrupt of the checkpoint statement alone, and a patient pass that waits out a reader behind the log's end, at
the step and at the bound.
