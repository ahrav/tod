# The stores wait for the write lock by a fixed poll of 1 ms
Area: SQLite record store

This entry records the form of #451 for the SQLite record store (`crates/tod-store-sqlite`) and the local blob
store (`crates/tod-blob-fs`) under one area, as `408-the-three-stores-keep-their-statements-compiled.md` stands for
three stores under one. For a connection that a store opens itself it replaces the sentences of the entries of #38,
#291 and #292 that it quotes under "The landed sentences"; each quoted sentence keeps its bytes, and for a
connection that a caller hands in it stands as the landed entries leave it.

An *own connection* is one that the store opened itself: `SqliteStore::open` or `create`, and the blob store's lazy
open, `FsBlobStore::opened`. An *adopted connection* is one that a caller handed to `SqliteStore::from_connection`
or to `FsBlobStore::adopt`. *The engine's timeout* is the engine's own busy handler under `sqlite3_busy_timeout`,
which both adapters set to 5,000 ms on an own connection before this entry. *The handler* is the busy handler this
entry adds, and *the wait* is the bound it holds.

## The form

**The handler.** One function in each adapter, private to its crate and beside the crate's `PAUSE` of 1 ms, installs
the handler on a connection by a wait through the binding's `Connection::busy_handler`: `store::poll` in the record
store and `write::poll` in the blob store. It is the crate's one installation of the handler: the open, a pass and the
cases of `src/tests.rs` call it. The engine hands the handler the number of calls it has made for it, and sets that
count to 0 at each step of a statement, at a handler's installation and behind each prepare. At a count of 0 the
handler notes the time, and it keeps that start at a higher count. While less than the wait has passed since then, it
sleeps `PAUSE` and lets the engine try again; from then on it gives up, and the engine answers busy. Its body calls
the monotonic clock and the pause alone and interrupts nothing.

The record store installs the handler in `open_file`, in the place of `busy_timeout(BUSY_TIMEOUT)`, so the open's
checks, a pending layout step and the `BEGIN IMMEDIATE` of the open's step wait under it; `create` opens its file
through `open_file` too. The clean-up connection of a refused open, which `clean_empty_log` takes from `open_file`
and sets to a zero timeout by the engine's call, ends at that zero. The blob store installs the handler in the lazy
open, behind its `open_file` and ahead of the admission's first statement. The blob store's `open_file` keeps its
`busy_timeout(BUSY_TIMEOUT)`: `build` opens its private file through it, and the crate's unit tests take from it the
connections they hand to `adopt`. A failed installation answers `Failed` at the step `set the busy timeout`.

**The wait, and a pass on each kind of connection.** The handle keeps the wait as one field, `wait`, of its inner
state: of `Inner` in the record store and of `Compartment` in the blob store. The field holds `Some(BUSY_TIMEOUT)`,
5 s, on an own connection and `None` on an adopted one, so it is also the kind of the connection. A pass takes it as
an argument:

- On an own connection the pass's wait is the handle's wait, and on every path behind the installation of the pass's
  own handler the pass installs the handler again with that wait.
- On an adopted connection the pass's wait is the timeout that its first read of `PRAGMA busy_timeout` returned, and
  the pass puts that timeout back with the binding's `busy_timeout`.

Both reads of `PRAGMA busy_timeout` stay on both kinds, ahead of the pass's statement and behind the restore: the
second clears a pending interrupt. An error of the installation behind the statement is the pass's error where the
restore's error stood, in the same order of precedence.

The record store's `room` and `copy` hand the field to `store::checkpoint`. The open's step runs before a handle
exists, so `enter` hands `Some(BUSY_TIMEOUT)` and `adopt` hands `None` to `validate`, which reaches `truncate`
through `empty_log`. In the blob store the put's pass at the bound, `copy` and `empty` hand the compartment's field to
`pass`. A compartment that the lazy open opens again behind an adopted connection that the handle closed is an own
connection. The form adds no line of a production file that is compiled for tests alone: a case that needs another
wait goes through one helper of its test module, `set_wait`, which writes the field and installs the handler by the
crate's function with the same value.

## What a caller sees

