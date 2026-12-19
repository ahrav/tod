# The first use writes the log again before it copies a frame, and a handle admitted beside such a log closes with no checkpoint until it has run it
Area: Local blob store

Behind one failed sync of a compartment's log, a blob store that is opened again could lose payloads that it
acknowledged earlier, in two ways. A put's sync of the log fails, the put answers its error, and the kernel holds
the failed pages clean: they stand in its cache and not on the device. The process ends with the log in place, by a
kill or by a clean exit while the device still fails, and a connection of the next process admits the log's frames
from the cache. First, at that handle's first put, the step of "A handle's first use empties a log that holds bytes"
copies those frames into the compartment's file; the engine syncs the log ahead of the copy, and that sync passes
and writes nothing. Until the file's sync the device holds no log that could repair a partial copy, so a power loss
inside the copy leaves the compartment without payloads it acknowledged, earlier ones and not the failed put's.
Second, a handle that only reads runs no step: its close, as the file's last, runs the engine's checkpoint, which
copies the same log the same way. Each loss also follows with no power loss, where the copying process ends inside
the copy and the kernel then drops the log's clean pages, under memory pressure or at a remount. A harness that
models the page cache, fails one sync call of a first process and ends a second process ahead of the writes that its selection picks
(the store-sync seat's branch `tod/tod-1/outside/explore-store-sync-faults/bet-3` at `4175f9f1`) read an
acknowledged payload absent in 12 of 3,544 rows through a first put and in 12 of 837 through a reader's close, and on
XFS over a failing device its author read acknowledged puts absent in 3 of 3 runs.

Two rules close both losses while the page cache still holds the log's pages when the second write reads them; limit 9
and the paragraph behind the limits state what stands where the kernel has dropped a page.

The first: under `Full`, where the first use finds that the log holds bytes, it writes the log again and syncs it
before its pass copies a frame. The first-use block opens the log by its name for reading and writing, with links
followed, as the read-only open of "A handle's first use empties a log that holds bytes" did: an entry that a writer
outside the crate puts in place of the log after the engine opened it would take the write, and the crate text's
section on the root's namespace leaves such a writer outside the store's promise. Ahead of the
step's pass it reads the log's frame count with `PRAGMA main.wal_checkpoint(NOOP)`, through the helper that the
reading behind a commit uses, and the page size with `PRAGMA main.page_size`; it runs `BEGIN IMMEDIATE` on the
compartment's connection, under that connection's own busy handler; it reads the log's header of 32 bytes and that
many frames, 24 bytes and one page each, through its descriptor in pieces of at most 1 MiB and writes each piece
back at its own offset, up to the log's length that the descriptor reads under the lock; it syncs the log through
that descriptor; and it runs `ROLLBACK` on every path behind
`BEGIN IMMEDIATE`. Only then does it run the step's pass, as "A handle runs every checkpoint itself, and each copies
every frame or none" (`292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, the blob store's entry;
the record store's entry 291 has the same title) has it, and the sync of the emptied log. The code judges no frame and holds no checksum. Under
`NoSync` no step and no second write run. Under the engine's busy timeout a first use can now wait about that
timeout twice, at `BEGIN IMMEDIATE` and at its pass; on an adopted connection that carries the caller's own busy
handler, `BEGIN IMMEDIATE` waits as long as that handler decides and the pass reads a timeout of 0, and a retry
behind a pass that restored that 0 finds no handler and answers at once at `BEGIN IMMEDIATE`. Neither figure bounds
the whole put. Beside a peer's running full checkpoint it waits at `BEGIN IMMEDIATE`, since that
checkpoint holds the write lock. The transaction of the second write ends in `ROLLBACK`, so a caller's rollback
hook on an adopted connection runs at each attempt of a first put under `Full` whose `BEGIN IMMEDIATE` takes the
write lock beside a log that holds bytes, also where that put answers `Ok`; an attempt that fails, answers busy or
is ignored ahead of the lock, at the reading, at the page size or at `BEGIN IMMEDIATE`, opens no transaction and
runs no `ROLLBACK`. The hook shows
no failed payload.

What the second write answers. An engine error of class busy of the reading, of the page size, of `BEGIN IMMEDIATE`
or of `ROLLBACK` is the step's busy answer: `Unavailable` with the detail `empty the compartment's log failed: busy
error, code 5`, or the engine's code 6 where a shared cache's lock answers, as the step's pass answers a busy error;
the handle stays usable, the first use stays owed, and the connection's unpinned cached pages are released, as the
step's other busy answers release them. A reading whose row has a nonzero status, or a frame count of -1, answers
busy with code 5; a count with its high bit set is a count, read as the engine's unsigned 32-bit count, though the
pinned engine's Unix index keeps a log below about 268 million frames ("The frame bound stands at the engine's Unix
index limit"), so that decode guards a count the engine does not reach there. A reading that returns no row
quarantines the handle at `empty the compartment's log`, class other, code 0. Behind a
busy `BEGIN IMMEDIATE` no byte is written; behind a busy answer of the pass the log has been written and synced. Every
other engine error of the four statements quarantines the handle at `empty the compartment's log`, as an engine
error of the step's statement does. A failed read, write or sync of the log quarantines the handle at `sync the
compartment's log` with the system's code, as a failed sync of the log does. The second write's failure is answered
through the block's own result, so the hold of "A handle's first use empties a log that holds bytes", which turns the
close checkpoint off behind a quarantining failure beside a log that held bytes, covers it. Where an authorizer of
an adopted connection ignores `BEGIN IMMEDIATE`, the connection stays in autocommit and holds no write lock; the
first use then quarantines at `empty the compartment's log` with no byte written, as the write path quarantines
behind an ignored `BEGIN`.

Why the write makes the log durable, and what the lock is for. On a file system where a write of the same bytes marks
a clean cached page dirty and a passed sync then writes it, and while the page cache still holds the bytes the commit
wrote, the write marks the log's pages dirty and the sync behind it writes them, whatever an earlier failed sync left
of them; limit 2 states ext4's default mount, where such a sync can pass and leave the pages off the disk, limit 6
what the evidence shows of this premise, and limit 9 a page the cache dropped. The frame count is the reading's,
taken ahead of the lock: a frame that a peer appends behind the reading stands behind that peer's own commit and its
sync, and a frame that a rebuild of the index exposes behind the reading stands behind no sync of this entry (limit
10). The write lock keeps a writer from starting the log again under the write, which would put new frames where old
bytes are written back, and it keeps out a peer's checkpoint that restarts or truncates the log, since those hold the
write lock too. A reader reads the same bytes throughout, and a peer's passive checkpoint copies the same bytes. The
lock is released ahead of the pass, which takes it again: a commit that lands between the two is synced by its writer
and copied by the pass. A peer's truncating checkpoint between the reading and the lock leaves a log shorter
than the count; the engine shortens a log only behind a checkpoint that copied every frame into the file and,
at the store's synchronous level, synced it, so the write stops at the log's length under the lock and leaves out no byte that still needs a sync. The
clamp takes a log that a writer outside the crate cut short the same way, with no check of why it is short; the pass
then runs over that log as it ran before this entry. The landed case
`a_pass_that_reads_a_short_log_fails_its_put_with_the_io_error` shows the engine's short-read error at the full
pass behind a commit; that the first use's pass over a log cut inside its frames answers the engine's I/O error at
`empty the compartment's log` and quarantines the handle rests on a read of the code, and that pass can copy the
readable frames ahead of the cut before it fails. Two
handles whose first uses overlap beside one log can meet this order: the one that takes the lock first truncates the
log behind its pass while the other waits at `BEGIN IMMEDIATE`. In the other order the waiting handle takes the lock
between the first one's `ROLLBACK` and its pass, writes the log back while that pass waits, and the pass then
truncates it; both orders end with the log emptied. The count is the frame count and not the file's length, since a log file can be far longer
than its frames: the bound of `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md` lets it reach 256 MiB, and a full pass keeps
the file's length. The form is the harness's prototype, commit `747e3d05` of the branch
`tod/tod-1/outside/explore-store-sync-faults/bet-3`.

The second: a connection that its handle admits beside a log that holds bytes keeps its close checkpoint held until
the handle's first use of that compartment is done. Behind the admission's checks, under `Full`, the handle reads the
log's length by its name, no link followed; a length that cannot be read counts as no log. Where the log holds bytes,
the connection keeps the setting that the admission holds during its checks, which runs no checkpoint at the close,
and the open compartment's entry keeps the close setting: the engine's default for a connection of the lazy open,
the caller's own for an adopted one. The first use puts that setting on the connection behind the sync of the
emptied log and ahead of the mark of the first use; an engine error of that call quarantines the handle at `empty
the compartment's log`, with the first use still owed. A connection admitted beside no log or an empty one takes its
close setting at once, as before. So a handle that only reads beside such a log, or whose first use there is still
owed, answered busy or failed, closes with no checkpoint and leaves the file's and the log's bytes as they stand; the
hold stops this connection's close checkpoint and undoes nothing that a failed step did. The next handle's first use
writes that log again and empties it where the log still holds bytes; where a busy or failed first use came behind
a truncating pass that answered 0, 0 and 0, the log is empty while no peer has filled it again, and the next first
use syncs it alone. Under `NoSync` nothing changes.

The hold stands where the admission finds a log that holds bytes, and it ends behind the first use. A connection
admitted beside an empty log can find, at its first use, a log that a peer has filled; no hold of this entry stands
there, and the block of "A handle's first use empties a log that holds bytes" holds the close checkpoint itself
behind every quarantining failure of its step and of the log's sync, the second write's among them. A build that held
the close checkpoint of every connection until its first use turned four landed acceptance cases red,
`repeats_write_nothing`, `refused_compartment_files`, `two_processes_build_one_compartment` and
`a_filesystem_error_is_unavailable_and_the_handle_stays_usable`, each at a check of the entries that a closed root
holds; that form is not taken. The step at a handle's first `get`, which would make a handle that only reads write to
the file and to the log, is not taken either.

What a handle's close runs, stated whole. A compartment's connection closes at the handle's drop, or earlier where a
failed put left it inside its transaction. As the file's last connection, under `Full`, that close runs no
checkpoint where the handle was admitted beside a log that holds bytes and its first use is not done; where its first
use quarantined at the second write, at the pass or at the log's sync beside a log that holds bytes, by the hold of
"A handle's first use empties a log that holds bytes"; where the function or the reading behind a commit answered an
error that quarantines the handle, by `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, while a
held-back pass or an engine error of class busy, code 5 or 6, leaves the setting as it stood; and on an adopted connection that came with its close
checkpoint held. In every other case it runs the engine's checkpoint, which copies the log into the file, syncs it
and, where that checkpoint passes and the connection keeps no persistent log (`SQLITE_FCNTL_PERSIST_WAL`, which an
adopted connection's caller can set), removes the log and the index: a handle whose first use is done, and a handle admitted beside no log or an empty one that only
read, or whose first use, beside a log that a peer had filled meanwhile, answered busy or quarantined ahead of the
second write, at the root's sync, at the log's open or at the read of its first byte. Each frame that this close
copies was written behind this handle's step or by a commit whose own sync of the log passed: a commit whose sync
failed is in no live index, and the step has emptied what stood before. A rebuild of the index, behind the first
use's reading or at any read before or during the close, the close checkpoint's own read of the index among them,
can bring such a commit's frames back into a live index; limit 10 states that window. A refused admission closes its connection as
before.

What a first-use step that answers an error leaves behind: the handle quarantined where the error quarantines, and,
where the connection's close checkpoint stays held (a connection admitted beside a log that held bytes, or one whose
step quarantined), the log and the index beside the file at its close; a connection admitted beside an empty log
whose step answered busy closes as the paragraph above states. Where the log still holds bytes, the next handle's
first use writes it again before it copies it. Where the error came behind a truncating pass that answered 0, 0 and
0, as a failed sync of the emptied log does, the truncation left the log empty while no peer has filled it again, and
the file holds the payloads by the sync of the checkpoint that copied them: this pass where it copied frames, or an
earlier checkpoint at the store's synchronous level whose sync moved the copied mark to the log's end, as "A
handle's first use empties a log that holds bytes" states. That every acknowledged payload stays readable is the
result of the replayed fault below, within limits 9 and 10, and no promise for every first-use error. The store-sync seat read this on its branch
`tod/tod-1/outside/explore-store-sync-faults/bet-7` at `b8eda1ba` (test code alone; replays of a device's write log
on XFS at every sector cut). In one process, where the device refuses writes through the faulted handle's close, the
earlier step copies the log, the file's sync fails, the put answers its error and the handle is quarantined, and a
filled compartment then reads 13 acknowledged payloads short until a later first put, in 231 of 263 images; with
the second write the same put answers the same error and no image lacks a payload, 0 of 396. On the same branch, on
the default branch at `1b656ea3`, a handle that opens beside a log left by a failed sync, reads once and closes loses
five acknowledged payloads in 10 of 54 images, since the engine's checkpoint at its close copies a log the device
never received; the hold is the repair of that row, and the seat's two prototypes of the second write alone do not
reach it. The seat's form whose zero counts these texts cite carries both the function of
`292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md` and this entry's second write, so its counts are evidence for the two together.

The losses of the store-sync seat's findings 27 and 28, a spool whose newest frames are lost behind the kernel's
cursor and a record store whose newest commits are lost behind the spool's acknowledged position, stand as
consequences of the same window in the intake spool and the SQLite record store, whose tickets of the same rule stand
beside this one; the seat's model no longer shows them on the default branch where the next open runs to its end.

The second write adds one exposure beside the crate text's sentence "storage that can damage neighbouring bytes of a
sector on power loss can damage committed frames of the log" (`crates/tod-blob-fs/src/lib.rs` 62 to 63 at the
entry's base; "Two durability modes" 8 to 10 in its own words): a commit exposes the log's last sector to such
storage, and the second write exposes each sector that its bytes touch, the header and the counted frames up to the
log's length under the lock, at each attempt of a first use that takes the write lock beside a log that holds bytes,
a retry behind a busy pass among them, frames that the device already held whole among them. The exposure also stands on storage whose writes are
powersafe: the engine's powersafe-overwrite default assumes only that a power loss during a write changes no byte
outside the bytes written, and the second write's own bytes are inside it. A power loss during the write of a
sector can leave that sector neither its earlier bytes nor the written ones, and those bytes can be the only
durable copy of an acknowledged payload, on a healthy log behind no failed sync as on one behind a failed sync. So
the promise under `Full` also needs storage that keeps, through a write that a power loss interrupts, each byte that
the write gives the value the device already holds; that covers a block whose cached bytes join the durable prefix
to bytes that a failed sync left in the cache alone. The order for callers in the crate text names that condition.

The ruling has one dissent. One seat of the decision panel keeps the first limit of "A handle's first use empties a
log that holds bytes" until a power cut during the second write of a healthy log has been run on the deployment's
class of volume. That run is owed ahead of the first deployment's ticket and is no part of this entry's ticket.

Eight sentences read narrower now.

| Sentence | How it reads now |
|---|---|
| `38-after-a-failed-sync-inside-commit.md` 4 to 5: "One limit stands: after a failed sync inside `COMMIT`, no live handle sees the transaction, but a later recovery of the file may apply it." | It stands. The next handle's first use behind such a recovery writes the log again and syncs it before its step copies a frame, and a handle that only reads there copies nothing at its close. |
| `38-two-durability-modes.md` 49 to 50: "the checkpoint at the last close of a connection that only read, since the engine checkpoints and removes the log at that close" | It holds for a connection admitted beside no log or an empty one whose handle only read, and that close removes the log and the index where its checkpoint passes and the connection keeps no persistent log. A connection that its handle admitted beside a log that holds bytes runs no checkpoint at its close until that handle's first use is done, and keeps the log; so does one whose first use quarantined at the second write, at the pass or at the log's sync beside such a log, by the hold of "A handle's first use empties a log that holds bytes". |
| The doc of `adopt`, `crates/tod-blob-fs/src/file.rs` 70 to 71 at the entry's base: "An accepted `adopt` leaves these settings changed and gives the caller's checkpoint on close back." | It gives it back at once beside no log or an empty one, and behind the handle's first use beside a log that holds bytes, under `Full`. |
| `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md` 5 to 6: "The handle opens the compartment's log by its name, as before, and reads one byte at the log's start through that descriptor, a buffered read." | It opens the log for reading and writing; where the log holds bytes it reads the frame count, writes the log's header and frames again under the write lock and syncs the log, and then runs the pass. The sync makes those frames durable on a file system where a write of the same bytes marks a clean cached page dirty, within limits 2, 6 and 9. |
| The same entry, 26 to 28: "Then the handle syncs the log through the descriptor it opened ahead of the checkpoint, which makes the truncation durable, and sets the mark of the first use behind that sync alone." | It holds for the second of two syncs through that descriptor; the first makes the frames it wrote again durable ahead of the copy, under the premise and the limits of the row above. Behind that sync and ahead of the mark the handle puts the connection's close setting back. |
| The same entry's first limit, 223 to 226: "beside a log that no passed sync covered, can leave the lost rows gone again or, where the lost commit grew the file, the whole compartment unreadable until a restore" | That state leaves for a log that a failed sync left unwritten and whose pages the page cache still holds when the second write reads them: the first use's own sync writes it ahead of the copy, and a reader's close copies nothing of it. The rest of that limit, the span between the truncation and the sync of the emptied log, stands, and so does its sentence that a frame that the page cache dropped behind the failed sync is copied unchecked (limit 9 below). |
| The ticket of `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, of the first-use step's case beside a peer's running full checkpoint: the build with no wait at a peer's checkpoint inside the function turns that case red at its second leg | The case's peer holds the write lock, where the first use now waits first, at `BEGIN IMMEDIATE`. The function keeps its wait at a peer's checkpoint lock, which the case `tests::first_use::passes::the_pass_waits_at_a_peers_checkpoint_lock_within_the_busy_timeout` holds. There the first use's `BEGIN IMMEDIATE` meets no held lock: a writing peer takes the write lock only behind the second write's `ROLLBACK`, at the first compilation of the truncating statement, and a checkpointing peer's full checkpoint then holds the checkpoint lock and waits for that writer. The pass answers busy behind a busy timeout of 0 or of 3 ms; under the engine's largest timeout its second compilation of the truncating statement releases the writer, and its statement runs behind the checkpointing peer's end and empties the log. |
| `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md` 240 to 241: "The form that avoids the first of these, a rewrite of the log's frames in place, is not taken, for the reasons below." | That form, weighed at 293 to 301 of the same entry, checked the log's checksum chain against the count and ran no checkpoint. This entry takes a rewrite in place ahead of the step's checkpoint with no check of a checksum, so a page that the page cache dropped behind the failed sync is still copied unchecked (limit 9); the risk to a healthy log that entry 263 names is limit 1 here. |

The evidence for the rules, by branch and commit. Each proof case of the file `crates/tod-syncfault/tests/failed_log_sync.rs`
on the branch `tod/tod-1/outside/explore-store-sync-faults/bet-4` at `74a923b5` runs a store's workload in two
processes under a library that models the page cache, fails one sync of the log in the first, and reads every
acknowledged write through the store's own `open` of the image that a power loss leaves. The harness requests each
cut at an event ordinal taken from a probe run and checks no replay's cut record against the planned event. On a build outside the
repository, by the ticket's account: with the stores of the default branch the ten proof cases fail; with builds of
the first-use step in all three stores, and of the function in the record store and the blob store, the three proof
cases that cut inside the next handle's copy fail and the other seven pass; with the second write built in all three
stores all 30 cases pass. The blob store's proof case of
`blob_store_keeps_its_puts_inside_the_next_handles_copy` is the one this entry turns. A sweep of that harness at
`4175f9f1` of the branch `bet-3`, which fails each sync call of a first process in turn and ends a second ahead of
the writes that its selection picks (each of them where the second process makes fewer than 80 events at the default
spread of 40; the sweep's settings are kept outside the repository, so this entry calls its cuts selected, not
exhaustive; the row counts include one run to the end for each failed sync setting and the runs whose first process
fails no sync), read these rows with an acknowledged payload absent:

| The second process | The first use of #263, and with the function | With the second write | With the second write and the hold |
|---|---|---|---|
| opens and puts three times into two compartments, the last a repeat (`blobs`) | 12 of 3,544, and 12 of 3,542 | 0 of 3,607 | 0 of 3,607 |
| reads once and closes (`blobs-getter`) | 12 of 837, and 12 of 837 | 12 of 837 | 0 of 391 |

Each sweep reads two or one row more, on every build, behind a failed sync of the root inside `create`, which
answered its error; those rows belong to limit 8 below. The ticket names two unit cases: the first use's
reading, `BEGIN`, `ROLLBACK` and truncating statement in that order, with the log's modification time unmoved at the
reading and at `BEGIN` and moved at `ROLLBACK` and at the truncating statement; and a handle that only read beside a
log closing with the file's and the log's bytes as they were, behind which a handle whose first put passed closes with
no log left. The pre-PR review added four: a peer's truncating checkpoint at the first use's `BEGIN`, behind which
the put passes with no fault; a log of more than 1 MiB, beside which the thread writes as many bytes as the log holds between `BEGIN` and `ROLLBACK` by its
count of written bytes, a count that shows the volume and not each byte's offset, and every payload of which a later handle reads from the file; a
handle admitted under `NoSync` beside a log that holds bytes, whose close removes the log; and an ignored `BEGIN
IMMEDIATE`, which quarantines with no byte written. By the lead's ruling on the landed cases that the second write
moves, two more cases hold what three edited legs held on the base and no longer reach: the pass's wait at a peer's
checkpoint lock, which ends at a busy timeout of 0 at once, ends at a timeout of 3 ms with a busy answer, no
fault and at most 3 runs, a leg that holds the busy answer and that upper count and shows no wait of any length, and under the engine's largest timeout waits until that peer ends and then empties the log; and a
checkpoint statement that an authorizer denies or ignores at the first use, which quarantines with no frame copied. The leg of
an interrupt at the pass's read of the busy timeout runs beside the peer's log alone, with no reader and no peer
checkpoint. The review of the pull request added five: a handle admitted beside an empty log whose first use fails
behind a peer's commit, at a denied `BEGIN IMMEDIATE`, at a denied truncating statement or at a sync of the log that
a device refuses, turns its close checkpoint off and closes with the file's and the log's bytes as they were; the
first use's `BEGIN IMMEDIATE` waits at a peer's write lock under the handle's busy handler and goes on; beside a log
file longer than its live frames, the thread writes as many bytes as the header and the counted frames hold between
`BEGIN` and `ROLLBACK`, by the same count of volume; an ignored `ROLLBACK` of the second write, behind which the
pass meets the handle's own transaction and answers busy with code 6; and the decoder of the reading, on synthetic
rows of a count of 2^31 frames or more and of the busy and uncounted rows.

The probe of the pull request ran the harness over this entry's code on one host, three runs of each test binary
with the same result. Of the nine blob store cases at `74a923b5`, 8 pass on the base `ba3d7c01`, where the proof
case of `blob_store_keeps_its_puts_inside_the_next_handles_copy` fails, and 9 pass with this entry's code. Of the 45
blob store cases of `failed_log_sync.rs` on the branch `bet-11` at `205ed118`, 41 pass on the base, which fails that
proof case and those of `blob_store_keeps_its_puts_inside_the_copy_behind_a_reopen_of_a_filled_compartment`,
`blob_store_keeps_a_filled_compartment_inside_the_next_starts_copy` and
`blob_store_keeps_a_filled_compartment_inside_the_next_starts_copy_behind_a_close_on_a_failing_device`, and 45 pass
with this entry's code. One sweep of `blobs-getter` with the binary at `74a923b5` and its default settings read an
acknowledged payload absent in 74 of 12,320 rows on the base, 62 inside the reader's close and 12 behind a failed
`create` (limit 8), and in 12 of 6,588 rows with this entry's code, the 12 behind a failed `create`. The probe
planted 52 defects in the code of the two rules, one at a time. The crate's cases caught 42 of them, and 48 with
four cases and one assertion that the probe added: a denied `ROLLBACK` of the second write quarantines at the step;
a reading that answers no frame count, beside a peer's write lock and an index header whose two copies differ,
answers busy and compiles no `BEGIN`; a handle admitted beside a log that a peer empties ahead of its first put
takes its close setting at that put; beside a file of 4,096-byte pages the thread writes each counted frame whole;
and beside a log past 1 MiB the thread makes two write calls or more. Four planted defects turn no case red: the
log's sync moved ahead of the write; `ROLLBACK` moved ahead of that sync; the sync of the emptied log left out
behind the pass beside a log that held bytes; and a failed write that returns with its transaction open, which the
write path's cleanup rolls back in the same put. The first three rest on a read of the code, as limit 6 states.
The 45 cases also pass on a build whose second write runs no sync, since the engine syncs the log ahead of its copy.

The mutation runs of the pull request ran cargo-mutants 27.1.0 with `.cargo/mutants.toml` over `write.rs`,
`file.rs` and `lib.rs` of the crate on one host, each mutant judged by the crate's cases under nextest, two runs
at the stage's head with the same verdict for every mutant. The tool lists 245 mutants in the three files, 224 of
which build, and 23 on the lines this entry's code changes, all of which build. Every case passes under 20 of the
224 with the base's cases and the landed cases' edits alone, 7 of them among the 23; under 9 with this entry's
cases, none among the 23; and under 7 with two cases that the stage added. In `empty`, the guard
`busy_class(&error)` read as `false` answers a busy error of the pass with the cached pages kept. The landed case
of a shared cache's lock at the step meets that lock at the second write's reading since this entry, so no case
reached the guard. The case
`a_pass_that_a_shared_cache_locks_behind_the_second_write_releases_the_cached_pages` starts a sibling's read on
the shared cache at the second write's `ROLLBACK`, through a rollback hook of the adopted connection: the pass
answers code 6, the put answers busy with no fault, the log keeps its bytes, and the next `get` reads the changed
frame from the log. `root_fault` read as `None` is a function of the default branch at this entry's base, which
the crate's cases did not call; the case
`the_root_fault_names_a_failed_open_of_the_root_and_a_root_that_opened_has_none` reads it. The seven that stay
stand on lines this entry leaves as they were: the five of `file.rs` and the handler's `<` read as `<=` in `pass`,
as the pull requests of the entries 263 and 292 answer them, and the same guard of `empty` read as `true`, which
releases the cached pages ahead of a quarantining error too and gives every put the same answer. Six mutants run
to the time limit and stand outside that count: four under which no put stores a row, as the section "Mutation
decisions" of `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md` states three of them, and two of the
handler in `pass`, as the pull request of entry 292 states them. The tool lists no mutant for a statement's text,
the order of two calls, a call's argument or a constant's use, so the probe's planted defects stand for those.

This entry corrects two sentences of `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`,
which keeps its bytes. Its limit 8 says that no case of that entry runs under `NoSync`; the case
`tests::first_use::passes::under_nosync_the_lazy_open_runs_no_automatic_checkpoint_and_the_passes_run` does. Its
paragraph on the cases counts eighteen unit cases of the module `tests::first_use::passes`; at this entry's base
the module holds twenty unit cases and three cases of the image's replay.

Ten limits stay.

1. Storage that tears a sector. The second write puts each sector that its bytes touch at the risk that a commit
   puts on the last one, at each attempt that takes the write lock, on storage whose writes are powersafe too, since the damage it risks lies inside the bytes written and
   can reach the only durable copy of a payload on a healthy log. No run cut power during it.
2. ext4's default mount. There a failed sync can leave blocks that a later write of the same pages does not bring to
   the disk although its sync passes; a measurement on a failing device showed it for all three stores, and with the
   log written again the harness's author read a spool that still did not open on ext4, in 1 run. The first
   deployment keeps its stores on XFS.
3. A healthy log is written again. The first use cannot tell a log that the device holds from one it does not, so
   every first use beside a log that holds bytes pays the write and the sync, and so does each retried first put
   that takes the write lock while the first use stays owed, behind a busy pass among them; a retry that answers busy
   at the reading, at the page size or at `BEGIN IMMEDIATE` writes no byte of the log and runs no sync of it, though
   it syncs the root and compares its identity, as every first-use attempt does. By the code, each such first use reads and writes
   the smaller of 32 + frames x (page size + 24) bytes and the log's length under the write lock, from `BEGIN
   IMMEDIATE` to `ROLLBACK`, and syncs the log once more; beside a log file longer than its live frames it writes as
   many bytes as the header and the counted frames hold, by the count of written bytes of the case
   `beside_a_log_longer_than_its_frames_the_first_use_writes_the_counted_bytes_alone`. The piece of 1 MiB
   bounds the buffer; the bytes written and the time the lock is held grow with the log. The ticket reads, for a
   prototype build outside the repository on its author's host at a load average of 3 to 4 on 8 cores, a first put
   beside a log of 111 frames at a median of 6.5 ms where it took 5.2 ms, and beside 1,005 frames 11.1 ms where it
   took 7.9 ms, 7 runs each; no range was kept, and no larger log, no other class of volume and no build of this
   entry's head was timed.
4. A log left by a reader. A handle that only reads beside a log that holds bytes leaves the log and the index beside
   the file. The hold belongs to each connection: a handle's first put into that compartment empties the log into
   the file, and its connection's close as the file's last, where its checkpoint passes and the connection keeps no
   persistent log, removes the log and the index; a handle that only read and closes last keeps both, also behind
   another handle's first put, and the hold keeps the log's bytes as they stand, which can include the frames of a
   commit whose sync failed that a later recovery indexes, as `38-after-a-failed-sync-inside-commit.md` states. While
   a log left this way holds bytes, the first attachment of the compartment's index after every earlier attachment has
   detached, in this process or another, rebuilds the index, and so does an attachment that finds the index's header
   malformed; an open that joins a live, valid index reuses it. The rebuild reads the log's valid frames once, by the
   engine's recovery of the index (a count from its source, not a measured time), until a first put empties the log.
5. The close of a handle admitted beside an empty log. Unless the adopted connection came with its close checkpoint
   held, or a quarantining error at the bound or behind a commit set the hold, it runs the engine's checkpoint, which reports no result, as
   `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md` states, also where the handle's first use answered busy beside a log that
   a peer had filled meanwhile. It copies frames that stand behind their writers' passed syncs, and frames that a
   rebuild of the index exposed (limit 10); a peer whose engine
   runs its own automatic checkpoint is that entry's first limit.
6. The evidence. The first unit case shows the write by the log's modification time and the order by the recorded
   statements. The edited case `a_failed_sync_behind_the_checkpoint_quarantines_the_handle` links the log's name to
   `/dev/zero`, so the second write writes no byte and the device refuses the sync: it shows that a sync of the
   descriptor opened at the log's name runs ahead of the pass and that its failure stops the pass, and it syncs no
   byte written again. No unit case observes a sync that
   passes, that the sync stands behind the last write and ahead of `ROLLBACK`, or what the device holds, and that
   placement rests on a read of the code. A power-loss image cannot single out the adapter's sync either, since the
   engine syncs the log itself ahead of its copy. The proof cases and the sweep model the page cache, and the
   harness counts every write as dirtying its pages, whatever bytes it writes: their zero rows take the second
   write's premise, that a write of the same bytes makes a clean page dirty, as given, and only the runs on a real
   device bear on the kernel's behavior, with limit 2 for ext4. On XFS over a failing device the harness's author
   read acknowledged puts absent in 3 of 3 runs on the step alone and in 0 of 2 with the log written again, on a
   prototype build outside the repository; those two runs are the one reading of the premise on a real kernel, and
   they used a failing device, cut no power and ran without the hold. `adopt`
   beside such a log, a log that holds the frames of two failed puts, and a writer of a second process that commits
   during the write ran in no row of the harness; the write lock orders the last. No run ended a process inside a
   copy and then dropped the log's pages: the loss with no power loss is read from the mechanism of the harness's
   rows with an open handle.
7. `NoSync`. No step, no second write and no hold run: the mode promises nothing after a power loss.
8. A failed `create`. Behind a failed sync of the root, `create` answers its error, and a later `open` of that root
   can pass while the root's entries stand in the kernel's cache alone; the sweep reads those rows on every build, and
   they are no part of this entry.
9. A page dropped ahead of the write. Where the kernel drops a clean page of the log between the last rebuild
   of the index (at the admission, where no other connection holds it) and the second write's read, the write reads the device's older bytes back, writes them again,
   and the pass copies them unchecked, as "A handle's first use empties a log that holds bytes" states of its own
   copy. For a handle that reads long before its first put the window is that long.
10. A rebuild of the index behind the reading. The first use reads the frame count ahead of `BEGIN IMMEDIATE`, and the
   pass reads the index again under its own locks. Where a connection rebuilds the index between the two, as one does
   that finds the index's two header copies apart behind a peer that a kill stopped inside its write of the header,
   the rebuild can expose frames past the count, such as those of a commit whose sync failed, and the pass copies
   them with no second write behind them; a rebuild at a read before or during a close that runs the engine's
   checkpoint, that checkpoint's own read among them, exposes them to that copy the same way. The engine refuses a
   checkpoint statement on the connection that holds the write transaction, so the compartment's connection cannot
   read the count under its own lock; a second connection could read it there, and its reading answers busy where
   the index needs a rebuild, since a rebuild needs the write lock. A reading taken again behind `ROLLBACK` leaves
   the same window between that reading and the pass. No run made a rebuild inside that window. A form that closes it
   needs more code than the ticket's stop of 75 changed production lines allows; the review lane of this entry's
   pull request put it to the lead.

What limit 9 leaves, as the store-sync seat showed it on 17 December. The second write makes durable what the page
cache holds when it reads the log. Behind a failed sync of the log that left its pages clean, on a host that stays
up, the engine of the next start admits the log's frames from the page cache. Where the kernel drops those clean
pages between that admission and the second write's read of them, the write reads the device's bytes and writes
them back, and the pass behind it copies frames that the index admitted and the device never held. The store then
lacks acknowledged payloads at every later start, with no power loss and with one process on the root. The seat's
test binary `dropped_log_pages` on its branch `tod/tod-1/outside/explore-store-sync-faults/bet-12` (test code
alone) read for this store 16 of 30 acknowledged payloads absent where the pages leave inside the step, and 30 of
30 where a handle reads ahead of its first put; its controls, which drop no page, lost none. This entry states
that window and leaves it open. A ticket of its own closes it for this store ahead of the first deployment, in the
form that the decision panel ruled on 17 December: under the write lock the step reads the engine's index header,
which holds the count of admitted frames, the log's salts and the checksum of the last admitted frame; it goes on
only where the log header it read holds those salts and the running checksum over the frames it reads, at that
count, equals that checksum; and where they differ it refuses the first use with nothing copied. In this store the
step runs at the first put, so the window lasts as long as a handle reads a compartment ahead of its first put;
that ticket moves the step to a handle's first use of a compartment of any kind, a read among them.

Outside this entry: the record store and the intake spool, whose tickets of the same rule stand beside this one; the
batch put; a repair on ext4; the power cut on the deployment's class of volume; a check of the log's checksums; and
the step at a handle's first `get`.
