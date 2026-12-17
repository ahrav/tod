# An open that finds no live connection empties a log that holds bytes
Area: Intake spool

`IntakeSpool::open` makes the commits of a log it finds durable before it returns, within the limits below, where
no engine connection held the file. Two opens run that step. The first is a first handle's open, which holds the
spool directory's lock exclusively, so that no other handle of the spool lives. The second is an open under the
shared lock whose check passed beside a log that held bytes, by the check's own read of the log's length: beside
such a log the check reads in the engine's exclusive locking mode and passes only where no connection holds the
file, so the kept connection of that open is the first on the file and rebuilds the log's index from the log. The
shared lock alone shows nothing here, since a handle takes the directory's lock ahead of its connection and
releases it behind it. A joining open, whose check answered busy beside a live handle's connection, runs no step,
and neither does an open under the shared lock whose check passed beside a log of no bytes, which is the ordinary
open beside an idle handle. `create` runs no step: its layout's commit is synced by the engine, and it reaches
`admit` through `adopt`, as the joining open does, and `adopt` passes no step. Where the spool's lock file cannot
be used, a first handle keeps the directory's lock exclusive for its life, and its open runs the step the same.

The step reads the log's entry by its name with no link followed and refuses an entry that is no regular file
or has a second hard link, at "find the spool's log as a regular file" with code 0, as the three earlier calls
to `sound` do. This is the last metadata read before the standard library's open, which follows a
link. Where no entry stands at the step, the step refuses at the same step with code 0 where an entry stood ahead
of the kept connection's first read or the open's check read the log with bytes, and otherwise, where a first
handle's open found no entry ahead of that read, it ends with no statement, no lock of the engine and no sync, as
the earlier reads admit an absent log: a file that the engine keeps in its rollback journal mode has no log, and
its open makes the step's two metadata reads and no more. It opens the log read-only by its name, reads at most
one byte at offset 0 through that descriptor and decides by that read. Beside a byte it runs one truncating
checkpoint, `PRAGMA main.wal_checkpoint(TRUNCATE)`, through the spool's checkpoint function in its patient form,
and where that function answers complete it syncs the log through the same descriptor, which makes the
truncation durable, and closes it. Beside no byte, a first handle's open syncs that descriptor where an entry
stood at the log's name ahead of the kept connection's first read, which makes an absent log, since a log of no
bytes does not show that its truncation is durable; where that read made the entry, the step ends with no
statement, no lock of the engine and no sync. An open under the shared lock ends the step the same way beside no
byte, also where a log that its check read with bytes was emptied before the step, since it syncs no entry of 0
bytes (limit 3). The loss that the sync of an empty entry closes needs three faults: an earlier failed sync that
left frames of the log unwritten, an open whose step truncated the log and ended ahead of a passing sync of the
emptied log (killed there, or refused there by a failed sync of that log or by a busy timeout that cannot be set
or read back behind the truncation), and a power loss ahead of the log's next sync, behind which the old log
stands again in front of a newer file.

The read of one byte through the descriptor stands in place of a metadata read of the log's length, by the lead's
ruling for this lane, which carries ruling 14 of cycle 38 for the steps of the three stores. On XFS a buffered
read waits for a truncation in flight, so the sync behind the read covers it, where a metadata read of the length
can see the new length ahead of the truncation's commit. The rule rests on a reading of the kernel's source and on
one measurement of an outside seat on XFS under Linux 6.18, in which the read of one byte saw the old log in 0 of
20 runs and the length read in 20 of 20. A failed open or read of the log answers as a failed sync of the log
does. Issue 278 words the decision by the length in three sentences that this ruling replaces: "An entry of 0
bytes that this open's first read made ends the step" and "its branch under the shared lock whose check passed,
where the log holds bytes behind the kept connection's first read" (Scope item 1), and "A first handle's open
makes two metadata reads more beside an absent log" (Scope item 4). The step reads the entry by its name for its
kind and its links, as Scope item 1 has it, and decides that the log holds no bytes by the read of one byte, so a
first handle's open beside an absent log makes two metadata reads, one open and one read of one byte more where
its kept connection's first read makes the log, and the two metadata reads alone where the log stays absent. The
open under the shared lock keeps the check's own metadata read of the length, read before the kept connection
opens, and adds no read: it owes the step where its check passed beside a log that held bytes, since that pass is
what
shows that no engine connection held the file.