On an own connection, the handler sleeps 1 ms between retries and measures its 5-second wait from its first call
in the statement step. `PRAGMA busy_timeout` reads 0. If a put exhausts its wait at `BEGIN IMMEDIATE`, it returns
`Unavailable` with `fault()` none and the detail `begin the write failed: busy error, code 5`. If the log has reached
its byte bound and the checkpoint exhausts its wait before `BEGIN IMMEDIATE`, the kind and fault are the same, but
the detail is `copy the compartment's log failed: busy error, code 5`. The measurement read 0.20 in 100 of a processor
for a waiting handle against 0.02 under the engine's timeout. An adopted connection keeps its caller's timeout.
No public item, port, statement, write or sync changes.

## A limit: a compile under a held lock

The engine also sets the count to 0 at each checkpoint call and inside the compile of a `PRAGMA`, ahead of that
compile's schema read. A compile of any other statement inherits the count from the last step. At zero the handler
starts a new wait; at a positive count it uses the previous start time. When the handler gives up, SQLite sets the
count to -1. Until the count resets, SQLite returns busy on a lock conflict without calling the handler or reading
its clock.

On an own connection of either store the first statement behind the installation is a `PRAGMA`: `synchronous` in the
record store, and `mmap_size` and then `synchronous` in the blob store. The compile of `synchronous` reads the
schema and waits under the handler from a count of 0. Behind it the connection holds the main file's shared lock for
its life, so no connection takes the lock that blocks a read, and both stores refuse a file outside the write-ahead
log.

The probe of #451 read these rows, one run each. Beside a further connection that held the main file's exclusive
lock for 200 ms, `SqliteStore::open` answered `Ok` in 206.1 ms; beside one that kept the lock, it answered `Failed`
at the step `set synchronous to FULL` in 5,000.8 ms. The blob store's lazy open read 202.2 ms and 5,000.9 ms. On a
rollback-journal file with two raw connections and `store::poll` at 300 ms, the first compile of a `SELECT` behind a
`BEGIN IMMEDIATE` that gave up answered busy in 0.024 ms under an exclusive lock, and the same compile again in
300.1 ms.

Two changes would reach the limit: one that puts a statement other than a `PRAGMA` first on an own connection, and
one that lets a store serve a rollback-journal file. The probe did not try a recovery of the index by another
connection while a handle is open.

## What was weighed

The engine's timeout sleeps by a table of rising pauses, up to 100 ms at a time, and answers busy once its sleeps
reach the timeout. Beside a writer that never pauses, a waiter that sleeps 100 ms at a time can sleep to the bound
while the lock changes hands under it.

A busy handler, and no loop around each `BEGIN`. The intake spool polls in its `begin` by a loop that reads the
timeout, sets it to zero and sets it back around each write's `BEGIN IMMEDIATE`: three engine calls more for each
write, and no other statement covered. The handler adds no call to a write that meets no lock and covers every
statement of the connection. A pass's own handler fits neither: it interrupts its connection and counts from the
pass's start.

## The measurement

An independent measurement read both forms on one host, with a scratch form of which no line landed; its programs
stand on the branch `tod/tod-1/outside/use-adapter-author/bet-30` at `8f97b5fc`. Two of its rows, at the default
branch's `be926686`:

| Reading | The engine's timeout | The poll at 1 ms |
|---|---|---|
| A process for each handle: a worker of the kernel holds a lease (it renews 10 s behind a grant of 30 s and passes every 5 s) beside 0 to 3 writers that never pause and a seeking worker; seven cells, two plays of 150 s. Leases taken of runs made | 11 of 14 | 0 of 14 |
| A `put` of the blob store that starts 2 ms into a lock held 60, 140 and 240 ms returns behind the lock's release in | 22.3, 42.5 and 92.6 ms | 2.9, 3.0 and 1.9 ms |

The decision panel's question on this form holds the other rows.

## What waits

Each waits until a measured row brings it forward: how a worker learns that its lease was taken, fairness among
waiters, which neither form gives, and an interval other than 1 ms.

## The landed sentences

Each sentence below is quoted whole and word for word from the place named, joined across its line breaks, and keeps
its bytes there. What holds now is one rule: for an adopted connection each sentence stands as the landed entries
leave it, and this entry changes nothing there; on an own connection the wait is the handle's 5 s under the handler,
the pragma reads 0 at both of a pass's reads, and the handler's second installation stands where a pass set the
timeout back. The lazy open installs through the binding's `busy_handler`, and no production file of the crate's
`src/` installs another hook. The cases B2, B5 and B7 of the blob store read as #451 turns them, and the new case of
each adapter waits on a wait as B5 does.

