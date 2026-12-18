# The first-use step writes the log again before it copies a frame
Area: SQLite record store

Behind one failed sync of its log, a record store that was opened again could lose commits that it had
acknowledged earlier. A commit's sync of the log fails, the commit answers its error, and the kernel leaves the
failed pages clean: they stand in its cache and not on the device. The process ends with the log in place, by a
kill or by a clean exit while the device still fails. The next `open` admits the log's frames from the cache, and
the first-use step of `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md` copies them into
`store.db` through the pass of `291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`. The engine
syncs the log ahead of that copy; the sync passes and writes nothing, since no page of the log is dirty. Until the
file's sync behind the copy the device holds no log that could repair a partial copy, so a power loss inside the
copy leaves a store file that `open` answers as `Damaged`. The same loss follows with no power loss where the
opening process ends inside the copy and the kernel then drops the log's clean pages, under memory pressure or at
a remount. The records lost are earlier acknowledged ones, not the failed commit's. A model that ends the opening
process ahead of each of its writes lost acknowledged commits in 5 of 515 rows, and on XFS over a failing device
the store answered `Damaged` in 3 of 3 runs; the section on the evidence names both.

The ground is the first limit of the `277` entry, "The file ahead of the log", which that ticket stated and left.
The decision panel resolved the course: the step writes the log again in place of a stated limit on the span, and
limits 2, 8 and 13 below state what stays of the span. Two of its three seats passed it; the section on the
dissent records the third's ground.

## The rule

`empty_log`, the step's function behind the checks, does five things in this order beside a log that holds bytes,
for `open` and for `from_connection` alike:

1. It opens the log by its name for reading and writing through the standard library, behind the check of the
   entry's kind and links that the `277` entry has; that entry's step opened it for reading. The engine holds its
   locks on the store file and on the index, so this descriptor's close drops none of them.
2. `rewrite` reads the log's frame count with the reading `PRAGMA main.wal_checkpoint(NOOP)`, through the helper
   `row` of `store.rs`, and the page size with `PRAGMA main.page_size`. The bytes to write are the log's header of
   32 bytes and that many frames of 24 bytes and one page each, and at most the file's length under the lock.
3. It runs `BEGIN IMMEDIATE`, which takes the write lock under the connection's own busy handler, and reads that
   `main` stands in a write transaction (`TransactionState::Write`), so the write stands under the lock; a main
   file that the engine opened read-only starts a read transaction there, which that reading refuses.
4. It reads those bytes through the descriptor in pieces of at most 1 MiB (`PIECE`), writes each piece back at its
   own offset, and syncs the log through the function that takes the step's other syncs. Behind the `BEGIN
   IMMEDIATE`, whatever it answered, it runs `ROLLBACK` while the connection is out of autocommit, and once more
   where that `ROLLBACK` answered an error and the connection is still out of autocommit.
5. It then runs the pass, the truncating form of `store::checkpoint` that the `291` entry has, and the sync of the
   emptied log that the `277` entry has.

What it answers. A reading whose first column is not 0, the engine's busy row, and a `BEGIN IMMEDIATE` whose error
is the engine's busy code are the step's busy answer: `Failed` at `empty the store's log` with the class `Busy` and
the code 5, with the store usable, the step still owed and no byte written. An engine error of the reading, of the
page size, of a `BEGIN IMMEDIATE` that is not busy or of the `ROLLBACK` answers at `empty the store's log` with the
engine's class and code, as the `277` entry answers an engine error of the step's statement; where both `ROLLBACK`
statements answer an error, the first one's code answers. A `BEGIN IMMEDIATE` that answered `Ok` and left `main`
outside a write transaction, and a `ROLLBACK` that answered `Ok` and left the connection out of autocommit, answer
at `empty the store's log` with the class `Other` and the code 0. A failed read, write or sync of the log, and a
failed read of its metadata under the lock, answer `Failed` at `sync the store's log` with the system's code, as a
failed sync of the emptied log does, and the step then runs no pass and no second sync; such an error answers ahead
of an error of the `ROLLBACK` and of the code 0. Each returns no handle and closes the connection with the close
checkpoint held, as every refusal of the call does. A reading whose frame count gives no byte bound writes the
whole file back, at most its length under the lock. The code judges no frame and holds no checksum.

The second `ROLLBACK` ends a transaction that a progress handler's interrupt of the first left open. The
transaction stays open to the connection's close where a caller's progress handler interrupts both `ROLLBACK`
statements (with a period of 1 or 2 its check at the statement's last jump runs ahead of the statement's end of the
transaction), and where a caller's authorizer ignores the `ROLLBACK`, which then answers `Ok` with no second
statement. The binding, rusqlite 0.43.0, keeps a rollback hook's closure as client data of the connection, and the
engine's close frees that data before its rollback of an open transaction calls the hook; a caller that installs a
rollback hook beside such a handler meets that order at this close as at the landed closes of a handle whose
`ROLLBACK` left its transaction open. The order stands in the binding, and the store's own build enables no hook.

