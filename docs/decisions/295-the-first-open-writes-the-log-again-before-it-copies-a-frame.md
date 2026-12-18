# The first open writes the log again before it copies a frame
Area: Intake spool

Beside a log that holds bytes, the step that `278-an-open-that-finds-no-live-connection-empties-a-log-that-hol.md`
gives `IntakeSpool::open` now writes the log again and syncs it before its checkpoint copies a frame. The step
runs, as that entry states, at a first handle's open and at an open under the shared lock whose check passed
beside a log that held bytes. Its function `empty_log` opens the log by its name for reading and writing through
the standard library, behind the check of the entry's kind and links that entry 278 gives it, compares the opened
file's device and inode with the entry it checked, and reads one byte at offset 0 as before. Where that byte reads
back, its new function `rewrite` does four things in this order:

1. It reads the log's frame count with `PRAGMA main.wal_checkpoint(NOOP)`, which copies nothing, and the page size
   with `PRAGMA main.page_size`. Where the index's header reads whole the reading takes no checkpoint lock; where
   the engine must rebuild the index it tries the write lock and the checkpoint locks, and contention there gives
   the busy row that "What the step answers" names. The bytes to write are the log's header and that many frames:
   32 bytes and, for each frame, 24 bytes and one page.
2. It runs `BEGIN IMMEDIATE` on the kept connection, which takes the engine's write lock under the connection's
   busy timeout.
3. It reads those bytes through its descriptor in pieces of at most 1 MiB and writes each piece back at its own
   offset, then syncs the log through the function that takes the open's other syncs. The size of a piece is
   the lesser of the length left and 1 MiB on every target. Where the reading counts
   frames, a read that meets the end of the file before the last counted frame refuses the open at "sync the
   spool's log" with code 0, ahead of the log's sync and of the checkpoint, so no frame is copied; where it
   counts none, a read that meets the end of the file ends the write there.
4. It runs `ROLLBACK` on every path behind the `BEGIN IMMEDIATE`.

Only then does the step run its truncating checkpoint through the spool's checkpoint function and sync the
emptied log, as entry 278 has them. The code judges no frame and holds no checksum. The step's reading of the
log's emptiness, one byte through the descriptor, is entry 278's and does not change.

## The loss this ends

Behind one failed sync of its log, an intake spool that is opened again could stop opening, with every delivery
it had accepted. An append's sync of the log fails, the append answers its error, and the kernel holds the failed
pages clean: they stand in its cache and not on the device. The process ends with the log in place, since the
close inside the failed call did not remove it while the device still failed or another connection held the
file. The next first open admits the log's frames from the cache, and its step copies them into `spool.db`. The
engine syncs the log ahead of that copy; the sync passes and writes nothing, since no page is dirty, and until the
file's sync the device holds no log that could repair a partial copy. A power loss inside the copy then leaves a
spool file whose open answers `Failed` at its first read. The same follows with no power loss where the opening
process ends inside the copy and the kernel then drops the log's clean pages, under memory pressure or at a
remount. The lost deliveries are earlier accepted ones, not the failed append's.

A write of the same bytes marks the log's pages dirty, so a passing sync behind it writes them, whatever an earlier
failed sync left of them, where those pages still stand in the cache at the write's read and the file system
writes the rewritten blocks; the runs on XFS below read every
acknowledged item after a remount on a failing device, with no power cut. The
checkpoint behind that sync then copies frames that the device holds as the write read them from the cache. Limits
2 and 4 below state where that fails: ext4's default mount, and a clean page that the kernel dropped before the
write read it.

## Why the frame count and the lock

The frame count is the reading's, taken ahead of the lock: a frame that another connection appends behind the
reading stands behind that connection's own commit and its sync. Writing the header and the counted frames bounds
the write by the checkpoint's frame range, which holds every frame of a page that several commits wrote, where the
checkpoint copies the newest of them; three landed cases of the crate plant a log at the engine's frame bound, far
longer than its frames, and a write to the file's length would write the whole planted length. The write lock
keeps a writer
from starting the log again under the write, which would put new frames where old bytes are written back, and it
keeps out a checkpoint that restarts or truncates the log, since those hold the write lock too. Under the
directory's exclusive lock no other handle of the spool lives. Under the shared lock the opening lock `spool.lock`
keeps another opener out while the step runs, and the passed check shows that no connection held the file; the
write lock orders the step with any writer that reaches the file all the same. The lock is released ahead
of the checkpoint, which takes it again. The sync goes through the open's sync function, so a unit case observes
it with the log's length, as case 7 of issue 278 observes the step's other sync. The engine keeps its record locks
on the spool's file and on the index, so the close of the step's descriptor of the log drops none of them. An
entry replaced between the step's check and its open is opened, following a link, and closed at the refusal, and
that close ends the process's record locks on the file it opened, which can be a file the engine holds; the
crate's contract that its handles alone make or replace entries in the spool's directory shuts that out.