- `38-a-compartment-s-file-is-checked-as-the-record-store-s-file-i.md`, 4 to 6: "`adopt(compartment, connection)` is the public seam that runs the checks on a connection the caller opened and installs it as the compartment's connection; the lazy open is an engine open without the create flag, with a busy timeout of 5 seconds, followed by the same checks." Now: the lazy open is an engine open without the create flag, with the handler of `write::poll` at a wait of 5 seconds in the place of the busy timeout, followed by the same checks.
- `38-a-handle-s-lock-and-its-open-compartments.md`, 4 to 6: "One mutex guards a handle's compartments, held through a building's syncs and through a `BEGIN IMMEDIATE` that can wait the 5-second busy timeout, so a put that waits on another process's writer in one compartment delays the handle's calls in its other compartments; a worker that needs them apart takes a handle of its own." Now: on a compartment of the lazy open the `BEGIN IMMEDIATE` waits under the handler, up to its 5-second wait from its first call in the step; on an adopted one it waits the caller's timeout. The lock and what it holds back stand.
- `38-a-repeat-is-found-by-comparing-bytes-in-the-engine.md`, 27 to 29: "A busy probe or a busy `BEGIN` after the 5-second timeout is `Unavailable` and leaves the handle usable, since neither has begun a write; every other engine error of the probe, the upsert, the second probe and `COMMIT` quarantines." Now: on a compartment of the lazy open the 5-second timeout is the handler's wait of 5 seconds; the answer and the quarantine stand.
- `291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, 42 to 46: "On every path behind the handler's installation it puts the busy timeout back with the binding's call, which puts the engine's own handler back, or none at a timeout of 0, and reads `PRAGMA busy_timeout` once more, a statement that clears a pending interrupt." and "The handler gives up at its first call where the function is not patient; where it is patient it sleeps `PAUSE`, 1 millisecond, and lets the engine try again until the busy timeout has passed since the function began." Now: on a connection of `open` or `create`, `store::checkpoint` takes the handle's wait; on every path behind its handler's installation it installs `store::poll` again with that wait in the place of the binding's `busy_timeout`, and reads `PRAGMA busy_timeout` once more; a patient pass lets the engine try again until the handle's wait has passed since the function began.
- `291-`, 307: "The function installs a busy handler for the length of its statement, reads the timeout once ahead of it and once behind its restore, and sets it back; it sets no other setting." `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, 385: "The function installs a busy handler for the length of its statement, reads the timeout ahead of it, sets it back behind it and reads it once more; it sets no other setting, and the exception for a failure that quarantines stands." Now: both reads stand on both kinds; on an own connection the setting back is the handler's second installation with the handle's wait, and both reads read 0.
- `291-`, 311: "The handler and the loop measure from one start, the function's first line, against the busy timeout read there; once it has passed neither waits again, so the step waits about one busy timeout, about 5 seconds in `open`." The entry of #293 replaced the figure of this sentence. Now: on a connection of `open` the start is the function's first line and the bound is the handle's wait of 5 seconds, which the function takes from its argument where it read the busy timeout before.
- `291-`, 319 to 321: ""sets no checkpoint pragma" (#19:109) holds for `from_connection`; `open` and `create` set `wal_autocheckpoint` on the connection they make, as they set its busy timeout." Now: `open` and `create` set `wal_autocheckpoint` on the connection they make, as `open_file` installs the handler on it in the place of its busy timeout.
- `292-`, 38 to 43: "On every path behind the handler's installation it then puts the busy timeout back with the binding's call, which puts the engine's own handler back, or none at a timeout of 0, and reads `PRAGMA busy_timeout` once more, a statement that clears a pending interrupt.", "The connection then holds the busy timeout it held before and no pending interrupt." and "Where it is patient, it sleeps one pause of 1 millisecond, `PAUSE`, and lets the engine try again until the busy timeout that was read has passed since the function began." Now: on a connection of the lazy open, `pass` takes the compartment's wait; behind its statement it installs `write::poll` again with that wait and reads `PRAGMA busy_timeout` once more, so the connection then holds the handler with the compartment's wait and no pending interrupt; a patient pass lets the engine try again until the compartment's wait has passed since the function began.
- `292-`, 195 to 197: "The function's busy handler needs no feature of the binding, and the busy timeout that the lazy open sets installs one through the same engine call, so the line allows this one call, as the spool's entry reads its own rule; it allows no other hook." Now: the lazy open installs the handler of `write::poll` through the binding's `busy_handler`, the call that the function's own handler takes, and no production file of the crate's `src/` installs another hook.
- `292-`, 311 to 316: "A pass that a reader behind the log's end holds back, behind a put past the threshold on a connection of the lazy open, leaves the mark at 0, the file's bytes as they were and the busy timeout at 5,000 ms, and runs again and whole once the reader has left; an image of the saved file with the pages of the saved log's frames above the saved mark written over it, and no log, answers every payload acknowledged ahead of the save, and an image whose mark stands at the reader's snapshot, as the automatic checkpoint left it, lacks the three payloads of the early pass." Now: that case, B2, reads the compartment's wait at 5,000 ms and the pragma at 0 behind the held-back pass, and a put beside a lock that another connection holds for 100 ms then answers `Ok`.
- `292-`, 338 to 340: "At a bound of 1 byte and a busy timeout of 25 ms a pass beside a reader behind the log's end answers held back no sooner than that timeout, which is the one case that waits on a busy timeout." Now: that case, B5, sets the compartment's wait to 25 ms through `set_wait`, waits it out, and reads the wait at 25 ms and the pragma at 0 behind the pass; the new case of each adapter also waits on a wait.
- `292-`, 353 to 355: "At a bound of 1 byte and a busy timeout of zero a pass beside a reader at the log's end copies every frame, answers busy at the log's restart with no fault and with no payload written, and lets the same put through once the reader has left." Now: that case, B7, sets the compartment's wait to zero through `set_wait`.
- `292-`, the row of its table on `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md` 70 to 72: "For these the engine calls the connection's busy handler, so the statement waits as long as the connection's busy timeout allows (5 seconds on a connection the store opens itself, the caller's on an adopted one) and then answers busy 1 with the log's frame counts." Now: on a connection the store opens itself the pass waits as long as the compartment's wait of 5 seconds allows; on an adopted one, as long as the caller's timeout allows. The right cell of that row, `292-` 386, states the handler and the answer that stand on both kinds.