The step stands behind the kept connection's own check of the file, the registration of its size function, the
setting of `synchronous=FULL` and the directory's sync, and ahead of the lock's change to shared, for three
reasons. Behind the checks, a spool that the checks refuse keeps its file's and its log's bytes, as the landed
entries have it. Behind the directory's sync, an open that the sync refuses has run no step, and it leaves a file
and a log that holds frames as it found them, as
`67-a-failed-directory-sync-takes-away-the-empty-log-that-open-m.md` states in lines 12 to 14 and its landed case
holds; where the log holds no bytes, that entry lets the refused open's close remove it and, in a join, fold a
peer's later commit into the file. The step makes and removes no name, so the directory's sync covers nothing of
it. Ahead of the
lock's change and of the handle's return, no read, append or acknowledgement is answered before it, and under the
exclusive lock no other handle of the spool exists while it runs. The step runs while the close checkpoint is
held, so a refused open closes with the log as the step left it, and it keeps the connection's settings as the
checkpoint function leaves them: the busy timeout it held, the engine's timeout handler and no pending
interrupt. The log's syncs run through the function that the open's private body already takes for the
directory's sync, so a unit case records each call of them, and no seam is added.

A sync of the log alone, which issue 53 names in OQ4, covers nothing where an earlier sync of the same pages
failed, since the kernel can have marked them clean: the commits that a new handle reads, and the commits it
makes behind them, then stand behind frames that never reached the disk. A sync of the file alone is not enough
either. A checkpoint copies the frames into the file and syncs it, but a checkpoint with no truncation leaves the
log's older prefix in front of the file's newer pages: behind a power loss the engine replays that prefix over
them and hides the later commits again, which the unit cases' image of a power loss showed on this layout. So the
step truncates the log and syncs the emptied log. In SQLite 3.54.1 the engine does not sync the log it truncated
(`sqlite3.c` 69338), so the step does. For the truncating mode the engine answers with no busy lock where every
frame is copied, the log's restart took its locks, the index's header is started again with no frame and the log
is truncated to no bytes (69315 to 69338); a failed truncation is the statement's error. Complete is enough, and
the step reads no further column. Where frames were uncopied, the statement synced the log, copied them and
synced the file through the kept connection's descriptor before the engine stored the copied count (69231, 69256
to 69291). The engine opens every file but the main file with methods that lock nothing and takes its locks on
the main file and on the index, so the close of the step's descriptor drops no lock of the engine.

The checkpoint waits as long as the kept connection's busy timeout allows, 5 seconds on a connection the spool
opens. Where it then answers held back, the open answers `Failed` at "empty the spool's log" with the engine's
busy code 5 and returns no handle; the kept connection closes with the close checkpoint held, the log keeps its
bytes, and the next open whose check passes finds them and runs the step again. A busy step has acknowledged
nothing. Beside a writer, and beside a reader behind the log's end, the handler interrupts the connection before
a frame is copied, as the engine's source reads and entry 161 has it, so the file's and the log's bytes stay as
they were. Beside a reader at the log's end the engine copies every frame and syncs the file before the restart is
held back, so the log keeps its bytes and the file has changed. A checkpoint of another connection holds the
engine's checkpoint lock, for which the engine calls no handler, and the function answers held back at once, as it
does where it cannot install its handler. No loop waits for a peer's checkpoint: an open that runs the step met no
connection at its check. Under the exclusive lock the step is busy only where another SQLite client begins a
transaction between the check and the step, which the crate's contract shuts out; under the shared lock the
opening lock `spool.lock` keeps a second opener out, and no handle opens a second connection. Every other failure
refuses the open and closes the kept connection with the close checkpoint held: another
engine error of the statement, a statement that an authorizer denies among them, at "empty the spool's log" with
the engine's code; a failed open, read or sync of the log, the empty entry's among them, at "sync the spool's
log" with the system's code; a busy timeout that cannot be read or set back around the checkpoint at "set the
busy timeout"; and a failed read of the log's entry at "read the spool's metadata" with the system's code. The
copy needs room on the volume for the file's growth: on a full volume the checkpoint answers the engine's code
at "empty the spool's log", the log keeps its bytes, and the next open whose check passes runs the step again
once room exists. An open can also refuse earlier, at the kept connection's check, where the log's index needs
room on the volume that it cannot get, as on the base.