## What the step answers

A busy `BEGIN IMMEDIATE` is the step's busy answer, `Failed` at "empty the spool's log" with code 5, with the
spool usable and no byte written, and so is a reading that answers busy or a negative frame count, as the engine's
reading does where it cannot read the index's header (the row 1, -1, -1); no case of the crate makes that
reading, and the step reads such a row as busy whether or not a lock was contended. A reading of 0 frames with no
busy flag means that the engine's index counts no committed frame, whatever the file's length (a header alone,
fewer than 32 bytes, or frames with no commit); the step then writes back at most the first 32 bytes, stopping
at the end of the file, and goes on. An engine error of the reading, of the page size, of
a `BEGIN IMMEDIATE` that is not busy or of the `ROLLBACK` is `Failed` at "empty the spool's log" with the
engine's code. A failed open, metadata read, read, write or sync of the log is `Failed` at "sync the spool's log"
with the system's code, as a failed sync of the emptied log is. Behind a successful `BEGIN IMMEDIATE` the
`ROLLBACK` runs after a failed read, write or first sync, and where the `ROLLBACK` fails too the log's error is
the answer; a failure ahead of `BEGIN IMMEDIATE`, or the sync of the emptied log, has no `ROLLBACK` behind it. A
descriptor whose file differs, by device and inode, from the entry the step checked, or that has a second name
by then, is `Failed` at "find the spool's log as a regular file" with code 0, before any byte is read or
written. Each returns no handle and closes the kept connection with the close checkpoint held, as entry
278's failures of the step do. A failed step of the open returns no handle, so no close copies a frame of the log
behind it: on a device that still fails at the second open, an outside seat's row read the open refused, nothing
acknowledged and 0 of 2 cuts losing, in each of two runs.

## What changes for a caller

- A first handle's open, and an open under the shared lock whose check passed, beside a log that holds bytes
  writes that log again and syncs it ahead of its checkpoint. The ticket's build, measured outside the
  repository, took a median of 7.2 ms for a first open beside a log of 63 frames where the step alone took 4.0 ms,
  and 18.1 ms beside 765 frames where it took 13.1 ms (7 runs each, load average 2 to 3 on 8 cores); the outside
  harness's author measured 3 to 7 ms more at a record store's open. This entry's builder did not measure it
  again. None of the six measures runs the step: the benches of `burst_intake` and `oldest_pending_age` create
  their spool and open none beside a log that holds bytes, so the measure gate's reading is no reading of this
  cost.
- The step's cost grows with the frame count: the write reads and writes back at most 32 bytes and, for each
  counted frame, 24 bytes and one page, whether or not a later frame wrote the same page again; the sync behind
  it syncs the log's file, whatever that write's range. The open holds the
  directory's lock and, where it stands, `spool.lock`, and holds the engine's write lock through the write and its
  sync. A log can hold up to the spool's frame bound. No first open beside more than 765 frames was timed, and
  another opener meets the opening locks for as long as the step runs.
- An open whose step answers busy at `BEGIN IMMEDIATE` has written nothing. One whose step answers busy at its
  checkpoint has written and synced the log by then, and has copied what entry 278 states for that answer. The
  step can wait up to the kept connection's busy timeout twice, at `BEGIN IMMEDIATE` and at its checkpoint.
- The open writes to the log's file through a descriptor of its own, opened for reading and writing. The bytes
  it writes are the bytes it read, under the engine's write lock.

## The evidence