**An empty entry is synced where it is found.** The gate reads the log's entry once, behind the connection's first
read, and syncs an empty entry that it finds there whether or not one stood ahead of that read. Behind the checks the
step's reading syncs an empty entry, and an entry that holds bytes after the second write and the pass, as the `291`
entry has it. Where that sync fails, the call answers `Failed` at `sync the store's log` and returns
no handle. This is the decision panel's ruling on finding C35 of review round 1 on pull request 297 (issue 291),
where every seat held on the placement. The state it closes: behind an earlier failed sync of the log, the open
finds the log's entry absent at its first reading and empty at its second, beside a peer that filled the log and
truncated it with no sync between; that truncation is not durable, and acknowledged rows can rest on it. The gate's
first reading, ahead of the connection's first read, decided nothing but this sync, so it leaves with `stands` and
the `stood` argument of `gate`. The cost: an open or an adoption of a cleanly closed store, whose first read makes
an empty log, makes one sync of that entry more, ahead of the directory's sync.

## Why the write makes the log durable, and what the lock is for

A write of the same bytes marks the log's pages dirty, so the sync behind it writes them, whatever an earlier failed
sync left of them, as long as the kernel still holds the failed pages when the write reads them (limit 8). The frame
count is the reading's, taken ahead of the lock: a frame that a peer appends behind the
reading stands behind that peer's own commit and its sync. The write lock keeps a writer from starting the log again
under the write, which would put new frames where old bytes are written back, and it keeps out a peer's checkpoint
that restarts or truncates the log, since those hold the write lock too. A reader reads the same bytes throughout.
The write lock keeps out no passive checkpoint: the handles of this adapter run none of the engine's, and the pass
that one of them runs behind a commit gives up at the write lock and stops ahead of its first frame, as the `291`
entry has it; a connection that runs the engine's automatic checkpoint can still copy frames between the reading
and the second write's sync, which limit 7 below states. The lock is released ahead of the pass, which takes it again:
a commit that lands between the two is synced by its writer and copied by the pass. The bound by the file's length
covers a peer whose truncating checkpoint emptied the log between the reading and the lock: the write then puts back
what the file holds and no byte past it.

Why the frame count and not the file's length: a log's file can be far longer than its frames, up to the bound of
256 MiB of the `291` entry, and a full pass keeps the file's length; the write covers the frames that the reading
counts and at most the file's length under the lock. Those frames include any that an earlier pass already copied:
the copy into the file says nothing of whether the log's prefix is on the device, and the recovery of a later frame
reads that prefix. A peer that restarts the log in place between the reading and the lock, behind a full pass, leaves
the reading's count a bound on offsets alone: the write reads back and puts back the new generation's header and
frames and, past them, the old generation's tail, up to the reading's count, the same extent that the reading implies
without such a restart. Why the step's sync function: a unit case observes that sync with the log's length, as the
`277` entry's cases observe the step's other syncs. The form is the harness's prototype, commit `747e3d05` of the branch
`tod/tod-1/outside/explore-store-sync-faults/bet-3`.

## What the open leaves where its step answers an error

A failed step of the open returns no handle, so no close copies a frame of the log behind it. Behind a busy reading
or a busy `BEGIN IMMEDIATE` the log and the file are as they were, and the next call writes a log that holds bytes
again. Behind a
failed read, write or sync of the log written again, the step has copied no frame: the file keeps its bytes, the log
keeps its bytes and its name, the refusal's cleanup of an empty log does not run, and the next call finds the log's
bytes and writes it again; the unit case of the log's sync reads that state through both bodies. Behind a pass held
back by a peer's lock or by the function's own handler, the second write's sync has run (within limits 2 and 8), and
the file holds no frame or every frame behind its sync, as the `291` entry has it; the next call writes a log that
holds bytes again. An interrupt that a caller raises on an adopted connection and that the copy's loop sees answers
busy where the restore of the busy timeout and the sync of the log pass, and, as the `291` entry states, can leave
copied pages in `store.db` with no sync of the file while the log keeps its frames; one reported behind the loop's
last test can answer busy behind a whole pass that emptied the log. The store-sync seat's row on a device that still fails at the second
open (its finding 19 of 17 December): the open is refused at the step that writes the log again, nothing is
acknowledged and nothing is lost, in 0 of 8 cuts, twice.

## The handle serves no read before its step syncs the log