What changes for a caller. An open that runs the step beside a log that holds bytes copies into the file the
newest frame of each page that the recovered log's committed frames hold, whether or not the file holds that page
already, since the rebuilt index starts the copied count at 0, truncates the log and syncs it before it returns.
The handle's threshold of 1,000 frames is the length that a write checks ahead of itself, so the recovered log
holds that threshold and the frames of the last write where each threshold checkpoint completed, more where one
large commit passed it or a reader or writer held a threshold checkpoint back, and at most the spool's frame
bound. The open pays that copy and up to three syncs beyond the landed ones: the engine's of the log and of the
file where the recovered log holds a committed frame, and the step's of the emptied log. Where the
recovered log holds a committed frame, the checkpoint syncs the engine's log, and the engine's one unchecked
attempt to sync the directory, which follows the first sync of a log that a connection opened, moves from the
handle's first commit into that open, behind the spool's own checked sync; beside a log that holds no committed
frame it stays with the first write's sync of the log's new header. The first write behind a step that emptied
the log, an append or an acknowledgement that moves a cursor, writes a new header of the log and syncs it ahead of
its frames, on the workspace's Linux build of the engine's default Unix file methods, whose files lack the
sequential capability, at `synchronous=FULL`: one sync more than that write makes beside a recovered log that it
extends.
`open` has two new answers, `Failed` at "empty the spool's log" with code 5 for a busy step or with another
engine code, and `Failed` at "sync the spool's log" with the system's code. A first handle's open can wait up to
the kept connection's busy timeout at the step's checkpoint and then pays the copy, the truncation and the
syncs, which no timeout bounds. With a usable lock file both opens that run the step hold `spool.lock`
exclusively for that time, a first handle's open with the directory's lock exclusive and an open under the shared
lock with it shared, and another opener waits at `spool.lock` and gives up after its own 5 seconds; without a
usable lock file a first handle holds the directory's lock alone, exclusively, and another opener waits there.
Behind such an open the log starts at no bytes, so a reader that begins behind the open pins no frame of an
earlier writer. `create`, and an open whose check answered busy, make the calls, take the locks and run the syncs
that they made before. An open under the shared lock whose check passed beside a log of no bytes makes no call
more. A first handle's open beside an absent log makes two metadata reads, one open and one read of one byte of
the log more where its kept connection's first read makes the log, and the two metadata reads alone where the log
stays absent, as in the rollback journal mode; beside an empty entry that stood before it, it makes the same two
reads, the open and the read, and one sync of that entry.

Two landed cases are edited. Each planted a delivery's commit in the log ahead of the open, so that a reader that
starts behind the open pins a frame and holds back the truncating checkpoint of a write that finds the log full;
the step empties that log at the open, the reader pins nothing, and the write goes through where the case expects
`LOG_FULL`. In the edited form the delivery is appended through the opened handle, behind the open, and from the
reader on every line and every figure of both cases stands as it was.

- `a_write_that_could_carry_the_log_past_the_bound_is_refused_before_it_writes`, with its body `log_room`,
  observes that an append and an acknowledgement at the frame bound, and one frame short of a write's room, answer
  `LOG_FULL`, keep the log's length and move no position, that writes that fit pass, and that a log at the bound
  opens. Its fixture closes the laid spool with the close checkpoint held and no delivery, through the new helper
  `laid_log`, so the log that the open meets at the bound holds the layout's commit, and `log_room` appends the
  delivery through the handle behind `open`. "A log at the bound opens" stands with the same line.
- `a_full_log_is_truncated_and_the_write_goes_through_beside_an_idle_handle` observes that beside a reader's
  snapshot a write at a full log answers `LOG_FULL`, and that behind the reader's end the write truncates the log
  and goes through while an idle handle stays open. Its fixture plants no delivery, and the first opened handle
  appends it ahead of the log's lengthening.

`a_failed_sync_on_a_first_open_takes_the_log_it_made_away`, which observes that a first open whose directory sync
fails keeps the file and a log that holds frames byte for byte, would turn red with the step ahead of the
directory's sync; it stays unedited and green by the step's place.

What stays.