Unit cases of the crate hold the order and the write. `a_first_open_writes_the_log_again_under_the_write_lock_ahead_of_its_checkpoint`
plants a log of 1,308 frames in six pieces, more than the 1,000 frames at which a handle checkpoints its own log
and the frames of one delivery of the largest size, with 65,560 bytes of zeros past its last frame (one frame of
the largest page) that the engine counts as no frame, and records, through an authorizer on the kept connection and the open's sync function, the
reading, `BEGIN`, the log's sync at its full length with the write lock held, as a second connection's
`BEGIN IMMEDIATE` answers busy there, `ROLLBACK`, the truncating statement and the emptied log's sync, in that
order. In the crate's test build `rewrite` reads and writes through a trait that records each completed positioned
call: from the reading to the log's first sync the record holds `BEGIN` and then each piece of the header and the
counted frames, at most 1 MiB, read and written back at its own offset, and nothing of the zeros past them, and
at that sync the log holds the bytes it held ahead of the open.
Case 7 of issue 278, `the_step_runs_behind_the_directory_sync_under_the_exclusive_lock_and_syncs_the_emptied_log`,
sets the log's modification time to a fixed instant in the past ahead of the open and records at the log's sync
at its full length whether that time has moved; its failing leg fails that first sync and reads a refused open
that keeps the log's length and ran no checkpoint. In a scratch copy, on this ticket's host, the build of issue
278's step turned both cases red, a build that syncs the log ahead of the checkpoint without writing it turned
both cases red, and builds that write and sync with no `BEGIN IMMEDIATE` around them, take a deferred `BEGIN`, write
the header alone, take the reading's third column for the frame count or stop behind the first piece turned the
first case red. The review lane added cases: each of the reading, the page size, `BEGIN IMMEDIATE` and
`ROLLBACK` denied, and the log's first sync failed, refuses the open with the answer above, the `ROLLBACK`
recorded behind a failed sync, and no checkpoint; a writer that takes the write lock between the `ROLLBACK` and
the checkpoint holds the checkpoint back with code 5 and the file's and the log's bytes unchanged; a link or a
second name of another file, another file or an empty file moved to the log's name, or a second name of the log
itself, put behind the step's check, refuses the open at the entry with the file the step did not take unchanged;
and a log of 31 bytes, whose read meets the end of the file with no frame counted, is emptied, its time moved by
the write ahead of its first sync; a log cut short of its counted frames between the reading and the write lock
refuses the open at "sync the spool's log" with code 0, with the spool file's bytes unchanged and no checkpoint
run. A direct case of `rewrite` on a spool of 8,192-byte pages writes the counted frames and not the zeros
past them, and answers code 9 at "sync the spool's log" for a descriptor that refuses reads or writes and code 5
for a reading with no frame count, with no sync and no open transaction behind each. A row that fails the log's
sync and denies the `ROLLBACK` answers the log's error.
The busy case's writer leg also shows that the log's modification time stays where the case set it. The `rewrite`
function and `empty_log` carry no doc comment: the builders' comment check refused three wordings of each, and
this entry states what they do.

The lane's probe, a session that built none of the change, planted 73 defects in `rewrite`, `empty_log` and
`admit`, one at a time in a scratch copy, and ran the crate's cases over each. The cases as the review lane left
them turned red on 66 of the 73, and the cases as the probe leaves them on 71, with the unplanted tree green in
28 of 28 runs beside them. The probe's cases: a log cut short of its one counted frame refuses a direct call of
`rewrite`; a reading taken beside a writer and an index header whose two copies differ answers busy with the
frame count -1 and refuses the call with code 5 and nothing read, written or synced; the second-write case's log
holds the 1,308 frames above; an entry that left the log's name behind the step's check refuses the open at "sync
the spool's log" with code 2 and no file made at the name; the busy case counts the checkpoint statements of its
refused opens, one beside a writer and two beside a reader; and
`the_write_waits_for_a_writer_under_the_kept_connections_busy_handler` shows `BEGIN IMMEDIATE` run under the kept
connection's busy handler, inside which the writer leaves. Two planted defects stay green. A step that ignores
the reading's busy flag reads as the tree does on the bundled engine, where a busy reading carries the frame count
-1 (`sqlite3.c` 71340 to 71358 and 104476), which the same line refuses; the probe's case holds that fact. A step whose
checkpoint gives up at its first busy answer reads as the tree does in every case: the cases' kept connection
carries a busy timeout of zero, and the checkpoint function puts its own busy handler in the connection's place,
so no case shows that the step's checkpoint waits.