The step runs behind the checks and ahead of the handle's return, so the new handle answers no read and no commit
before the log that its step copies is synced. The checks and any pending layout step read, and a layout step
commits, through the log ahead of the step, and limit 7 below states the automatic checkpoint of an adopted
connection there. So the record store port's sentence on `Unavailable`, "A later read
shows the current state", holds for this adapter behind a commit whose log sync failed: a put that answered an
unknown outcome and is put again at the next start meets a store whose log is on the device, within limits 1, 2 and
8 below. The port's text does
not change. The seat's row (its finding 23): on the default branch the commit put again answers `Conflict`, the
records read back, nothing is synced, and 39 of 47 cuts hold none of them; with both repairs the commit stands in
every image behind that answer, 0 of 17,318.

## Deliveries in neither store

A delivery that intake took in and acknowledged to the spool keeps its event in every image. That holds within limits
1, 2, 6, 7 and 8 below; the rows behind it are of the seat's model and of replayed device images, which by the
review's reading of the seat's probe check an image taken after the second start completed and no cut inside that
start, no run at this head cut power, and the probe step states the counts at the head. Behind a record store
that lost its newest commits (a failed sync of its log that leaves its pages clean, an end of the host, a second
start that takes every delivery in on a healthy device, and a power loss while it runs), the spool has already
deleted the deliveries of those commits, and the kernel's next intake moves its cursor up to the spool's acknowledged
position with an empty batch and no error, so every delivery taken in behind the failed sync is in neither store:
233 of 240 in the seat's model, and 240 and 237 of 240 on two device images (its finding 28). That loss is a
consequence of the window that the second write closes within those limits, and since the first-use steps landed
the seat's model no longer shows it on the default branch where the next open runs to its end (its finding 31). The
rule for a cursor that stands under the spool's acknowledged position from another cause is no part of this entry.

## What changes for a caller

- An `open` or `from_connection` beside a log that holds bytes writes that log again and syncs it. In the ticket's
  build an `open` beside a log of 76 frames took a median of 10.1 ms where it took 7.4 ms, and beside 998 frames
  18.1 ms where it took 10.9 ms (7 runs each, load average 2 to 3 on 8 cores); the harness's author measured 3 to
  7 ms more on logs of 76 and 998 frames. The builder of this entry measured none.
- A second handle's `open` beside a live handle whose log holds frames pays that write, and so does each call whose
  step answers busy at its pass: a step that a reader behind the log's end holds back has written and synced the log
  and copied nothing. A step that answers busy at `BEGIN IMMEDIATE` has written nothing.
- A peer that holds the write lock, such as a full checkpoint that waits for a reader, delays the call at `BEGIN
  IMMEDIATE`, under the connection's busy handler, for an adopted connection the caller's own; a peer that holds the
  checkpoint lock alone, such as a full checkpoint still waiting for the write lock, lets the second write finish and
  delays the pass inside `store::checkpoint`. The call can wait at `BEGIN IMMEDIATE` and again at its pass, and
  neither wait bounds the call.
- The call writes to the log's file through a descriptor of its own. The bytes it writes are the bytes it read,
  under the engine's write lock.
- The second write holds the write lock while it reads, writes and syncs the log: beside a log whose frames reach
  near the bound of 256 MiB, the length at which a handle's pass runs ahead of a commit, that is a read and a write
  of that much and one sync, and a peer's commit waits behind it under the peer's own busy policy. The pass takes
  the lock again behind it with a busy timeout of its own. The hold grows with the log's bytes, and no run timed it
  past 998 frames. A peer's commit whose busy retries, the engine's budget of requested sleeps, run out inside the
  write answers `Unavailable` with nothing written, and its handle stays usable.
- An adopted connection's authorizer sees, ahead of the step's pass, one compilation of the NOOP reading, one of
  `PRAGMA main.page_size`, and the transaction statements `BEGIN` and `ROLLBACK`, with a second `ROLLBACK` where the
  first answered an error and left the connection out of autocommit. A rollback hook that the caller installed runs
  once inside the call for the `ROLLBACK` that ends the transaction, and not at all behind an ignored `ROLLBACK`,
  behind two failed ones or behind a `BEGIN IMMEDIATE` that opened none; the commit hook runs for none of the step's
  statements. Beside an absent or empty log the step runs neither.
- A call beside an empty entry, made by its own first read or by a peer, syncs that entry before it returns a handle.

## The evidence

The rows below are of the harness of the campaign's outside seat on store sync faults, the crate `tod-syncfault`,
which the default branch does not hold. Each row fails one sync of the log in a first process under a library that
models the page cache, or replays a device's write log on XFS at every sector cut. The record store's rows read the
acknowledged puts through the store's own `open`; by the review's reading of the harness at `8eba2e72`, its binary
rows at a cut inside a copy check that the image opens, passes the engine's integrity and index checks and answers
`tod status`, and compare records only for runs that end normally, and the harness matches no replayed cut to a write
of the first-use copy. The counts below are the suites' outcomes for the named builds, not counts of verified cuts
inside that copy. The rows of the seat's bets 4 to 8 that read no loss are of a build that
carries both repairs in the record store, the `291` entry's checkpoint that copies every frame or none and this
entry's second write (the seat's finding 26); they say nothing of a build that writes the log again and keeps the
engine's automatic checkpoint.

