# A handle runs every checkpoint itself, and each copies every frame or none
Area: Local blob store

Each compartment's connection ran the engine's automatic checkpoint behind a commit that left 1,000 frames in the
log. Where a second connection held a read snapshot behind the log's end, or committed while that checkpoint
copied, the checkpoint copied a prefix of the log into the compartment's file, stored that prefix as copied in the
log's index and synced nothing. The pass that next reached the log's end copied the frames above the mark and
synced the file. Where that one sync failed, no call reported it, the pass after it copied only the frames above
the mark behind a sync that passed, and the engine then started the log again: the pages of the early pass stood
in no log and on no disk. That is the second limit of "Two durability modes". A model that fails one sync call at a
time measured it (the crate `tod-syncfault` of the branch `tod/tod-1/outside/explore-store-sync-faults/bet-2` at
`eaddead1`, which no branch of the repository merges), and the first-use step of "A handle's first use empties a log that holds bytes" could make such
an early pass itself at a first put beside a reader. Two triggers show the loss: a power loss, or the kernel
dropping the file's cached pages. Finding 24 of the campaign's store-sync exploration measured both on the default
branch at `1b656ea3`, on XFS, with the harness of the branch `tod/tod-1/outside/explore-store-sync-faults/bet-9` at
`1d532fe3`, which no branch of the repository merges: behind one failed write-out of the main file, which no call
reports, a blob store stood three acknowledged payloads short in 4,370 of 48,476 power-loss images over both
stores, and, in its row with no power loss, on the live files once the kernel dropped the file's cached pages. This
entry cites that measurement and repeats none of it. The rule is the intake spool's
(`161-every-checkpoint-a-handle-runs-copies-every-frame-or-none.md`); adapters share no code, so the function is
this crate's own. Below, the *mark* is the count of frames that the index holds as copied, a *pass* is one
checkpoint that a handle runs through the function, and a *peer* is another connection on the same file.

**No automatic checkpoint on a connection the store opens.** The lazy open sets `wal_autocheckpoint` to 0 and reads
it back, in the admission that it shares with `adopt`, right behind the statement that sets `synchronous` and ahead
of every statement that can write, in both modes; the engine then removes its log hook from that connection. A
failed setting answers the open's `Failed` at the step `turn the automatic checkpoint off`, and a value that does
not read back answers `Unsupported` at it, as the crate's other settings do. `adopt` sets no checkpoint pragma, as
issue 38 has it: an adopted connection keeps the automatic checkpoint that its caller gave it, so a caller that
wants this rule sets `wal_autocheckpoint` to 0 before it hands the connection over. The building of a compartment's
file keeps its own connection and its own checkpoint of the private file, which no peer can reach before the file is
published.

**One function runs every checkpoint of a handle.** It takes the compartment's connection mutably, the statement,
`PRAGMA main.wal_checkpoint(FULL)` or `PRAGMA main.wal_checkpoint(TRUNCATE)`, and whether it is patient. It reads
the connection's busy timeout with `PRAGMA busy_timeout`, installs a busy handler of its own whose closure owns an
interrupt handle of the connection, runs the statement and reads the answer's one row of three columns through one
helper, which the reading behind a commit uses too. On every path behind the handler's installation it then puts
the busy timeout back with the binding's call, which puts the engine's own handler back, or none at a timeout of 0,
and reads `PRAGMA busy_timeout` once more, a statement that clears a pending interrupt. The connection then holds
the busy timeout it held before and no pending interrupt. The handler gives up at its first call where the function
is not patient. Where it is patient, it sleeps one pause of 1 millisecond, `PAUSE`, and lets the engine try again
until the busy timeout that was read has passed since the function began. Before it gives up it interrupts its own
connection. Its body calls the monotonic clock, the pause and the interrupt alone, since the binding answers a panic
of the handler as a give-up with no interrupt.