The proof cases are those of `crates/tod-syncfault/tests/failed_log_sync.rs` on the branch
`tod/tod-1/outside/explore-store-sync-faults/bet-4` at commit `74a923b5`, which run a store's workload in two
processes under a library that models the page cache and fail one sync of the log in the first; in the spool's
scenarios that sync and every later sync of the first process fail until it ends, which keeps the failed handle's
close from removing the log, while the record store's and the blob store's scenarios fail the selected call alone.
Each scenario's check differs by store. The spool's check counts an acknowledged append at or below the
acknowledged position that the image holds as present without a lookup, looks up each append above it by its key
at its returned position, and compares no payload; the blob store's check compares the payload's bytes, and the
record store's the key and its version. Each reads through the store's own `open` of the image that a power loss
leaves. The cuts are planned ahead of the second process's writes to the main file, its close among them, and no
replay's cut record is checked against the planned event.
By the ticket's build,
with the stores of the default branch at `7ef1614`, before the first-use steps landed, the ten proof cases fail; with builds of the first-use step in all three
stores the three proof cases that cut inside the next handle's copy fail and the other seven pass; with the second
write built in all three stores all 30 cases pass. The spool's proof case that this rule turns is
`spool_opens_inside_the_next_handles_copy::where_the_failed_sync_leaves_its_pages_clean`. A sweep of that harness
at commit `4175f9f1` of the branch `tod/tod-1/outside/explore-store-sync-faults/bet-3`, which fails each sync call
of a first process in turn and ends a second ahead of events picked from that build's own trace, read 40 of 900
rows with an accepted delivery absent on issue 278's step, each a spool that did not open, and 0 of 790 with the
second write; each build's cuts come from its own trace, so the two counts cover different cut sets. On XFS
over a failing device the harness's author read a spool that did not open in 3 of 3 runs on the step alone and in
0 of 3 with the log written again. The outside seat's rows of its bets 4 to 8 are rows of a prototype whose spool
crate, at commit `9bd29ed8`, holds the first-use step and the second write of commit `747e3d05` and sets
`PRAGMA wal_autocheckpoint = 0` at the open, as the base does; its record store and blob store also carry the
repair of issues 291 and 292, which the spool has no ticket of.

The lane's probe built the harness over this rule's head and over its base, the default branch at `ba3d7c01`,
with the spool's crate alone exchanged between the two, on one host. At `74a923b5` of `bet-4` the spool's nine
cases read 8 passed on the base, the proof case failed, and 9 passed on the head, in 4 of 4 runs each. At
`205ed118` of `bet-11` (245 cases with the ignored ones, the case of 2^20 appends left out) and at `4eb7281c` of
`bet-15` (269 cases), which holds the default branch at `ba3d7c01` and whose harness requires the cut's record at
the planned event of each armed replay, one case differs between the base and the head: that proof case, failed
on the base and passed on the head, in 1 run of each whole set and in 3 more runs of the spool's cases at
`4eb7281c`. The cases that fail on both, 18 and 12, are the record store's and the blob store's. The 25 cases that
the seat's branch marks as failing and that pass on the default branch at `205ed118` pass on the head, seven of
them cases that drive the spool. At `d6db4fd0` of `bet-10` the four `later_appends` cases of `spool_bound_order`
pass on the base and on the head, 1 run each. The six cases of `dropped_log_pages` at `8d55504c` of `bet-12` are
the record store's and the blob store's and read 3 passed and 3 failed on both; that binary holds no case of the
spool.

## Later appends behind a spool set back

The window this rule closes, where the step's sync puts the log on the device ahead of the copy (limits 2 and 4
below state where it does not), has a further consequence, by the outside seat's finding 27 of 17 December (the
branch `tod/tod-1/outside/explore-store-sync-faults/bet-10` at `d6db4fd0`, the test binary `spool_bound_order`,
whose cases read red and green as named in 36 of 36 runs there). Behind a spool that lost its newest frames, by
a failed sync of the spool's log that leaves its pages clean, an end of the host, a start and a power loss, the
kernel's cursor stands past the spool's last position, every source reads unreadable (each source of the seat's
workload, whose cursor stood past its own recovered last position), and later appends, each
acknowledged behind a passed sync on a healthy device, take positions the kernel has passed; the kernel's next
acknowledgement deletes deliveries that were never read (212 of 250 lost in the seat's row, 156 with a clean
close). The record store's twin, the seat's finding 28, in which deliveries stand in neither store, is stated by
issue 293's entry. Both stand as consequences of the window that this rule closes; by the seat's finding 31, at
commit `205ed118` of its branch `bet-11`, which holds the default branch at `7ba25e41`, the model no longer shows
them on the default branch where the next open runs to its end. The rule for a spool that stands behind a cursor
from another cause is an item of the service's start check and of the ticket that ships the host's order.