- The proof cases, branch `tod/tod-1/outside/explore-store-sync-faults/bet-4` at `74a923b5`: with the stores of the
  default branch the ten proof cases fail; with the first-use steps and the function in the stores, the three that
  cut inside the next handle's copy fail; with the second write in all three stores, all 30 pass. The record store's
  proof case is `record_store_opens_inside_the_next_handles_copy::where_the_failed_sync_leaves_its_pages_clean`.
- A sweep at `4175f9f1` of the branch `tod/tod-1/outside/explore-store-sync-faults/bet-3`, which fails each sync call
  of a first process in turn and ends a second ahead of each of its writes, read 5 of 515 rows with an acknowledged
  commit absent on the step alone, each a store that did not open, at the cuts ahead of the copy's second to sixth
  write; with the second write it read 0 of 545. On XFS over a failing device the harness's author read a store that
  did not open in 3 of 3 runs on the step alone and in 0 of 3 with the log written again.
- At the head `8eba2e72` of `tod/tod-1/outside/explore-store-sync-faults/bet-5`, with the record store alone
  replaced: the binary test `binary_failed_log_sync`, which runs `tod status`, `pause`, `resume` and `cancel` as
  processes behind a failed sync of a log, read 36 of its 42 cases passing on the default branch's stores, 41 with
  the first-use step and the function, where `cancel_inside_the_next_status::where_the_failed_sync_leaves_its_pages_clean`
  failed, and 42 with the second write; the three cases of `record_store_keeps_the_puts_of_an_adopted_connection`
  (commit `5d089eaf`), which hand a connection to `from_connection`, passed with the first-use step and with the
  second write, where the proof case among them fails on the default branch's stores.
- The seat's finding 17 (branch `tod/tod-1/outside/explore-store-sync-faults/bet-7` at `b8eda1ba`): in one process,
  where the device refuses writes from a failed log sync through the faulted handle's close, the default branch at
  `1b656ea3` loses every later put behind a reopen, in 106 of 134 images, and to the automatic checkpoint in 13,170
  of 13,198, 56 of them a store that does not open; both prototypes of the second write lose in 0 of 267 and 0 of
  13,399. A kept faulted handle loses nothing.
- The seat's findings 20 and 22 (branch `tod/tod-1/outside/explore-store-sync-faults/bet-8` at `19888d7b`, the
  default branch at `1b656ea3`): on the road of the first deployment, a host that ends on a failed write and a next
  start, the default branch loses acknowledged puts in every end that leaves the failed commit's log (53 of 99, 39 of
  64 with the handle left open, and 72 of 116 behind a clean exit on a failing device), and the ruled form loses
  none. Behind a first process that closed on a failing device, the log's cached pages dropped under the next
  start's handle, by an advice call on the log's own descriptor or by memory pressure, end the default branch's store
  in a file that answers code 26 at every later open, with no power loss and every call answered `Ok`; the ruled
  form loses in 0 of 16,645 images. Finding 23 is the row of the section on reads above.
- The seat's finding 28 is read at the head `d6db4fd0` of `tod/tod-1/outside/explore-store-sync-faults/bet-10`,
  where its cases read red and green as named in 36 of 36 runs. Its finding 31 (branch
  `tod/tod-1/outside/explore-store-sync-faults/bet-11` at `205ed118`, which holds the default branch at `7ba25e41`)
  reads 25 of the 44 cases that its branch had marked red as green there; the cases that cut inside the step's copy
  stay red.

The lane's probe step builds the harness over this crate at the pull request's head and at its base, and states the
counts; no verdict of this entry rests on a row of a prototype.

## The dissent