The answers. One row whose first column is 0 is a whole pass, and the function returns the log's frame count and
the copied count. One row whose first column is not 0 is held back. An engine error of the statement whose primary
code is busy (5) or interrupt (9) is held back too, since the handler ends a held-back pass by its interrupt; that
holds whoever raised the interrupt, as the spool's function has it, so the three stores read an interrupt alike.
A progress handler of a caller's own on an adopted connection can end the statement with an interrupt in place of
an engine error it met, a failed sync among them; the function then reads the pass as held back, and the put
answers `Ok` behind a commit, or busy at the bound and at the step, with no quarantine.
Every other engine error of the statement is the function's error, and so is every error of either read of the busy
timeout, of the handler's installation and of the timeout's restore. Codes 5 and 9 of the statement become a
held-back pass first; then a statement error outside the class busy wins over an error of the binding's restore or
of the read behind it, and an error of either wins over a whole pass, a held-back one and a statement error of the
class busy. A peer's running checkpoint holds the
checkpoint lock. For that lock the engine calls no busy handler and answers at once with the row 1, -1 and -1, in
which it read no frame count, copied no frame and tried no sync (`sqlite3.c` 71291 to 71303 of SQLite 3.54.1, the
engine that the workspace's binding compiles in). On exactly that row a patient function waits the pause and runs
the statement again, until the busy timeout has passed since it began, and the pass is then held back; a function
that is not patient reads that row as held back at once.

Why such a pass copies every frame or none. The engine calls the busy handler at the write lock, at each reader's
mark behind the log's end, and at read slot 0, which a reader that began at an empty or wholly copied log holds
(`sqlite3.c` 71316 to 71323, 69189 to 69206, 69214). Once the handler has given up, the engine goes on as a passive
checkpoint would and tests the handler's interrupt ahead of each frame of its copy loop, so that pass writes no page
and stores no mark (69258 to 69265); a pass held at slot 0 enters no copy loop. A pass that meets no busy lock holds
the write lock, reaches the log's end, syncs the file and only then stores the mark (69282 to 69291). A truncating
pass that a reader at the log's end holds at the log's restart has copied and synced every frame by then (69309 to
69340). So the mark moves only behind a sync of the file that covers every frame up to it. An interrupt that the
handler did not raise, a caller's on an adopted connection, can stop the copy loop after some pages are written;
the pass is then held back, the mark stays where it stood, and the log, synced ahead of the copy (69231), still
holds every frame of those pages.

**Behind a put's commit.** A put that is no repeat reads the log's length once, by the log's name with no link
followed, behind the probe and ahead of `BEGIN`; an absent entry, or one whose metadata cannot be read, counts as 0.
A repeat returns ahead of that read, with no write lock and no statement more behind the probe; a first use under
`Full` runs its step ahead of the probe, and that step can take the write lock, copy the log, sync the file and
truncate the log, or answer busy. Behind a commit that passed, where
that length and the payload's length together reach the bytes that `threshold` frames of the engine's smallest page
fill, 1,000 frames of 536 bytes or 536,000 bytes, the handle reads the log's frame count and the mark with `PRAGMA
main.wal_checkpoint(NOOP)`, which copies nothing and takes no checkpoint lock where the index's header reads
consistent (71299); where it does not, the engine reads it again under the write lock, and takes the recovery locks
to rebuild the index only where that read too finds it inconsistent (69654 to 69685, 68310 to 68311); no frame is
copied either way. A put that samples the length after the crossing opens the gate: at
512-byte pages a payload's frames with their headers can carry the log to 1,000 frames while the length and the
payload stay under 536,000 bytes, and a peer's frames committed between the read of the length and the commit are
not counted, so each handle can run one more put behind a stale sample. Where that reading is one row
with first column 0, at least `threshold` frames and more frames than the mark, the handle runs the function with
the full statement, not patient. A reading whose first column is not 0 runs no pass, and neither does an engine
error of the reading or of the pass whose class is busy, primary code 5 or 6: a peer of a shared cache inside a
transaction answers 6 to every checkpoint statement, and the engine then copies nothing (`sqlite3.c` 84135 to 84136).
Whole or held back, the put answers `Ok`; a held-back pass runs
again behind the next commit whose reading shows the same. Both durability modes take it. The payload's length
stands in the gate because a put can carry the log past the threshold by itself: with the length read ahead of the
write alone, a first put of 1 MiB runs no pass, and the landed case
`the_log_of_an_open_compartment_stays_near_the_engines_checkpoint_threshold`, which holds the log between 1 MiB and
2 MiB behind four puts of 1 MiB, fails.

**A failed pass is the answer of the put that ran it.** An engine error of the reading or of the pass whose class is
not busy quarantines the handle with a fault at the step `copy the compartment's log`, with the error's class and the
engine's extended code, and the put answers `OutcomeUnknown`, the kind the crate answers for an engine error from
`COMMIT`. A failed sync of the compartment's file inside the pass is such an error: the engine returns it ahead of
the mark's store, so the mark stands where it stood and the log keeps every frame; a caller's progress handler that
turns it into an interrupt hides it, as "The answers" above states. The put's commit itself stands:
the payload's row is in the log, behind the commit's own sync under `Full`; `get` answers it, and a later put of
the same bytes, through another handle, is a repeat. From then on the quarantine holds as "The quarantine and its
results" has it: every later put, into any compartment, answers `Unavailable` ahead of any engine call, `get` still
answers, and `fault()` names the step. `Unavailable` would say that the call took no effect, which is false behind a
commit that passed; an answer of `Ok` with a quarantine for the next put would hide the failure from the call that
met it.

A connection on which the function or the reading answered an error that quarantines the handle closes with no
checkpoint, in both modes and on an adopted connection too: the handle sets on it `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE`,
the setting that the lazy open holds during its admission, so its close, at the handle's drop and as the file's
last, runs no pass from the same cached pages through the descriptor that reported the error, and the log stays
where that connection closes the file last. A held-back pass and an engine error of class busy leave the setting as
it stood. The hold keeps whatever log remains at that close: the failed call itself (a whole truncation behind which
the read of the busy timeout failed, or a failed sync of a log the step emptied) or another connection's checkpoint
can have emptied it first. Under `Full` the next handle's first use runs its step where its read finds bytes in the
log, and that step can be held back or fail. The hold covers
that connection alone, behind a commit, at the bound or at the step. The handle's other compartments, and a handle
quarantined by another fault, close as before: a build that held the close checkpoint on every connection of a
quarantined handle changed six lines more and turned no case red, and behind those closes no sync of the file
failed, though one of the log can have, whose commit is not in the index.

**The bound.** Where the length that the put read ahead of its write is at least `bound` bytes, 268,435,456
(256 MiB), the handle first runs the function with the truncating statement, patient. Whole: the log is empty and
the put goes on. Held back: the put answers `Unavailable` with the detail `copy the compartment's log failed: busy
error, code 5`, sets no fault and writes no payload, and the handle stays usable, as behind a busy `BEGIN`; the next
put tries again. Beside a reader at the log's end such a pass can have copied and synced every frame and moved the
mark by then. An engine error of class busy, such as code 6 of a shared cache, answers the same with its own code and
no fault. Any other engine error: the handle is quarantined at that step and the put answers `Unavailable`, with no
payload written. So a put starts its write where the length it read ahead of the write is shorter than the bound,
or behind a whole truncating pass; the length is not read again under the write lock, a peer's commit between that
read and the put's `BEGIN` can carry the log past the bound, and for handles whose read of the length succeeds the
log's file holds at most the bound and one transaction's frames for each handle that writes, since each handle reads
the length ahead of its own write (an unreadable length runs no bound, as "The costs" states). The handle runs no
sync of its own for the truncation at the bound: where frames are left to copy, the engine syncs the log ahead of the
copy and the file ahead of the truncation (`sqlite3.c` 69231, 69287), in both modes, so a log that a power loss puts
back is the whole old log beside a file that holds every frame of it; where the mark already covers the log, the
truncation rests on the sync of the pass that moved the mark, and on that mark, as "What it rests on" states; and
the next commit syncs the new log's header
ahead of its first frame (71080), which carries the truncation. The bound counts bytes of the log's file, which is
what the disk holds, and needs no read of the page size. The landed entries name no bound for a log beside a reader
that holds a snapshot.

`threshold` and `bound` are two fields of the handle's state, set to the two figures by every constructor, which the
crate's unit tests lower on a live handle, as the spool keeps its threshold. No public item reads or sets them.

**The first-use step runs through the function.** In the step's function, the truncating statement and the loop
around it are one call of the function with the truncating statement, patient. Whole with the counts 0 and 0: the
step goes on as "A handle's first use empties a log that holds bytes" has it, with the sync of the emptied log, and
the first use is then done. Whole with other counts: that entry's quarantine for an answer that is not busy and does
not read 0, 0 and 0. Held back: its busy answer, `Unavailable` with the detail `empty the compartment's log failed:
busy error, code 5`, the handle usable and the first use, with its step, still owed; the step first releases the
connection's unpinned cached pages, as behind a whole pass, since an interrupt behind the statement's row can follow
the log's truncation. An error of the function: that
entry's answer for an engine error of the statement, busy where the error's class is busy, such as code 6 where a
peer of a shared cache stands inside a transaction, with the same release of the cached pages ahead of that answer,
and the quarantine otherwise. The gate on one byte read through
a descriptor on the log, the open of the log ahead of the checkpoint and the sync of the log behind it stand. What
the step answers beside a peer changes in one point: the busy answer stays, and where the peer's lock stopped the
pass before its first page write nothing was copied. Beside a reader
behind the log's end, and beside a peer inside a write transaction, the step waits as long as the connection's busy
timeout allows and then has copied no frame and moved no mark. Beside a reader at the log's end it still copies
every frame, syncs the file and answers busy at the log's restart.

**What it rests on.** An engine at 3.51.0 or later, the first with the NOOP mode, below which the NOOP mode is read
as a passive checkpoint, and which the case of a pass that a reader holds back asserts; and four behaviors of the engine pinned at 3.54.1, as read there, that its pages do not
promise: the copy loop tests the interrupt before its first write; a whole pass stores the mark behind the file's
sync; the interrupt stays set until the next statement; and a busy handler may interrupt its own connection, as the
spool's entry reads the engine's page, which says that a busy handler "should not take any actions which modify the
database connection that invoked the busy handler" (https://www.sqlite.org/c3ref/busy_handler.html). An interrupt
stores one flag and takes no lock. The binding's interrupt handle interrupts a connection that owns its native
handle and does nothing on a wrapper from `Connection::from_handle`, so the rule rests on the condition that
`adopt` states, that the connection owns its native handle. The cases hold the first and the third behaviors; the
second, the sync of the file ahead of the mark's store (`sqlite3.c` 69282 to 69291), rests on a reading of the
source alone, since no case can fail a sync. A change of the engine's version lands only with the cases below green
and with that part of `walCheckpoint`, from the copy loop to the store of the mark, read again at the new version,
or with a run of the sync-fault harness over the new build. Every pass and every reading takes the mark that the
index holds for the current log as true, as the engine's own checkpoints and its last-close checkpoint do, so a
truncating pass that reads whole rests on that mark; with no foreign writer of the index the mark is false where a
process of this binary is killed inside the engine's restart of the log beside a peer of another process that stays
open, as limit 9 states. A mark at or above the log's frame count can come from a
process killed inside the engine's restart of a log, between the store of the new header and the store of the
copied count (`sqlite3.c` 69113 to 69116), as limit 2 of "A handle's first use empties a log that holds bytes"
records; a reading then shows nothing owed, and a pass copies nothing behind that mark. A pass copies each frame as the log holds it, with no check of
the frame's checksum while the index stands, so damage to a frame behind a sync that passed reaches the file
through a handle's pass, on an adopted connection too, as the first limit of "A handle's first use empties a log
that holds bytes" states for the step.

Issue 38's acceptance line has the crate's `src/` install no engine hook. The function's busy handler needs no
feature of the binding, and the busy timeout that the lazy open sets installs one through the same engine call, so
the line allows this one call, as the spool's entry reads its own rule; it allows no other hook.

**The costs.** Where the log's length cannot be read, the handle runs no bound and reads the log only where the
payload alone reaches the gate. A full pass keeps the log file's length, so once the file has reached 536,000 bytes
every put that writes runs one reading, until a truncation. Beside a reader whose snapshot ends above the mark, each
such put past the threshold runs a pass that builds its page index over the uncopied log and syncs the log before
the interrupt is seen, and copies nothing; that work grows with the uncopied log up to the bound, and a peer inside a
write transaction holds such a pass back in the same way. A whole pass holds the write lock while it copies, so other handles' puts
wait for it under their busy timeout. One writeback error of a compartment's file can fail one pass of each open
handle on it, and each such handle is quarantined in all its compartments. The handle's lock is held through each
pass, as through the step's wait, so a patient pass that waits delays the handle's calls in its other compartments
(`put`, `get` and `fault` take the same lock) by the connection's busy timeout, a budget for the lock retries of each
pass that leaves out the engine's copy, its syncs and the clean-up under the same lock, and each put at the bound
whose pass a reader holds back spends that budget again. A put that writes makes one metadata read more than
before. Behind its commit, below the bound and with the set-up and the restore passing, it runs one statement
more past the gate, the reading, and four where the reading calls for a pass: the reading, two reads of `PRAGMA
busy_timeout` and the checkpoint statement; the restore of the timeout is a call of the binding. A pass at the
bound or at the step adds three of its own in the same put, the checkpoint statement once more on each row
(1, -1, -1) of a patient pass. Beside a reader
above the mark this holds on each such put, since the held-back pass runs again. Beside a reader behind the log's
end each retried first put under `Full` releases the unpinned cached pages of the handle's connection, and of its
shared cache, since the first use stays owed.

What changes for a caller:

- A put through a handle's own connection runs no checkpoint inside `COMMIT`. Behind a commit whose byte gate opens
  and whose reading shows at least 1,000 frames in total and at least one frame above the mark, which can be one put that writes after the commit
  that reaches 1,000 frames, the handle's own pass holds the checkpoint lock and the write lock while it copies, and
  where a peer reads behind the log's end or writes, its lock stops that pass before its first page write.
- A put can answer `OutcomeUnknown` although its payload is stored, where the pass behind its commit failed; the
  handle is then quarantined at `copy the compartment's log`, and that compartment's connection closes with no
  checkpoint, so its log stays for the next handle's first use where that connection closes the file last. The
  earlier build reported that failure nowhere.
- A put that writes, beside a log of 256 MiB, waits up to the connection's busy timeout for a reader of the log to
  leave and for a writer to end, and answers `Unavailable` with the handle usable where they stay. On the earlier
  build the log grew with every put while a reader stood, with no bound.
- Beside a peer that reads behind the log's end, no frame of the handle's own passes reaches the file until that
  reader leaves; an adopted connection that keeps the automatic checkpoint and other programs' connections stand
  under limits 1 and 2. On the earlier
  build the frames up to the reader's mark did.
- A first put whose step is busy beside a reader behind the log's end, or beside a writer, has copied no frame, and
  an interrupt of the step's checkpoint statement answers busy.
- The handle's lock is held through each pass, as through the step's wait, so a patient pass that waits delays the
  handle's calls in its other compartments by the connection's busy timeout in each pass, as "The costs" states.
- A connection handed to `adopt` keeps its checkpoint setting and its busy timeout. A busy handler of the caller's
  own on it is removed at the handle's first pass, the step's among them: the binding frees its closure there, under
  the handle's lock, so a closure whose drop waits on the same handle stops that handle. From then on a put beside a peer's
  write answers `Unavailable` at once: `PRAGMA busy_timeout` reads 0 for such a connection, the restore at 0 leaves
  no handler, and the binding gives no read of an installed one.

Nine limits stay.

1. A peer's automatic checkpoint. A connection that runs the engine's automatic checkpoint beside the store can still
   make an early pass: a handle of a build from before this entry, an adopted connection whose caller left the
   setting on, or another program's connection. The loss then needs that peer's early pass and a failed sync of the
   file in any pass behind it; where that pass is this handle's, the failure is reported, unless a caller's progress
   handler turns it into an interrupt ("The answers"), and the loss is not
   stopped, since the next checkpoint of any connection copies from the peer's mark. The second limit of "Two
   durability modes" stands for those connections.
2. An adopted connection keeps its checkpoint setting, by issue 38's sentence and "Two durability modes"; the
   handle's own pass, the bound and the step's pass run on it all the same.
3. The close checkpoint is the engine's, but for the connection of a failed pass, which runs none. At a connection's
   last close the engine copies the log under the file's exclusive lock, removes it and reports no result; a handle
   that only reads runs no pass, and its last close is such a checkpoint. That the log stays where that checkpoint
   fails is read from the source and held by no case.
4. The file system. On ext4's default mount a second write of the same cached pages behind a failed sync leaves
   them off the disk although its sync passes: a measurement outside the repository on a failing device showed it
   for all three stores, as the ticket of the intake spool's rule, published beside this one, states; no case of
   this repository measures it. The quarantine stops this handle's puts and reports the failure. It repairs nothing
   there: that connection's close runs no checkpoint, and a later handle's step runs one from the same cache
   through a new descriptor. With limit 3 this makes a loss that no call reports: a last-close checkpoint whose sync
   of the file fails reports nothing and keeps the log, and on that mount a later handle's whole step can then
   truncate the only durable copy of a payload whose put answered `Ok`. The rule of this entry ends the early pass on
   a handle's own connections and leaves that loss standing.
5. The evidence. No case fails the engine's sync of a compartment's file: the crate's tests have no seam under the
   engine's file layer. The cases plant the two engine errors of a pass that the crate's tests can reach: a denied
   statement, and a short read of a log that the case cuts to its header under the full statement, which the engine
   answers with a code of the class I/O, the class of a failed sync. The function answers every engine error that
   is neither busy nor an interrupt in one arm. The
   images are models built from the file and the log as the running kernel's page cache shows them: no image is
   cold, torn or partly copied, and none follows the truncation at the bound, whose claim after a power loss rests
   on the engine's sync of the new log's header (71080). A harness outside the repository that fails the real sync
   call, one call at a time, under the engine and keeps the image that a power loss would leave, is the measurement
   of the rule; the cases cover the mark and the file's bytes of the harness's rows. The probe stage ran the harness
   over this build, twice a side on XFS. Its sweep at `eaddead1` read no fault row of 172 with every call `Ok` and an
   acknowledged write absent, where the build ahead of this entry read 2 of 172. Its cases of the early pass at
   `bfaa8808` of the branch `tod/tod-1/outside/explore-store-sync-faults/bet-9`, which let a put report the failed
   sync, kept every acknowledged put in the six schedules of this store that lost three on the default branch.
6. Costs on the serving path, stated above and not tuned here.
7. No order among handles. Peers' transactions that span each commit, a reader's or a writer's, can hold every pass
   back until the bound, which then refuses puts until a pass is whole. No case measures how often a pass is held
   back under load. `threshold` and `bound` are fixed figures, and no setting sets either.
8. `NoSync`. The passes run in both modes; the mode promises nothing after a power loss, as before, the step does not
   run under it, and no case of this entry runs under it.
9. A mark above the frame count. Where the index's mark stands above its frame count, the reading behind a commit
   runs no pass and the put answers `Ok`, since `copy` runs a pass only for more frames than the mark; a `get` of
   that payload can answer an I/O error, since a reader takes the pages of every frame up to the mark from the
   file, where a payload's page past the file's end reads short (`sqlite3.c` 70213, 70545 to 70546, 78036 to
   78044); a truncating pass, of the first-use step or at the bound, copies nothing, empties the log and answers
   whole (69176, 69315 to 69338); and a last close removes the log (69488 to 69517). A put acknowledged in that
   state is lost, and the compartment's file can then read corrupt, since a pass behind later puts that carry the
   log past the mark copies only the frames above it (69266). Two roads make that state. One is a foreign writer
   of the index, which the landed precondition "One host, and the compiled-in engine alone on a live store" rules
   out. The other is the engine's own restart of the log, which stores the header with a frame count of 0 and then
   the mark (`walRestartHdr`, 69114 to 69115): a process of this binary killed between the two stores, beside a
   peer of another process that stays open, leaves the mark of the old log beside the header of the new one. A
   measurement of the decision panel outside the repository made that state on this entry's build with processes
   of this binary alone; no case of this repository makes it. The first deployment keeps one owning process a
   root, which rules the peer out; issue 295 writes the entry on that window for the three stores, and the record
   store's entry of issue 291 states the same limit for its log. The guard in `copy` that the review's finding
   asked for is not taken: the decision panel's build of it changes the answer of that one put and keeps the
   payload only where the same connection closes the file last, and beside a peer whose step runs first the
   payload is lost all the same.

**The cases.** Eighteen unit cases of the crate's module `tests::first_use::passes` hold the rule. A pass that a reader
behind the log's end holds back, behind a put past the threshold on a connection of the lazy open, leaves the mark at
0, the file's bytes as they were and the busy timeout at 5,000 ms, and runs again and whole once the reader has
left; an image of the saved file with the pages of the saved log's frames above the saved mark written over it, and
no log, answers every payload acknowledged ahead of the save, and an image whose mark stands at the reader's
snapshot, as the automatic checkpoint left it, lacks the three payloads of the early pass. It covers the mark and
the file's bytes of the model's rows `blobs-reader`. A full
pass that an authorizer denies answers its put `OutcomeUnknown` with the detail `copy the compartment's log failed:
other error, code 23` and quarantines, the payload stands for `get` and in the image of the file beside the log, the
handle's drop keeps the file's and the log's bytes, and a new handle's first put, a repeat, empties the log. A step
beside a reader behind the log's end answers busy, quarantines nothing and moves no mark; it covers the mark of the
model's row `blobs-opener`. At a lowered bound a pass that a reader holds back refuses the put with the busy detail at `copy
the compartment's log`, no fault and nothing written, and a whole pass lets the same put through beside a log shorter
than the bound. A reading that a sibling of a shared cache locks answers the put's commit `Ok` with no fault, and the
pass behind the sibling's end is whole. A late interrupt behind the step's truncation holds the step back, and the
next put compares the payload in the current committed view, not in pages cached ahead of the truncation. A step
beside a peer inside a write transaction answers busy, moves no mark and leaves the file's and the log's bytes. At a
lowered bound a pass that a sibling of a shared cache locks refuses the put with code 6 and no fault, and a failed
read of the busy timeout behind that pass's restore quarantines the handle at `copy the compartment's log` with the
close checkpoint held. A reading and a pass at the bound that an authorizer denies quarantine at that step, behind a
commit with `OutcomeUnknown` and the payload standing, at the bound with `Unavailable` and nothing written, and the
handle's drop keeps the file's and the log's bytes. The three cases of a pass that a reader behind the log's end
holds back, behind a commit, at the step and at the bound, read no pending interrupt on the handle's connection
behind it. The case of the bound refuses the first put that starts beside a log at or above the bound, refuses a
put at a bound set to the log's length, and lets a repeat through with the bound restored and the reader standing.
The probe stage added six of the eighteen. A full pass that reads a log cut to its header answers its put
`OutcomeUnknown` with the detail `copy the compartment's log failed: I/O error, code 522`, quarantines at that step
with the class I/O and holds the close checkpoint. At a bound of 1 byte and a busy timeout of 25 ms a pass beside a
reader behind the log's end answers held back no sooner than that timeout, which is the one case that waits on a
busy timeout. A put of 1,072 bytes beside an empty log and a threshold of 2 frames runs the reading and a whole
pass, and a put of 1,071 bytes runs none. A reading of exactly the threshold's frames runs a whole pass, and a
threshold one frame above the reading runs none. Behind a commit, beside a peer's checkpoint that holds its lock,
the pass runs its statement once and the put answers `Ok`. A step that a sibling of a shared cache locks releases
the cached pages, so the handle reads a changed frame as the log holds it. The probe stage also added three legs:
the case of a denied statement fails the read of the busy timeout behind a denied pass at the bound and still
reads the denial's code 23, and the case of the bound reads a handle's starting threshold of 1,000 frames and bound
of 256 MiB, and the checkpoint on close as it stood behind the refusal.
The mutation stage added three of the eighteen. A reading whose mark stands at the frame count, behind a peer's
checkpoint that copied every frame, runs no pass, and a reading of more frames than the mark runs one. A read of
the busy timeout that an authorizer denies behind the restore quarantines at `copy the compartment's log` with code
23: behind a whole pass after a commit the put answers `OutcomeUnknown` with the payload standing and every frame
copied, and behind a held-back pass at the bound it answers `Unavailable` with the payload absent and the mark at 0.
At a bound of 1 byte and a busy timeout of zero a pass beside a reader at the log's end copies every frame, answers
busy at the log's restart with no fault and with no payload written, and lets the same put through once the reader
has left.
Three more cases hold the image's replay to its bound and to the frames its log holds. Five cases of the first-use step read the step through the function, by the lead's ruling of 17
December: a step reads the busy timeout twice, a busy step beside an older reader leaves the mark at 0, and an
interrupt behind the checkpoint statement's row holds the step back.

"An arm the host cannot run fails its case unless TOD_P1_WAIVED_ARMS lists its key"
(`244-an-arm-the-host-cannot-run-fails-its-case-unless-tod-p1-waiv.md`) counts "the seven places of the
five blob store arms"; the leg of `admission_checks_the_log_access_held_by_the_engine` that meets a log the engine
holds read-only is an eighth place, with its own key `readonly-log` and the host condition that the process writes a
file of mode 0400. It read the key `denied-open` before, which that entry gives to the arm of
`refused_compartment_files` under the condition that the process reads a file without its read bit, so a waiver
granted for that arm passed this leg over; a host that waives the leg now lists `readonly-log`. The leg runs in the
crate's unit tests, so its line reads under `cargo test -p tod-blob-fs --lib --
admission_checks_the_log_access_held_by_the_engine --nocapture`, beside that entry's command for its seven places.

The landed entries keep their bytes, and these sentences of theirs narrow. The entries of issue 38 are read at
`7ef1614`; "A handle's first use empties a log that holds bytes" (`263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md`)
is read at `90694f07`, the head of its branch that this entry's change starts on, and quoted in that entry's words.

| Landed sentence | How it reads now |
|---|---|
| `38-two-durability-modes.md` 38 to 43, the second limit: "a checkpoint pass that ends before the log's live end, because it stopped at a reader's mark or because another connection committed while it ran, advances the log's backfill mark with no sync of the compartment's file; where writeback of that pass's pages then failed, as a later failed sync of the file reports, the kernel can have marked them clean: a later checkpoint copies only the frames past that mark, and the engine then reuses the log, so those pages never reach the disk" | No pass of a handle's own connection ends before the log's live end with the mark moved, so the limit ends for them. It stands for a pass of another connection: an adopted one whose caller left the automatic checkpoint on, a handle of a build from before this entry, another program's. |
| The same entry, 43 to 44: "The adapter observes no result of the engine's automatic checkpoint and runs none of its own, since issue 38 has `adopt` set no checkpoint pragma and an adopted connection keeps its checkpoint settings." | The lazy open turns the automatic checkpoint off on its own connection, and the handle runs its own passes and reads each answer. `adopt` sets no checkpoint pragma, and an adopted connection keeps its checkpoint settings. |
| The same entry, 50: "the engine checkpoints and removes the log at that close" | It holds but for a connection on which the function or the reading answered an error that quarantines the handle, whose close runs no checkpoint and keeps the log where it closes the file last. |
| The same entry, 52: "Configuration before `adopt`, such as the cache size, a busy timeout, hooks and limits, stays the caller's." | The cache size, the busy timeout's figure, the hooks and the limits stay the caller's. A busy handler of the caller's own is removed at the handle's first pass, which can be the step's; the pass puts the timeout's figure back, and a connection with such a handler reads 0, so the restore leaves no handler. A reading, a pass or a step whose engine error quarantines the handle turns that connection's checkpoint on close off; a held-back pass and an error of class busy leave it as it stood. |
| `38-a-compartment-s-file-is-checked-as-the-record-store-s-file-i.md` 96 to 98: "Configuration such as the cache size, a busy timeout, hooks and limits stays the caller's, as the kill rule's cache size before `adopt` is. `adopt` keeps the busy timeout, hooks, limits, cache size and checkpoint settings of the connection it is given." | `adopt` itself keeps them all, the checkpoint settings among them. The handle's first pass removes a busy handler of the caller's own, as in the row above; the rest stays the caller's. |
| `38-the-quarantine-and-its-results.md` 16 to 19: "A sync inside the engine's automatic checkpoint reports no result to the adapter, so its failure quarantines nothing; the log keeps the committed frames until a checkpoint completes its database sync, except the frames of a pass that ended before the log's live end, the second limit of "Two durability modes"." | A failed sync inside a handle's pass is an engine error of the pass: it quarantines the handle and is the answer of the put that ran it, unless a caller's progress handler turns it into an interrupt ("The answers"). The log keeps the committed frames until a pass completes its sync of the file, with no exception for a handle's own connections, and the connection of a failed pass runs no further checkpoint, its close included. The sentence stands for an adopted connection's automatic checkpoint. |
| The same entry, 4 to 5 and 10: "a handle whose put met an engine error other than a busy `BEGIN` or an oversized payload" and "never retries a commit or a sync" | A pass that a peer holds back at the bound is no such error, as a busy `BEGIN` is none. "Never retries" stands: a pass that failed is not run again by the handle, and a pass that a peer held back failed nothing and is run again behind a later commit. Inside one patient pass the statement runs again only on the engine's answer that it copied no frame and tried no sync. |
| `38-a-handle-s-lock-and-its-open-compartments.md` 6 to 13: the log "grows to the engine's default automatic checkpoint threshold of 1,000 frames, about 1 MiB at 1,024-byte pages, or to its largest transaction where that is larger, and is reused from its start after a checkpoint rather than truncated", and "The engine tries an automatic checkpoint after a commit that leaves the log at 1,000 frames or more, so with 1,024-byte pages and steady small puts a checkpoint, with its writes and syncs, runs inside a put about once for each MiB written; a reader that holds a snapshot can make it stop short and run again at later commits." | The threshold is the handle's own, 1,000 frames, and the handle's pass runs where the engine's did, behind the put's commit, or one put that writes later, a put that samples the length after the crossing. A reader behind the log's end holds the whole pass back, where it made the engine's stop short; the log's file then grows to the bound and one transaction's frames for each handle that writes, and at the bound a whole truncating pass empties it, while a held-back one refuses the put. The lock is held through each pass. |
| `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md` 124 to 129: "A busy step can have written the file. A pass that copies any frame syncs the log first, and it syncs the file only where its copy reaches the log's live end. Beside a reader at the log's end the engine copies every frame and syncs the file under both locks, and then answers busy at the log's restart. Beside a writer the pass falls back to a passive one under the checkpoint lock alone: it copies and syncs the file wherever it reaches the log's end, and ends short, with the file unsynced, where a reader's mark or a commit stops it." | Beside a writer, and beside a reader behind the log's end, a busy step has copied no frame. Beside a reader at the log's end it has copied every frame behind the file's sync. |
| The same entry, 28: "The step sets no setting of the connection, except that a failure of the step or of that sync that quarantines the handle turns the connection's checkpoint on close off", and 81 to 83, of the busy timeout: "It reads that timeout from the connection with `PRAGMA busy_timeout` behind each such answer, keeps it nowhere and sets none" | The function installs a busy handler for the length of its statement, reads the timeout ahead of it, sets it back behind it and reads it once more; it sets no other setting, and the exception for a failure that quarantines stands. An adopted connection keeps its own timeout, and a zero timeout gives the answer after one run of the statement. |
| The same entry, 70 to 72: "For these the engine calls the connection's busy handler, so the statement waits as long as the connection's busy timeout allows (5 seconds on a connection the store opens itself, the caller's on an adopted one) and then answers busy 1 with the log's frame counts." | The engine calls the function's handler, which waits as long as that timeout allows. Behind a reader at the log's end the answer is busy 1 with the log's frame counts; behind a reader behind the log's end or a writer it is the engine's interrupt, or busy 1 where the reader holds slot 0; the function reads both as held back. |
| The same entry, 134 to 136: "That covers an engine error of the statement that is not busy (an interrupt, an error of the checkpoint's own writes or syncs, a statement that an authorizer denies), at the statement's row or at the step that ends the statement", and 138 to 140: "The handle then quarantines though the checkpoint has run, with the mark unset and the checkpoint on close off." | An interrupt of the checkpoint statement, at its row or behind it, reads as held back: the step is busy and the handle usable, and where its row read 0, 0 and 0 the log is empty and the next first use reads no byte there and syncs the log. A held-back step releases the connection's unpinned cached pages through `sqlite3_db_release_memory`, as a whole one does, so the next put's probe reads the current committed view behind such a truncation. An interrupt of the function's read of the busy timeout, the step's first statement now, is an engine error and quarantines, as one of the reading behind a commit does. The other errors quarantine as the entry has them. |
| The same entry, 189 to 191: "Behind an accepted checkpoint the handle makes one more call of the engine, `sqlite3_db_release_memory`, which walks the connection's cache and frees each page no statement holds; ... It runs once a compartment a handle." | The release also runs behind a held-back step and behind an engine error of class busy at the step, so it runs again on each retried first put while the first use stays owed, beside a reader behind the log's end among others; on a shared cache it frees the unpinned pages of the siblings too. |
| The same entry, 109 to 115: "`PRAGMA busy_timeout` answers 0 for a connection that carries a busy handler of the caller's own; on such a connection the engine's waits follow that handler and the wait at a peer's checkpoint ends at once", and "so the step can hold the handle's lock for about twice the busy timeout in its waits"; 185 to 188, "for up to about twice the connection's busy timeout in its waits" | A busy handler of the caller's own is removed at the handle's first pass, the step's among them, and the function's handler decides the waits from then on. The function bounds the handler's waits and the runs at a peer's checkpoint by one start, so the step holds the handle's lock for about the busy timeout in its waits, beside the copy and its syncs, and a first put of a new payload can wait the timeout once more at its `BEGIN IMMEDIATE`. |
| The same entry, 151 to 152 and 155 to 156: "On an adopted connection the step runs the checkpoint statement and, behind each answer of a peer's checkpoint, a read of the busy timeout", and "the caller's busy timeout or busy handler decides the waits" | On an adopted connection the step reads the busy timeout ahead of the checkpoint statement and once more behind its restore, and the caller's busy timeout decides the waits. |
| The same entry, 255 to 257, its third limit: "A busy step's pass, passive beside a writer or stopped at a reader's mark, is one more pass that can end before the log's live end." | That sentence leaves: a busy step's pass moves no mark short of the log's end. The rest of that limit stands. |
| The same entry, 290 to 293: "and not by a busy handler of the adapter's own that interrupts a held-back checkpoint before it copies, as the intake spool has one: that handler would be set and restored on the caller's connection, and it does not stop the copy beside a reader at the log's end" | This entry takes that handler, for the early pass and not for that entry's first limit, which stands. It is set and restored on the caller's connection, at the cost of the last change for a caller above. The copy beside a reader at the log's end is whole, behind the file's sync. |

Two sentences of the package 1 specification read with the rule and keep their bytes. "Decision 6 holds for puts,
with two results of its own: an engine error from `COMMIT` is `OutcomeUnknown`, and a failed sync while building is
`Unavailable`; both quarantine" (#19:158) gains a third result, an engine error of a handle's pass behind a commit
that passed, which is `OutcomeUnknown` and quarantines, as the published pairing of the two stores has it for a
failed sync inside `COMMIT`, "The record store reports that as `Unavailable`, the blob store as `OutcomeUnknown`"
(#19:136; `38-after-a-failed-sync-inside-commit.md` 4 to 6). The catalog's B3.2, "it never retries; a guard refusal
or a busy start does not quarantine" (#19:250), reads as the table's row for `38-the-quarantine-and-its-results.md` 4 to 5 and 10 has it.

The caller's three arms of `192-a-writer-stores-the-two-connections-and-their-manifests.md` read the new step as
follows, and that entry keeps its bytes. A fault at `copy the compartment's log` takes the arm "A compartment",
whether the put answered `OutcomeUnknown` behind a commit, whose payload's commit stands, or `Unavailable` at the
bound, which wrote no payload: either way the pages that the failed pass copied and synced are in doubt, and a
reopen, a later pass that is whole or a repeated put's `Ok` shows no sync of them. A pass held back at the bound,
`copy the compartment's log failed: busy error` with `fault()` none, takes the arm "No fault" where contention
caused it: a repeat after the reader or the writer leaves completes. On an adopted connection that carries a
cancelling progress handler of the caller's own, an unset fault does not show that no sync failed.

The forms weighed. A truncating checkpoint at the threshold would save the reading and pay a truncation and a new
allocation of the log for each 1,000 frames; it was not measured and is not taken. The spool drops the answer of its
threshold checkpoint, where a failed sync of the main file stays unseen until the log is full; here the answer is
read, so the failure reaches the caller of the put behind which it happened, but where a caller's progress handler turns it into an interrupt. The spool has no bound short of the
engine's index limit; here the bound is 256 MiB of the log's file. A flag that the handler sets would tell the
function's own interrupt from another's; a build of it ran green as well, with one more case to tell the two apart,
and the three stores then would read an interrupt differently.