## An emptied log whose sync failed beside a shared holder

The final sync of a log that the step emptied can fail while another holder keeps the spool directory's lock
shared; the step ran because this open's check found no engine connection on the file. The next open then joins
shared and runs no step: beside a log of 0 bytes its check takes no engine lock and passes; it reads an entry of
0 bytes, cannot tell it from an idle log, and admits
reads with no sync behind the truncation, so a power loss can put an older prefix of frames back, by entry 278's
mechanism. An idle producer of another process holds the engine's shared lock on the spool's file, so the next
open's check answers busy beside a log that holds bytes and the open joins with no step; an open runs its step
under the shared lock only beside a holder of the directory's lock that holds no connection. This rule keeps it as a stated
limit, limit 3 of entry 278, and builds no barrier. A barrier would stand on a producer's open, which is on the append path: either the
open whose sync failed leaves the next open a way to tell the state from an idle log, or a shared join syncs an
empty entry it finds. No barrier was built on this rule's head and none was measured on the bench host.

The lane's probe made the state on this rule's head and on its base, in five cases of its own under the
sync-fault harness's model of the page cache (the harness of the branch
`tod/tod-1/outside/explore-store-sync-faults/bet-15` at `4eb7281c`; the cases stand on no branch). In each case
an open runs the step beside a log that holds bytes and the sync of the emptied log fails, so the open returns no
handle; the next open then reads every acknowledged append and appends three times. In one case the holder is a
producer in another process that keeps the spool open behind one append: the step ran beside it because that
harness's library read a synced file through a second descriptor and closed it, and that close ended the
producer's record lock on the spool's file (the seat's correction of 18 December). With no library an idle
producer of another process holds the directory's lock, one lock on the log's index and the engine's shared lock
on the spool's file, the next open's check answers the engine's busy code 5, and the open joins and runs no step:
the kernel's lock table and the open read so in 3 of 3 runs on this rule's head on 18 December, beside a child of
the crate's test binary that opens the spool, appends once and stands, and the case
`an_open_beside_a_producer_of_another_process_joins_and_runs_no_step` of `tests/attached.rs` holds the open's
side. In three cases
the holder is a descriptor that keeps the directory's lock shared and holds no connection, behind a log whose
every sync passed and behind a failed sync of the log that left its pages dirty or clean. In the fifth no holder
stands, and the next open syncs the empty entry. Beside a holder the next open synced the directory alone, which
is the state. The image that a power loss leaves was read through the spool's own open behind the refused step,
behind the next open's reads, behind its appends and behind the producer's next append. Every image held every
acknowledged append, 30 to 42 of them: 26 readings a run, in 5 of 5 runs on the head and 3 of 3 on the base.
Behind the refused step the head's image held a log of 20,632 to 634,512 bytes, the log that the step wrote again
and synced ahead of its copy, since the truncation was not durable, and the image's file held the copy of those
frames. The rows leave unestablished what a device holds, a log that the device holds in part behind
a sync that passed (limits 2 and 4 below), and any workload but theirs. On that reading the limit stands.

## Clean pages dropped ahead of the write's read

The second write makes durable what the page cache holds of the log when `rewrite` reads it. Behind a failed sync
of the log that left its pages clean, on a host that stays up, the next start's kept connection rebuilds the index
and admits the log's frames from the cache. Where the kernel drops those clean pages between that rebuild and
`rewrite`'s read of them, `rewrite` reads the device's bytes and writes them back, and the checkpoint behind its
sync copies, at the offsets of frames that the index admitted and the device never held, what the device held
there. The spool then lacks acknowledged appends at every later start, with no power loss and with one process on
the spool's directory. An outside seat on the stores' syncs showed that window on 17 December (its finding 33:
test code alone, on the branch `tod/tod-1/outside/explore-store-sync-faults/bet-12`, the test binary
`dropped_log_pages`). For this store it read, behind the drop, every later append failing at a read with an engine
error of the corrupt class, and its controls that drop no page passing. The builder of this paragraph ran none of
those cases and read neither their code nor a count of their runs, and states them as the lead's ruling gives
them. The lane's probe then ran that binary at `8d55504c`: its six cases are the record store's and the blob
store's, read 3 passed and 3 failed on the base and on the head, and none drives the spool. The probe made two
rows of its own for this store under the harness of `bet-15` at `4eb7281c`, in the harness's model, 4 runs each
on the base and on the head; beside each stands a control that stops at the same place and drops no page, which
passed in every run. Where the log's pages leave between the index's rebuild and the write's read, the later
start's appends fail and the spool does not open at the next start, `Failed` at its first read with code 26, on
the base and on the head alike: that is this window. Where they leave ahead of the copy's first write to the
file, the base loses every acknowledged append, 39 of 39, and the head reads all 58, since the second write had
put the log on the device. This rule states the window as a limit, limit 4 below, and leaves it open. A ticket of its own closes it
for this store ahead of the first deployment, in the form that the decision panel ruled on 17 December. In that
form the step, under the write lock, reads the header of the engine's index: the count of admitted frames, the
log's salts and the checksum of the last admitted frame. It goes on only where the header of the log, as it read
it, holds those salts and the running checksum over the frames it reads, at that count, equals that checksum;
where either differs it refuses the first use and copies nothing.

## The sentences this narrows

The landed sentences keep their bytes and read as follows. Where entry 278 words a sentence otherwise than issue
278 does, the landed entry's words are quoted.

- Entry 278, lines 24 to 26: "It opens the log read-only by its name, reads at most one byte at offset 0 through
  that descriptor and decides by that read. Beside a byte it runs one truncating checkpoint,
  `PRAGMA main.wal_checkpoint(TRUNCATE)`, through the spool's checkpoint function in its patient form". The step
  opens the log for reading and writing, reads that byte, reads the frame count, writes the log's header and
  frames again under the write lock, syncs the log, and then runs that checkpoint.
- Entry 278, lines 27 to 28: "and where that function answers complete it syncs the log through the same
  descriptor, which makes the truncation durable, and closes it." It holds, for the second of two syncs through
  that descriptor; the first, ahead of the copy, writes the bytes that the step's write read.
- Entry 278, lines 117 to 118: "The open pays that copy and up to three syncs beyond the landed ones: the
  engine's of the log and of the file where the recovered log holds a committed frame, and the step's of the
  emptied log." Up to four syncs: the step's sync of the log at its full length comes ahead of those three.
- Entry 278, line 88: "The checkpoint waits as long as the kept connection's busy timeout allows". The
  step can wait that long twice, at `BEGIN IMMEDIATE` and at the checkpoint; a writer that holds the write lock
  from ahead of the step meets `BEGIN IMMEDIATE`, and one that takes it between the `ROLLBACK` and the
  checkpoint meets the checkpoint's handler, as entry 278 states for a writer.
- Entry 161 (`161-every-checkpoint-a-handle-runs-copies-every-frame-or-none.md`), lines 17 to 19: "Behind the commit of a write that found it so, and at no other point, the handle
  reads the log's frame count and copied count with `PRAGMA main.wal_checkpoint(NOOP)`". It holds for a handle's
  writes; the open's step also runs that reading once, ahead of its write of the log.
- Entry 278, its first limit, lines 166 to 169: "beside a log some of whose frames an earlier failed sync left
  unwritten, so that the engine's sync of the log ahead of the copy passes without writing them, can leave the
  lost commits gone again or, where a lost commit grew the file, the spool unreadable until a restore". That state
  leaves where the step's own sync puts the log on the device ahead of the copy. Where it does not, on ext4's
  default mount (limit 2 below) and for a frame whose clean page the kernel dropped ahead of the write's read
  (limit 4 below), the whole limit stands, from the checkpoint's first write to the file to the sync of the
  emptied log. The sync of the emptied log is the barrier for the truncation on storage that honours it, and a
  copy of bytes that the kernel brought back from the device can leave damage behind a passing final sync.
- Entry 278, its sixth limit, line 209: "The step syncs the log through a descriptor opened read-only." The
  descriptor is opened for reading and writing. The premise on what the sync of the truncation makes durable
  stands.
- Entry 278, lines 49 to 51 and 137 to 140: "a first handle's open beside an absent log makes two metadata reads,
  one open and one read of one byte more where its kept connection's first read makes the log, and the two
  metadata reads alone where the log stays absent". Each open of the log by the step now also reads that
  descriptor's metadata once, for the comparison with the checked entry, an empty log that the kept connection
  made and an empty entry that stood among them; a log that stays absent, and a join that owes no step, read none.
- Entry 278, its seventh limit, lines 214 to 215: "The step reads the log's entry and then opens the log by its
  name, in two acts, so an entry replaced between them reaches the open." The step now compares the opened file's
  device and inode with the entry it read and refuses another file before it reads or writes a byte; an entry
  replaced ahead of that read, and a link at the name to the same file, stand as that limit states.
- Entry 278, its ninth limit, lines 223 to 226, names this rule as a later cycle's work; this entry is that work.
- Issue 278's case 7 (#278:86): "the directory's sync; the checkpoint under the exclusive lock; the log's sync,
  with the log at 0 bytes". The directory's sync; the reading; the log's sync at its full length; the checkpoint;
  the log's sync at 0 bytes.

## The limit the write adds, and the dissent

The blob store's crate text states that "storage that can damage neighbouring bytes of a sector on power loss can
damage committed frames of the log" (`crates/tod-blob-fs/src/lib.rs` 62 to 63), and the same holds for this
store's log. A commit exposes the log's last sector to such storage; the second write exposes every sector of the
log's header and counted frames, once at each first open beside a log that holds bytes, frames that the device
already held whole among them. No run cut power during the second write.

The decision panel passed this course by two of three seats. The third seat keeps entry 278's first limit until a
power cut during the second write of a healthy log has been run on the deployment's class of volume; that run is
owed ahead of the first deployment's ticket and is no part of this one.

## What stays

1. **Storage that tears a sector.** The second write puts every sector of the log's header and counted frames at
   the risk that a commit puts on the last one, as the section above states.
2. **ext4's default mount.** There a failed sync can leave blocks that a later write of the same pages does not
   bring to the disk although its sync passes, so the second write is no repair there;
   `295-behind-a-failed-sync-of-a-main-file-the-record-store-held-on.md` states the measurement. With the log
   written again the harness's author read a spool that still did not open on ext4, in 1 run, and the kernel
   logged the same failure for the log's blocks. The first deployment keeps its stores on XFS.
3. **A healthy log is written again.** The step cannot tell a log that the device holds from one it does not, so
   every open that runs the step beside a log that holds bytes pays the write and the sync.
4. **Clean pages dropped beside an open handle.** On a spool before issue 278's step a handle that the next process
   opened behind a failed sync read zeros once the kernel dropped the log's clean pages, and its checkpoint copied
   them. With issue 278's step that handle's open empties the log first, and the harness's author read every
   delivery (XFS, 1 run). The lane's probe dropped the log's pages inside the step in the harness's model alone, as
   the section "Clean pages dropped ahead of the write's read" states; no run dropped a page that a device held,
   and none ended a process inside a copy and then dropped them: the loss with no power loss on a device is read
   from the mechanism of those rows. The bytes the step
   writes again come from the cache alone, and the step checks none of them: where the kernel drops a frame's
   clean page between the kept connection's rebuild of the index and the write's read of that piece, the write
   brings back the device's bytes, the checkpoint copies them unchecked, and the truncation removes the log, so
   the spool can hold damaged pages behind an open that answered no error. The section "Clean pages dropped
   ahead of the write's read" states that window as an outside seat showed it, and the ticket that closes it.
5. **The evidence.** The edited case shows the write by the log's modification time, and the new case the order,
   the write lock at the log's sync and the positioned calls that the test build records; neither can show what
   the device holds. The proof cases and the sweep model the page
   cache, and they check what "The evidence" states for each store, the spool's appends by key and position alone;
   the runs on XFS used a failing device and cut no power.
   A log that holds the frames of two failed appends, and a writer that reaches the file during the write, ran in
   no row of the harness; the write lock orders the last.
6. **The step's other limits** stand as entry 278 states them, and the engine's restart window stands as
   `295-the-engine-s-restart-of-the-log-leaves-a-window.md` states it.
7. **An emptied log whose sync failed beside a shared holder**, as the section above states.
8. **A file-size limit below the log's frames.** On Linux a write at or past the process's file-size limit
   (`RLIMIT_FSIZE`) raises `SIGXFSZ`, even where it writes bytes the file already holds. Under the signal's
   default disposition an opener whose limit lies below the end of the counted frames that the write reaches ends
   at the second write; with the signal ignored the write answers `EFBIG`, and the step `Failed` at "sync the
   spool's log". Entry 278's step returned a handle there where the file's extent after the copy stayed below the
   limit. No code of the workspace sets such a limit; the engine's own writes of the log and of the file meet the
   same signal at the same limit.