1. **The file ahead of the log.** A power loss, or a kill inside the step followed by a reboot of the host,
   between the checkpoint's first write to the file and the sync of the emptied log, beside a log some of whose
   frames an earlier failed sync left unwritten, so that the engine's sync of the log ahead of the copy passes
   without writing them, can leave the lost commits gone again or, where a lost commit grew the file, the spool
   unreadable until a restore. The deployment keeps no copy of a store. The open that runs the step has returned
   no handle by then, and a later open that finds the emptied entry syncs it before it returns one. Where the step
   ends in one call, that window is the inside of the call. A step that is busy beside a reader at the log's end
   leaves that state standing until a later open empties the log, and a spool that is not opened again leaves it
   so. The landed build has this exposure from the handle's own checkpoint of a recovered log, at the threshold of
   1,000 frames or at a full log, and has none while that log stays below the threshold; beside such a log the
   step is worse than the landed build, since it brings the copy forward to the open. A frame that the page cache
   dropped behind the failed sync is copied unchecked, since the step checks no frame: the engine checks a frame's
   checksum when it rebuilds the index and not again when it copies the frame. Beside the two outcomes above, the
   replay of an older prefix over a file that holds later pages reverts the pages that the prefix holds alone,
   which can leave a state that no commit made and that the open's checks do not detect, such as an
   acknowledgement's deleted rows beside its cursor's older value. The file stays ahead of the log, with the
   exposure above, behind every refusal between the checkpoint's first write and a passing sync of the emptied
   log: the busy step beside a reader at the log's end, an engine error inside or behind the copy (a failed
   write, sync or truncation), a busy timeout that cannot be set or read back behind the truncation, and a failed
   sync of the emptied log. It stands until a later open's step ends with a passing sync of the log, which for an
   emptied entry rests on the premise that limit 8 names; a failed sync of the file leaves its pages uncertain,
   and the later open copies again the frames that its rebuilt index holds. The landed build has the same exposure
   at a handle's clean close, which checkpoints a recovered log and removes it by an unlink that the close does not
   sync: below the threshold the landed build's exposure opens at that close and lasts until a later open's
   directory sync, and the step is worse beside a handle that never closes cleanly.
2. **A live handle that dies beside a joining open.** A joining open runs no step, and neither does an open under
   the shared lock whose check passed beside a log of no bytes. Where the live handle's connection is the last on
   the file's index and ends without a clean close (its process killed, or its close checkpoint failed under a
   lasting sync fault) between such an open's check, or its check's read of the log's length, and its first read
   of the file, behind a commit whose frames it wrote in full and whose sync had not passed, the open's connection
   is the first on the file and rebuilds the index with that commit in it, as it does for an index rebuilt while
   other connections live, by a writer killed inside its write of the index's header.
3. **An empty entry under the shared lock.** An open under the shared lock syncs no entry of 0 bytes. Where a step
   under the shared lock was killed or refused between its truncation and a passing sync of the emptied log and
   the other holder of that lock still holds it, the next open returns a handle in front of a truncation that no
   sync of an open covers; under the exclusive lock the next open syncs the entry.
4. **Another SQLite client.** The crate's contract shuts out a client that is no spool handle. Beside an absent or
   empty log the check takes no lock of the engine, so such a client is not seen there, and a commit it makes at a
   lower sync level, or frames it leaves, stand outside what the step establishes.
5. **The evidence.** The cases record the spool's own syncs through the open's sync function, the directory's
   and the step's of the log, with the file and the point of each call; the engine's syncs of the log and of the
   file inside the checkpoint are not recorded and rest on the reading of `sqlite3.c`. No case observes what a
   sync makes durable, a page that the kernel marked clean or a power loss; a device that fails a sync under the
   real engine would, and the crate has none.