One seat of the decision panel keeps the `277` entry's first limit until a power cut during the second write of a
healthy log has been run on the deployment's class of volume. That run is owed ahead of the first deployment's
ticket (#223) and is no part of this entry.

## The landed sentences this entry narrows

The landed entries keep their bytes. Each row quotes a sentence and says how it reads now.

| Sentence | How it reads now |
|---|---|
| `37-a-failed-writer-is-quarantined.md` 25 to 26: "One limit stands: after a failed sync inside `COMMIT` no live handle sees the transaction, but a later recovery of the file may apply it." | It stands. The next `open` behind such a recovery writes the log again and syncs it before its step copies a frame, so the frames that the recovery admitted reach the device ahead of the file where the kernel still holds their pages at the second write's read; limit 8 states the pages it dropped before then, and a passing sync proves nothing of the bytes it wrote. |
| The `277` entry, of the step behind the checks: "Else it opens the log by its name, read-only, through the standard library; runs one truncating checkpoint on the connection" | It opens the log for reading and writing, reads the frame count, writes the log's header and frames again under the write lock, syncs the log, and then runs the pass. |
| The `277` entry: "syncs the log through the descriptor it opened ahead of the checkpoint, whatever the checkpoint answered, which makes a truncation durable" | It holds for the second of two syncs through that descriptor; the first makes the frames that the second write read durable ahead of the copy, within limits 2 and 8, and where it fails no checkpoint runs. |
| The `277` entry, its first limit: "beside a log some of whose frames an earlier failed sync left unwritten, so that the engine's sync of the log ahead of the copy passes without writing them, can leave the lost rows gone again or, where the lost commit grew the file, the whole store unreadable until a restore" | That state leaves for a log that a failed sync left unwritten and whose failed pages the kernel still holds at the second write's read: the step's own sync writes it ahead of the copy. Limits 2 and 8 below state what stays of it on ext4's default mount and for pages dropped before that read. The rest of that limit, the span between the truncation and the sync of the emptied log, stands. |
| Issue #277, its case 10 (#277:95): "the function is called for the log's file exactly once, the log holds 0 bytes at that call" | Twice: at the log's full length ahead of the pass, and at 0 bytes behind it. |
| Issue #291, its table of wrong builds: "No wait at a peer's checkpoint inside the function", red at "#277's case 7, of a peer's running checkpoint, at its second leg" | The case's old peer holds the write lock, where the step now waits first. The function keeps its wait at a peer's checkpoint lock, and the legs of case 7 on a peer that holds the checkpoint lock alone, parked at a holder's write lock that the holder releases before the call, hold it: that build turns the leg under a busy timeout of 5 seconds red. |
| The `277` entry, of the gate: "The gate reads the log's entry twice." and "An entry of 0 bytes where none stood ahead of the first read ends the step too: this call's first read, or a peer's, made it." | The gate reads the log's entry once, behind the connection's first read, and syncs an empty entry that it finds there whether or not one stood. |
| The `277` entry: "a build that synced every entry of 0 bytes turned eight landed cases of the directory's sync red" | Those eight cases now read the sync of the empty entry ahead of the directory's; each sync function of theirs that failed the directory's sync now fails the sync of a directory and passes the log's. |
| The `291` entry, its section "An empty entry that did not stand": "An entry that was absent at the gate's first reading and empty at its second, beside a peer that filled the log and truncated it with no sync between, is not synced." | It is synced before the call returns a handle, and where that sync fails the call answers at `sync the store's log`; the exposure that the section states for such an entry leaves with it. |
| `190-the-store-s-form-level-is-raised-at-open.md` 70 to 71, which the `277` entry reads as standing: "An `open` of a store at both the binary's layout and its form level starts no `BEGIN IMMEDIATE`" | It holds beside an absent or empty log. Beside a log that holds bytes the second write starts one `BEGIN IMMEDIATE`, on a settled store too. |
| The `291` entry: "so the step waits about one busy timeout, about 5 seconds in `open`" | The step waits at `BEGIN IMMEDIATE` under the connection's busy handler and then inside `store::checkpoint`, so it can wait up to the busy timeout twice; for an adopted connection whose caller installed its own handler the wait at `BEGIN IMMEDIATE` is that handler's, and neither figure bounds the call. |
| The `291` entry: "It sees one read of `busy_timeout` ahead of the runs, one checkpoint pragma for each run, and one read of `busy_timeout` behind the restore." | Beside a log that holds bytes it first sees the NOOP reading, `PRAGMA main.page_size`, `BEGIN` and `ROLLBACK`, and then that sequence. |
| The `277` entry, reading `36-what-a-refusal-leaves-unchanged.md` 12 to 13: "the step opens the log, on which the engine holds none, read-only, syncs it and closes it" | The step opens the log for reading and writing, writes its header and frames back, syncs it twice and closes it; the gate's open of the log stays read-only. |
| The `277` entry: "the commit, rollback, update and log hooks are not called" | Beside a log that holds bytes the second write's `ROLLBACK` calls a rollback hook that the caller installed, once for each `ROLLBACK` that ends the transaction; the commit, update and log hooks stay uncalled by the step. |
| The `277` entry: "A settled store whose log or index the engine opened read-only opens and refuses the handle's first write. Beside a log that holds bytes the step's checkpoint is now the first write of a call on a settled store; by the engine's source it answers read-only there, which the call returns as `Failed` at `empty the store's log`." | Beside a log that holds bytes and that the process cannot open for writing, the step's open for reading and writing answers `Failed` at `sync the store's log` with the system's code; such a state stands outside `from_connection`'s contract of writable engine files. A read-only index still answers at `empty the store's log`, now from the reading. |
| `37-a-failed-writer-is-quarantined.md` 10: "The adapter never retries a commit or a sync and never reopens its connection." | It stands for a handle: no handle commits again or syncs again what its own call failed. The first-use step of a later `open` or `from_connection` writes the log's bytes again and syncs that write before it copies a frame; it runs on that call's connection, returns no handle where it fails, and on ext4's default mount limit 2 holds. |
| The `277` entry: "An `open` or `from_connection` beside a log that holds bytes takes the engine's checkpoint lock and write lock once" | Beside a log that holds bytes the call takes the write lock twice: once at the second write's `BEGIN IMMEDIATE`, released at its `ROLLBACK`, and once with the checkpoint lock at the pass. A peer can take the write lock between the two. |
| The `277` entry: "it makes five sync calls where the landed call makes one" and "beside a log whose every frame a peer had copied the call makes the step's sync of the log and the directory's sync alone" | By the code, a call beside a log that holds bytes makes one sync more, the second write's sync of the log ahead of the pass, already copied frames among those it syncs; the engine's syncs inside the pass still run only where frames are left to copy. This review counted no trace. |
| The `277` entry: "beside a log that holds bytes seven (three more in the step: its read of the entry and the same two judgments)" | The gate's first read of the log's entry leaves with `stands`, and the second write reads the log's metadata once more under the lock. |
| The `277` entry, its limit 6: "The step syncs the log through a descriptor opened read-only." | The step's reading behind the checks opens the log for reading and writing and syncs it twice through that descriptor; the gate's sync of an empty entry stays on a descriptor opened read-only, where the premise holds as the `277` entry states it. |
| The `291` entry: "at the gate's second reading and at its reading behind the checks, it reads one byte at offset zero through a descriptor on the log (`first_byte`), opened read-only by name" | The gate reads once, and `first_byte` opens the log read-only there; at the reading behind the checks it opens the log for reading and writing. |
| The `291` entry: "An interrupt of the function's read of the busy timeout, the step's first statement now" | Beside a log that holds bytes the step's first statement is the NOOP reading, then `PRAGMA main.page_size` and `BEGIN IMMEDIATE`; the read of the busy timeout is the pass's first statement. |
| The `277` entry, of `TOD_NO_PROC_LOCKS`: "That read of a variable is the one exception, for this unit case alone, to the sentence of `36-one-host-and-the-compiled-in-engine-alone-on-a-live-store.md` (20) that 'no code of `src/` reads an environment variable at run time'" | A second unit case reads one: the case of a log of several pieces reads `TOD_NO_PROC_IO` where `/proc/thread-self/io` reads with an error, and with it set and a failed read it judges the bytes at the first sync alone; the verdict on a write of a prefix rests on a run with the variable unset. The production code of `src/` reads none. |

## What stays

1. **Storage that tears a sector.** The blob store's crate text states that "storage that can damage neighbouring
   bytes of a sector on power loss can damage committed frames of the log" (`crates/tod-blob-fs/src/lib.rs` 62 to
   63), which holds for this store's log too: a commit exposes the log's last sector to such storage, and the second
   write exposes every sector of the log, once at each first use beside a log that holds bytes, frames that the
   device already held whole among them. No run cut power during the second write.