The same rule holds for every further sentence of `291-` and `292-` that `grep -n -e 'busy timeout' -e 'busy$' -e 'restore'` finds, on lines 40, 53, 58, 122, 158, 171, 193, 194, 206, 214, 217, 268, 269, 309, 310, 314, 316, 337, 342 and 343 of `291-` and lines 36, 54, 55, 56, 62, 121, 131, 167, 205, 208, 211, 213, 230, 240, 241, 244, 329, 335, 345, 350, 357, 379, 380, 387, 389, 390 and 392 of `292-`.

It holds too for every other landed entry that gives 5 seconds as the busy timeout of a connection that the record store or the blob store opens itself: `190-the-store-s-form-level-is-raised-at-open.md` 72, `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md` 71, 312 and 315, `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md` 108, `279-create-syncs-its-names-before-the-layout-commits.md` 128, `293-the-first-use-step-writes-the-log-again-before-it-copies-a-f.md` 255, `347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md` 178, `348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md` 62, `349-the-first-open-compares-the-log-with-the-engine-s-index.md` 160, `364-the-record-store-s-third-layout-step-puts-pending-events-in.md` 159, `368-the-host-s-clock-the-service-line-and-the-count-of-passes.md` 117, `392-the-loop-ends-unhealthy-at-the-eighth-failed-read-of-the-sto.md` 35 and `419-the-tasks-at-the-restart-bound-are-a-third-due-entry.md` 248 and 250.

The specification's sentence at #19:108, "On every connection `synchronous=FULL`, set and read back by the
constructor, and a busy timeout of 5 seconds.", keeps its bytes and reads by the same rule: on a connection that a
store opens itself the 5 seconds are the handler's wait and `PRAGMA busy_timeout` reads 0, and an adopted connection
keeps its caller's timeout.