6. **A premise.** The step syncs the log through a descriptor opened read-only. That such a sync makes the
   truncation durable on Linux rests on the system's contract for `fsync`, which flushes the file's data and its
   metadata and asks for no write access (https://man7.org/linux/man-pages/man2/fsync.2.html); the cases show the
   call's passing answer and no more. This sync is the barrier for the truncation alone: the verdict on the copied
   pages is the engine's sync of the file through the descriptor that wrote them.
7. **The open by name.** The step reads the log's entry and then opens the log by its name, in two acts, so an
   entry replaced between them reaches the open. The landed precondition rules that out: this crate's handles
   alone make or replace entries in the spool's directory.
8. **A failed sync of the log.** The open answers `Failed` at "sync the spool's log" and returns no handle, and a
   later open of a first handle that finds an entry of 0 bytes issues another sync of it through a new descriptor
   before it returns one (under the shared lock limit 3 holds). That this sync's pass makes the truncation
   durable, here and behind a failed truncation that left the entry at 0 bytes, rests on a premise beyond limit 6
   that no case observes, that the file system behind a failed sync or truncation keeps the change of size for a
   later sync to write or stops, so that the later sync fails too; limit 1 stands until such a sync passes.
9. **A later cycle's write of the log.** A later cycle of the stores has the spool's first open write the log again
   and sync it ahead of its checkpoint, by the decision panel's ruling of 16 December on an outside seat's
   finding; this ticket builds the step without it, and a finding on a power loss inside the step's copy is that
   cycle's work.

The landed sentences that this entry narrows, at commit `1ef15d9`, keep their bytes and read as follows.

- `67-the-spool-takes-six-file-rules.md` 65 to 66: "A log sync before a handle's first read closes that window,
  and it waits on the specification's Deferred list." An open whose check passed closes that window by a
  truncating checkpoint and a sync of the emptied log, before the handle's first read. A sync of the log alone
  would cover nothing where an earlier sync of the same pages failed.
- The same entry, 42 to 43: "The constructor holds the engine's close checkpoint off through its checks, so a
  refused file keeps its bytes and the frames of a log that a killed writer left."; and
  `67-the-kept-connection-checks-the-file-again.md` 8 to 9: "the held checkpoint leaves a refused file's log as
  it found it". Both hold for a file that the checks refuse. An open that is refused at the step keeps the log's
  frames where the checkpoint copied none, as behind a denied statement or a busy-timeout read that fails ahead of
  it; beside a reader at the log's end it has copied them into the file, an engine error behind the copy can have
  written the file, and a failed sync of the emptied log, or a busy timeout that cannot be set or read back behind
  a complete truncation, leaves the log truncated.
- `67-a-failed-directory-sync-takes-away-the-empty-log-that-open-m.md` 20 to 22: "A first open keeps the
  directory's lock exclusive from its check through the kept connection's first read, which makes the log, and
  through the checked sync, and `adopt` turns the lock shared only once that sync has passed". It keeps the lock
  exclusive through the step as well, which stands between that sync and the turn.
- `183-the-spool-s-open-refuses-a-log-or-an-index-with-a-second-har.md` 5 to 8, the three places at which `open`
  checks the entry's type and link count. The step makes the fourth such check, with the same answer. It is the
  fifth metadata read of the log entry: the exclusive path also checks whether the entry stood before `kept`,
  and the shared path checks for its presence in `joined`.
- `161-every-checkpoint-a-handle-runs-copies-every-frame-or-none.md` 15: "Two checkpoints of the handle's own.",
  and 28 to 30: "The function that runs a call on the handle's connection drives the write, the reading and both
  checkpoints". There are three: an open whose check passed runs a truncating checkpoint beside a log that holds
  bytes, through the same checkpoint function, driven by the open's body.
- The same entry, 38 to 40: "At the threshold it gives up at its first call; at a full log it gives up once the
  connection's busy timeout has passed"; and 55 to 63, the answers at the threshold and at a full log. The open's
  step uses the form of the full log. At the open: complete, the log is synced and the open goes on; held back,
  `Failed` at "empty the spool's log" with code 5 and no handle; failed, the engine's code at that step and no
  handle.

These stand: the title of `161-every-checkpoint-a-handle-runs-copies-every-frame-or-none.md`, that every
checkpoint a handle runs copies every frame or none, with its own exception of a reader at the log's end;
`67-a-failed-directory-sync-takes-away-the-empty-log-that-open-m.md` 12 to 14, that a refused open at the
directory's sync changes neither the file nor a log that holds frames; `67-the-spool-takes-six-file-rules.md` 11
to 13, that `open` reads its file's identity "before any statement that writes", since the step is the open's
first statement that writes and stands behind those reads; and
`67-validate-the-first-handle-without-changing-a-refused-directo.md`, for the validation, which the step follows.

Issue 53's sentences keep their bytes and read with the step as follows. The named limit (#53:274) and OQ4
(#53:282) name the window that the step closes within the limits above, by a step stronger than the sync of the
log that OQ4 names. File rule 3 (#53:104), that `open` reads the application id and the layout number "before
any statement that writes", holds. P2-DURABLE (#53:198) speaks of a kill and stays as it is; the step serves it
beyond its words.

The rustdoc of `open` keeps its landed wording. The comment check of the builders refused each wording of the
step's paragraph, its answers and its first limit that this ticket's builder put to it, and the lead's rule for
that check leaves a comment at its base wording after three refused wordings, and a request to the lead names
it; this entry holds the step's rules, its answers and its limits in their place.