2. **ext4's default mount.** There a failed sync can leave blocks that a later write of the same pages does not bring
   to the disk although its sync passes; the spool's ticket of this cycle writes the entry that states the
   measurement. With the log written again the harness's author read a spool that still did not open on ext4, in 1
   run, and the kernel logged the same failure for the log's blocks; the first deployment keeps its stores on XFS.
3. **A healthy log is written again.** The step cannot tell a log that the device holds from one it does not, so
   every first use beside a log that holds bytes pays the write and the sync, a second handle's open beside a live
   handle among them.
4. **A busy step.** Where a peer's lock or the function's own handler holds the pass back, the second write's sync
   has run, within limits 2 and 8, and the file holds no frame of it or every frame behind its sync. An interrupt that
   the caller raises on an adopted connection and that the copy's loop sees can leave copied pages in `store.db` with
   no sync of the file, as the `291` entry states, while the log keeps its frames; one reported behind the loop's
   last test can answer busy behind a whole pass that emptied the log. The next call writes a log that holds bytes
   again, and syncs an empty one.
5. **The evidence.** The unit case of the second write shows the write by the log's modification time and the order
   by the recorded calls; it cannot show what the device holds. The proof cases and the sweep model the page cache,
   and the runs on XFS used a failing device and cut no power. A connection that its caller used before the
   hand-over, `from_connection` beside an open handle, a log that holds the frames of two failed commits, and a
   writer of a second process that commits during the write ran in no row of the harness; the write lock orders the
   last. No run ended a process inside a copy and then dropped the log's pages: the loss with no power loss is read
   from the mechanism of the harness's rows with an open handle.
6. **The step's other limits stand,** as the `277` and `291` entries state them: the span between the pass's
   truncation and the sync of the emptied log, and the close checkpoint of a handle that no failed pass quarantined.
   The engine's restart window stands as well; the spool's ticket of this cycle writes its entry.
7. **A copy ahead of the second write's sync.** On an adopted connection whose caller left the engine's automatic
   checkpoint on, the commit of a pending layout step or of the raise, which runs ahead of the step, can start a
   passive checkpoint that copies frames before the second write's sync; so can a peer connection that runs the
   engine's automatic checkpoint, between the reading and that sync. The `291` entry's limits 1 and 2 state those
   connections. A caller turns the automatic checkpoint off by setting `wal_autocheckpoint` to 0 before the call, and
   `open` sets it so on its own connection.
8. **Pages dropped ahead of the second write's read.** The engine admits the log's frames from the cached pages at
   the recovery that built the index the connection reads, which can be another live connection's and can come
   before the call, and the second write reads the log behind the checks. Where the kernel drops the failed pages
   inside that span, the second write reads what the device holds and makes it durable, and the pass copies it
   unchecked, since the step checks no frame and holds no checksum. The window with no power loss is so cut from the
   whole copy to the span from that recovery to the second write's read of each page.
9. **A busy reading.** The NOOP reading answers the engine's busy row at once, with no call of a busy handler, where
   its read of the index's header meets a writer's update of it; the call then gives the step's busy answer with no
   `BEGIN IMMEDIATE` and no byte written, and the next call runs the step again.
10. **The open by name.** The step opens the log for reading and writing by its name behind the check of the entry,
   in two acts, as the `277` entry's limit 7 states for its read-only open; the landed precondition that processes
   of this binary alone create or replace entries in the store's directory rules out a replacement between them.
11. **A soft file-size limit.** The second write writes at offsets up to the end of the range it covers, the header
   and the reading's frames at most the file's length under the lock; a tail of the file past that range plays no
   part. On Linux a write at an offset at or past the process's soft file-size limit raises `SIGXFSZ`, whose default
   action ends the process; with the signal handled or ignored the write fails with `EFBIG` and the call answers at
   `sync the store's log`. A process whose limit stands below that end of a log that another process wrote ends at
   the second write, where the step of the `291` entry read that log and wrote no byte of it.
12. **A rollback hook at a close with the transaction open.** The section on the rule states the order of the
   binding's close where a caller's progress handler interrupts both of the step's `ROLLBACK` statements or a
   caller's authorizer ignores the `ROLLBACK`.
13. **Limit 8, observed and left to a ticket of its own.** The second write makes durable what the page cache holds
   when `rewrite` reads the log. Behind a failed sync of the log that left its pages clean, with the machine left
   up, a next start's engine admits the log's frames from the page cache. Where the kernel drops those clean pages
   between that admission and `rewrite`'s read of them, `rewrite` reads the device's bytes and writes them back,
   and the pass behind it copies frames that the index admitted and the device never held. The store then lacks
   acknowledged writes at every later start, with no power loss and one process on the store's directory. The
   store-sync seat showed this window on 17 December (its finding 33; test code alone, the test binary
   `dropped_log_pages` of the branch `tod/tod-1/outside/explore-store-sync-faults/bet-12`). For this store it read
   39 of 39 acknowledged commits absent at every later start where the pages leave ahead of the step and, on a
   prototype of this entry's form, 33 of 322 absent where the drop falls behind the second write's first piece,
   twice; its control with no drop lost none of 342. This entry states the window and leaves it open. A ticket of
   its own closes it for this store ahead of the first deployment, in the form that the decision panel ruled on 17
   December: under the write lock the step reads the engine's index header (the count of admitted frames, the
   log's salts and the checksum of the last admitted frame), goes on only where the log header it read holds those
   salts and the running checksum over the frames it reads, at that count, equals that checksum, and refuses the
   first use with nothing copied where they differ.

The blob store and the intake spool, whose tickets of the same rule stand beside this one, a repair on ext4, the
power cut on the deployment's class of volume and a check of the log's checksums are no part of this entry.

## The cases

Three cases of the module of the `291` entry's cases in `src/tests.rs` hold the rule, with the cases below them.
`the_step_writes_the_log_again_and_syncs_it_ahead_of_its_pass`: beside the `277` entry's fixture of a cleanly
closed store whose log holds one more commit, 4,152 bytes, with the log's modification time set to a fixed instant
in the past, an adoption answers `Ok`, and the record of its authorizer and its sync function ends with the reading,
`BEGIN`, the log's sync at 4,152 bytes with its time moved, `ROLLBACK`, the truncating statement, the log's sync at 0
bytes and the directory's sync; its second leg hands over a connection whose authorizer ignores the step's `BEGIN
IMMEDIATE`, and the call answers `Failed` at `empty the store's log` with the class `Other` and the code 0, with no
sync, the file's and the log's bytes as they were and the log's time unmoved.
`a_denied_statement_of_the_second_write_refuses_the_step_ahead_of_the_pass` denies the reading, the page size, the
step's `BEGIN IMMEDIATE` and the `ROLLBACK` in turn: each refuses at `empty the store's log` with the engine's code
for a denied statement and runs no pass, and only the denied `ROLLBACK` follows a sync of the log.
`the_second_write_puts_back_a_log_of_several_pieces_byte_for_byte`, through both bodies, restarts its log behind a
full pass, so the file holds a frame or more past the frames that the reading counts, and reads a log whose frames
span three pieces of `PIECE` or more unchanged at the step's first sync and every record whole behind the call; its
adopted leg reads from `/proc/thread-self/io` that the thread wrote, between the step's `BEGIN` and the log's first
sync, the header and the reading's frames and no byte past them.
`a_refusal_of_the_second_write_ends_its_transaction_unless_its_rollback_is_ignored` calls `rewrite` on a connection
that it keeps, past a failed sync, a failed read through a descriptor opened for writing, a failed write through a
read-only descriptor, a `BEGIN IMMEDIATE` that a progress handler interrupts behind its end of autocommit, a
`ROLLBACK` that a progress handler interrupts once, a `ROLLBACK` that the authorizer ignores, a main file opened
read-only beside a writable temp schema, a failed sync beside an interrupted or a denied `ROLLBACK`, and two
`ROLLBACK` statements that fail with different errors. It records each refusal, the syncs, the `ROLLBACK`
statements, the rollback hook's calls inside the call, the connection's state and a peer's `BEGIN IMMEDIATE`, then
removes its hooks and ends any transaction before it asserts.
`a_busy_reading_answers_busy_with_no_write_lock_taken_and_no_byte_written` makes the reading meet an index header
whose two copies differ beside a peer that holds the write lock: the call answers busy with no `BEGIN`, no sync and
the log's time unmoved.
`a_peer_that_empties_the_log_between_the_reading_and_the_lock_leaves_no_byte_to_write`: a peer's truncating
checkpoint between the reading and the lock leaves the call `Ok` behind the emptied log's two syncs and the
directory's, each named by its file, with record 2 read. `an_adopted_connection_s_rollback_hook_runs_once_for_the_second_write` reads one
call of the rollback hook beside a log that holds bytes, none beside an absent log, and no call of the commit hook.
`a_writer_that_takes_the_lock_behind_the_second_write_holds_the_pass_back`,
`a_failed_second_sync_of_the_log_outranks_a_held_pass` and `a_failed_second_sync_of_the_log_outranks_a_damaged_pass`
read the pass that meets a peer's write lock, and a failed sync of the log behind a held pass, which the case reads
to have copied its frame ahead of that sync, and behind a damaged pass.

The landed cases that record the step's statements and syncs read the new order exactly, each edited in a commit of
its own that names the old and the new expectation; the pull request's description lists them. The authorizers of
those cases record the reading as `wal_checkpoint = noop` and count, answer and deny the checkpoint statement alone,
so the `277` entry's denied checkpoint still denies the truncating statement. The recording sync function gains a
mode that fails the log's sync at 0 bytes alone, which the cases of a failed sync of the emptied log use so that the
pass still runs ahead of the failure they read; the `277` entry's case 10 keeps the mode that fails every sync of the
log, where the step stops at the sync of the log written again, copies no frame, and leaves the file's and the log's
bytes as they were. Its case 4 reads the log's time unmoved beside a writer, where the write lock answers busy, and
moved beside a reader. Its case 7 runs five legs. Two stand on the landed peer whose full checkpoint holds the write
lock while it waits for a reader: on a zero timeout the step answers busy at `BEGIN IMMEDIATE` with no checkpoint
statement compiled, and with a busy handler of the caller's own, which releases the peer and joins its thread, the
handler runs once ahead of any checkpoint statement and the call empties the log behind one run. Three stand on a
peer whose full checkpoint takes the checkpoint lock and waits at a holder's write lock, which the holder releases
before the call, so the step's pass meets the checkpoint lock alone: they keep the function's busy answer on a zero
timeout, its refusal at a denied read of the timeout, and its wait at that lock.

One wrong build turns no case red: a read and a write of each piece at one repeated or wrong offset, which leaves
the log's bytes and the count of the bytes written as they are; the diff shows each piece at its own offset. The frame
count taken from the file's length in place of the reading turns the several-pieces case's adopted leg red, since
its restarted log holds a frame or more past the counted frames. A write of a prefix of the log alone, such as its
first piece, writes back bytes equal to those it replaces, so the byte comparison cannot tell it; the count of the
bytes the thread wrote turns it red. The write bounded by the frame count alone, with no bound by the file's length,
turns the case of a log of one byte red: its read past the file's end answers at `sync the store's log`. A build that
ignores the reading's first column turns the busy-reading case red.
