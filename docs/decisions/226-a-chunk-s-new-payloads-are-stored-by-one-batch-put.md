# A chunk's new payloads are stored by one batch put
Area: Local blob store

The blob store port gains `put_batch(compartment, payloads) -> Result<Vec<ContentHash>, PortError>`, for one
compartment, with a default body. The port's sentence is the one ruled under `ask:c24-batch-put`, and no other:
on `Ok` every payload of the batch is stored as `put` stores it, the hashes stand in input order, and the
compartment keeps one blob a hash; an `Err` leaves open which of the payloads were stored, as a failed run of
puts does. The sentence of `put` keeps its words. The kind of a batch's `Err` is that of the step that failed:
under the default body, the kind of the `put` that failed, returned unchanged, with the payloads ahead of it
stored (Q22 of issue 213). A repeat of the batch is safe, since a payload that a failed call stored is a repeat
and keeps one blob.

The default body calls `put` once a payload in input order, stops at the first `Err` and returns it, and
answers `Ok` with no hash for an empty batch. A default body keeps the port's other `impl BlobStore` blocks as
they stand, 22 of the 23 at the merge base `6a9d755f`: the judged hand-over cases reach the blob store through a
wrapper of their own, and the kernel's
cases that count blob calls through doubles, and a required method would break each of them. Its cost: a store
behind a wrapper that has no override, or an adapter with no override, stays at one sync a payload with every
test green. The sync falls where the store syncs a put: a `FsBlobStore` in the full mode behind such a wrapper
pays one commit sync for each new payload, the default body adds no sync of its own, a payload the file already
holds takes no commit, and the in-memory store syncs nothing. The file adapter, `FsBlobStore`, alone overrides
the method.

## The file adapter's batch

Its own sentence, which the crate's documentation states and the port does not: of a batch's payloads that are
new at the write lock, all are stored or none, and no earlier blob changes. The sentence is scoped as `put`'s
"whole or absent", to a failed step and a killed process; the default body cannot keep it, so it is no sentence
of the port. In order:

- An empty batch answers `Ok` with no hash and makes no engine or filesystem call, on a quarantined handle too.
- A quarantined handle answers `Unavailable` for every batch that holds a payload, before any engine or
  filesystem call and without hashing a payload: the sticky fault is read behind the empty batch's return and
  ahead of the hashing, and the locked check of the write path stays for a fault set during the hashing (the
  ruling on the review's finding C6). No case observes the hashing, which has no seam; the answer is the same
  `Unavailable` either way.
- The compartment's file is opened or built, and the handle's first-use syncs run, through the path `put` uses;
  a batch of payloads that the file all holds answers only behind them.
- Each payload is probed outside a transaction. The probe is advice: where the file holds every payload, the
  batch takes no write lock, commits nothing and answers the hashes.
- Otherwise the batch is one `BEGIN IMMEDIATE` transaction at the handle's sync level: for each payload that the
  first probe did not find stored, in input order, the upsert and a second probe of the written row, then, behind
  the last upsert, one more probe of every row of the call other than the last written row, the rows that the
  first probe found stored among them, then one `COMMIT`. So every payload of the batch, written or found stored,
  is read behind the batch's last write, under the write lock that the transaction holds; the last written row's
  own second probe already stands there. A row's upsert can remove or change another row of the batch through a
  trigger that a peer creates after the handle's schema check, and another connection can remove a row between the
  first probe that found it stored and the batch's write lock; the probe behind the last upsert then finds that row
  missing or with other bytes, and the batch fails at the step "check the written payload", answers `Unavailable`,
  quarantines the handle and rolls back. For a row that the batch wrote this answers finding C42 of the review
  round on the change as merged with ticket 292's branch; for a row that the first probe found stored it is the
  change that the decision panel named on 17 December, when it ruled on the declines of the findings C1 and C48 of
  the first review round and C1 and C18 of the second. One prepared statement serves those probes, and a put, a
  list of one row, prepares and runs no added statement. A trigger's change to a row outside the batch stays
  unseen. The limit that stays: a batch whose every payload the first probe finds stored opens no transaction, as
  a put's repeat opens none, and answers from probes that ran outside a transaction, so a row that another
  connection removes behind its probe stays absent behind that `Ok`. The port holds no call that removes a blob
  and the adapter no statement that removes a row; a recheck that writes a missing row again, in place of the
  refusal, belongs to the first writer that removes a blob row.
  No statement sets a sync
  level. Two equal payloads in one batch are one row and two equal hashes.
- Each failure takes `put`'s class, quarantine and fault: a payload over the length limit answers `Refused` and
  leaves the handle usable, at the probe's bind or at the row's write; a busy probe or `BEGIN` answers
  `Unavailable` and leaves it usable; an engine error of a step, the page cap among them, answers `Unavailable`
  and quarantines; an error from `COMMIT`, or a `COMMIT` that leaves its transaction open, answers
  `OutcomeUnknown` and quarantines. After a failed step the adapter rolls back a transaction that is still
  active and reads the connection's autocommit state, as `put` does, so no row of a failed batch is stored by a
  later commit.

`put` and the batch share one write path over a list of rows, `put` with a list of one, so `put`'s existing
cases judge the batch's statements for a busy lock, the page cap and a failed sync. Every case of `put` passed
unedited on the shared path before the batch's own cases ran.

On that path the probe and the upsert are the two statements of "A put reads and rewrites a row only under its
stored hash" (`259-a-put-reads-and-rewrites-a-row-only-under-its-stored-hash.md`), which this branch took with its
merge of `34e14f4d`; that entry states them with their answers and their limits, and the two forms that this branch
carried until that merge leave. The probe joins the hash index's entry for the payload's hash with the row of that
entry's id and answers for that row only where its own stored hash is the payload's, with the comparison of the
bytes, and the upsert's update on a conflict rewrites only a row whose stored hash is the payload's:

```sql
SELECT b.data=?2 FROM blob a, blob b WHERE a.hash=?1 AND b.id=a.id AND +b.hash=?1;
INSERT INTO blob(hash,data) VALUES(?1,?2) ON CONFLICT(hash) DO UPDATE SET data=?2 WHERE hash=excluded.hash AND data IS NOT excluded.data;
```

Where a damaged hash index names, for a payload's hash, a row whose stored hash is another's, the second probe finds
the payload unwritten: the put or the batch fails at the step "check the written payload", answers `Unavailable`,
quarantines the handle and rolls back, and the row the index names keeps its hash and its bytes, whatever their
length and even where those bytes are the payload's. A `get` of that hash reads the same row and returns its bytes
where they hash to the key, so there `get` answers the bytes while a put or a batch of the payload fails. On a sound
file both statements read and write as before, so `put`'s behavior there is unchanged, and the repair of a row whose
bytes were damaged under its own stored hash stands. Both statements fit the SQL text length that the base's
statements took: the probe within the 85 bytes of the longest statement that admission runs, and the upsert within
the base upsert's 137, so an adopted connection that ran the base's put runs these. The case
`a_batch_over_a_hash_index_that_names_another_row_fails_and_keeps_that_row` builds three forms of such an index, a
row of another payload, a row of another key and a row of another payload past an adopted length limit, sends the
payload first, second and last among two new ones, and reads
the row by its id and the payload by `get`; `a_batch_runs_within_the_sql_text_length_of_the_base_statements`
holds the two lengths.

The two statements check the row an index entry names; they do not establish that the index is whole. An index
that misses a stored hash reads as absence, and the upsert then inserts a second row of that hash beside the one
the index misses; two index entries for one hash, or a row whose own stored hash cell was rewritten to the
payload's, pass as the payload's row, and the repair then writes that row. Each needs damage to the file by a
writer outside the store, and finding it would take a scan of the table or the index on each write.

The batch's durable point under the full mode is the engine's one sync of the log at the commit, ahead of the
batch's `Ok`, for a transaction that writes a row; beside it stand, as for a put, the header's sync of a log that
restarts, the syncs of the handle's own pass behind the commit or at the bound, those of the automatic checkpoint
that an adopted connection keeps and, at a connection's first sync of its log, the engine's
sync of the root. Where another connection committed every payload the probe missed before the batch took the
write lock, the batch's upserts change no row, its commit writes no frame and makes no sync, and that connection's
commit sync stands for those rows, as for a repeat. Frames that the connection spills into the log ahead of the
commit carry no commit mark, and the one sync covers them; whether a batch spills depends on the connection's page
cache and its `cache_spill` setting. After `OutcomeUnknown` from a sync that fails inside `COMMIT` before the engine
publishes the commit in the log's index, the commit's frames can stand in the log: a read that starts afterwards
reads the file without the batch, and a later recovery of the file may apply all of it with no sync of its own. An
error that an adopted connection's log hook returns behind the commit also answers `OutcomeUnknown` and
quarantines the handle; there the batch stands committed, a read that starts afterwards sees it, and the rollback
has no transaction left to end, since the engine runs the hook behind the commit. The case
`a_log_hook_error_behind_a_batchs_commit_is_an_unknown_outcome_with_the_batch_committed` reads that batch through
another handle while its writer stays open.

What each answer leaves stored. At the port (PB-2 of issue 213's catalog): after `Ok`, every payload of the
batch; after an `Err`, any subset of the batch, each payload whole or absent. At the adapter (PB-4): after
`Refused`, `Unavailable`, or a kill ahead of the commit's frames, none of the batch's new payloads; after a kill
behind them, all of them; after `OutcomeUnknown`, all or none.

## The kernel's call

Each run of the chunk's step, `take_chunk` in `crates/tod-kernel/src/intake/mod.rs`, builds one plan and
collects that plan's pending payloads, those with no stored event, in arrival order. Where the list is empty it
makes no blob call. Otherwise it makes one `put_batch` call with the cursor's compartment and no single `put`;
a plan narrowed behind a refused arrival runs the step again over the prefix, which collects the prefix's
pending payloads by the same rule and makes one `put_batch` call where that list holds a payload.
Every `Err` fails the chunk with `Unavailable`, stores no failure, commits nothing and leaves the deliveries in
the source. An `Ok` with another count of hashes than pending payloads fails the chunk the same way, ahead of
every mint, the reading of the events' date and the commit; hash `i` goes to pending arrival `i`. Behind the
batch's `Ok` the step mints the ids, reads the events' date, judges and builds the commit as before, and the
acknowledgement follows the commit. The one reading of the store's time ahead of the lookups stays where it was.
The chunk's step is the port's only caller of the method, and its bound of 30 deliveries a chunk bounds a batch
at 30 payloads. The file adapter takes the caller's bound as given: it checks no count, byte total or frame total
of a batch, and the engine's frame limit that "The frame bound stands at the engine's Unix index limit"
(`67-the-frame-bound-stands-at-the-engine-s-unix-index-limit.md`) names counts the whole live log. A log that a
reader's snapshot keeps long grows to the bound of "A handle runs every checkpoint itself, and each copies every
frame or none" (`292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`), 256 MiB of the log's file
as a handle reads it ahead of its write: there a put or a batch that writes first runs one truncating pass and is
refused, with nothing written, while a peer holds that pass back. That bound is the budget of the log's length for
the store's own handles; the caller keeps under the engine's limit a log that other connections write.

Callers see three changes. Inside a chunk every payload is put ahead of every event id's mint, so a failed batch
draws no event id where a failed put had drawn some. A store that answers another count of hashes than payloads
fails the chunk with `Unavailable`. Over the file adapter a chunk's new payloads are one transaction: after a
kill a whole batch can stand unreferenced where one payload could, and the open log grows to its largest batch,
and past it as the paragraph "Read with these" below states.

## The landed sentences it replaces and the ones read with it

Two landed sentences of the batch are replaced, and each replaced entry keeps its bytes. The statements and the
repair sentences of two entries that the review's finding C47 named are replaced and narrowed by "A put reads and
rewrites a row only under its stored hash", and this entry reads them as that entry has them, for a batch's row as
for a put's.

- In "A payload is a row of its compartment's file" (`38-a-payload-is-a-row-of-its-compartment-s-file.md`),
  "no put of several payloads" no longer holds: the file adapter keeps a put of several payloads, the batch
  above.
- In "Two durability modes" (`38-two-durability-modes.md`), "one log sync for each new payload" becomes one log
  sync for each commit, a put's or a batch's, beside the header syncs of a log restart and the syncs of each
  checkpoint.
- In "A repeat is found by comparing bytes in the engine"
  (`38-a-repeat-is-found-by-comparing-bytes-in-the-engine.md`), the probe `SELECT data = ?2 FROM blob WHERE hash =
  ?1;` and the upsert whose conflict update ends `WHERE blob.data IS NOT excluded.data` are replaced by the two
  statements of "A put reads and rewrites a row only under its stored hash", which stand above. By that entry a
  hash index that names a row of another stored hash joins "an authorizer or a trigger" as a cause of a
  second probe that fails the put and quarantines the handle, even where that row's bytes are the payload's, and "A
  put of the right bytes repairs a row whose bytes were damaged" holds where the row the index names stores the
  payload's hash; both read for a batch's row as for a put's.
- In "`get` returns bytes only when their hash equals the key"
  (`38-get-returns-bytes-only-when-their-hash-equals-the-key.md`), "a put of the same bytes through the same
  handle repairs the row" holds on the same condition, as that entry has it; where the index names a row of another
  stored hash, a put or a batch that reaches its second probe
  fails at "check the written payload", quarantines the handle, and that row keeps its hash and its bytes.

These landed sentences are read with the batch and keep their words:

- The sentences of "A refused arrival is a stored failure and its prefix is taken"
  (`173-a-refused-arrival-is-a-stored-failure-and-its-prefix-is-take.md`) that name a chunk's payload puts are
  each read with "the chunk's batch".
- The sentences of ticket 38's entries on the order for callers (`38-the-order-for-callers.md`), on the
  quarantine (`38-the-quarantine-and-its-results.md`), the other sentences on a repeat
  (`38-a-repeat-is-found-by-comparing-bytes-in-the-engine.md`) and on a handle's first put into a compartment
  (`38-two-durability-modes.md`), and those of
  `160-the-blob-store-keeps-the-root-s-handle-and-compares-it-with.md` on a compartment's first put on a
  handle, each hold for a batch that holds a payload, taken as a whole; an empty batch stands outside the
  quarantine's sentence.
- The rule after a failed sync inside `COMMIT` (`38-after-a-failed-sync-inside-commit.md`) takes the batch as
  its unit: where the sync fails before the engine publishes the commit in the log's index, a read that starts
  afterwards reads the file without the batch's transaction, and a later recovery of the file may apply all of it.
  Behind one failed log sync inside `COMMIT`, the log that a later open recovers can hold the 30 payloads of one
  batch that no sync covered, where a run of single puts leaves one. "A handle's first use empties a log that holds
  bytes" (`263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md`), which this branch took with its merge of
  `34e14f4d`, ends the window in which a retry on a new handle acknowledged them with no write: under `Full` that
  handle's first put or batch into the compartment runs the step ahead of its probes, which copies the frames left
  to copy into the file, syncs the file, empties the log and syncs it, so the rows that the batch's probes find
  stand in the file behind a sync, within that entry's six limits and the eight of "A handle runs every checkpoint
  itself, and each copies every frame or none". A step that a peer holds back answers the batch `Unavailable`,
  with the handle usable and the first use still owed.
- The error kinds' "the call took no effect" (`crates/tod-core/src/port_error.rs`), for a batch, speaks of the
  step that failed (Q22); a clause in the kinds' own text waits for a recorded ruling.
- In "The footprint takes the mix in as intake will, and its counting rule"
  (`40-the-footprint-takes-the-mix-in-as-intake-will-and-its-counti.md`), "after one `put` of each event's
  payload" describes the footprint's own take-in, which still calls `put` once an event on its store with
  `NoSync`, so `bytes_per_event` and `hot_bytes` read as they did; that mode still syncs at checkpoints and log
  restarts. "The wiring's `Full` syncs each new payload" speaks of the production wiring, the entry's reason for
  `NoSync`: under that wiring intake now makes one `put_batch` call for a plan with pending payloads and no blob
  call for a plan with none, and a batch that writes new rows takes one commit sync, beside the first-use, log
  restart and checkpoint syncs.

Read with these: the open log grows to the frames of its largest batch and can pass them, since a batch's frames
join those that wait in the log under the handle's threshold of 1,000 frames and a peer's read or write can hold
back the handle's pass and the
log's restart; the store leaves `journal_size_limit` at the engine's default and runs a truncating checkpoint at
two points alone, a first use under `Full` that finds bytes in the log and a put or a batch that writes beside a
log of 256 MiB or more, so
in the engine's normal reuse the log keeps its greatest length, which later commits overwrite from its start after
a restart, until one of those passes is whole or the compartment's last connection closes, and a truncating
checkpoint that any connection
completes, or a `journal_size_limit` that a peer or an adopted connection sets, can cut it sooner. In bytes, a batch adds to the
log about the sum of its new payloads, with 24 bytes of frame header for each 1,024-byte page and the tree's pages;
that is the batch's own share, and it bounds neither the log's length nor the time the write lock is held. A full
filesystem in the middle of a batch quarantines the handle: a failed write stores none of the batch, and a failed
`COMMIT` answers `OutcomeUnknown`, all or none; an error of an adopted connection's log hook behind the commit
answers `OutcomeUnknown` with all of the batch committed. Behind a batch's commit the handle runs its own pass by
the rule of "A handle runs every checkpoint itself, and each copies every frame or none", once for the batch and
through `copy`, the function that a put's commit calls: where the log's length read ahead of the write and the
summed length of the payloads that the first probes found unstored reach 536,000 bytes, the handle reads the log's
frame count and the
mark, and where that reading shows at least 1,000 frames and more frames than the mark it runs one full pass. A
whole pass copies every frame of the log, the batch's among them, into the file behind a sync of the file. A pass
that a peer holds back copies no frame and leaves the committed
batch in the log, which under the full mode is its durable home, and the batch still answers `Ok`. An engine error
of the reading or of the pass outside the class busy is the batch's answer: `OutcomeUnknown`, with the handle
quarantined at the step "copy the compartment's log" and that connection's close running no checkpoint; the
batch's commit stands, its rows are in the log behind the commit's sync, `get` answers each payload, and a batch of
the same payloads through another handle is a repeat. Ahead of its write, a batch that reads a log of 256 MiB or
more runs one truncating pass, patient: where a peer holds it back the batch answers `Unavailable` with nothing
written and the handle usable, and an engine error outside the class busy quarantines the handle with `Unavailable`
and nothing written. An adopted connection keeps the automatic checkpoint that its caller left on, whose result
stays unobserved, beside these passes. The case
`a_batchs_commit_runs_one_pass_and_a_failed_pass_is_the_batchs_answer` holds the pass behind a batch's commit, the
pass at the bound and a pass that an authorizer denies; a pass that a peer holds back and a busy step of a first
use are held by ticket 292's and ticket 263's cases of `put` alone, which judge a batch only while the write path
is shared, and no case fails a sync inside a pass, as the fifth limit of ticket 292's entry states. A nonempty
batch checks quarantine under the handle lock, and where the check passes it hashes its payloads outside the lock.
The batch then reacquires the lock, rechecks quarantine and holds the lock through the database work, the log hook,
an adopted connection's automatic checkpoint and the handle's own passes. The file's write lock is held
from `BEGIN IMMEDIATE` until the transaction commits or rolls back, which ends it ahead of the log hook and the
pass behind the commit, and that pass takes the write lock again while it copies; the first probes run ahead of
the write lock, and the step of a first use and the pass at the bound run ahead of `BEGIN IMMEDIATE` and take the
write lock for their own checkpoint. After a kill a whole batch can stand unreferenced, which the published specification
of issue 53 admits for one payload ("a payload may stand unreferenced after a put").

## The limits of its evidence

A kill case reads the files back on the same running kernel, whose page cache keeps every write the killed process
made, so it cannot tell a synced commit from an unsynced one. The sync of each commit is shown by the trace below,
by the read-back of the store's sync level behind a batch, by the commit-count case's authorizer, which lists every
PRAGMA statement its connection prepares and reads none inside a batch, and by the review of the changed lines. A
trace shows
which sync calls were made, on which file and in which order, for the workload the bench runs; it does not show
that the storage made the bytes durable. No check observes: a power loss; a missing sync; a kill inside the
engine's commit, a checkpoint or the build of a file; a kill of a writer that started beside a killed writer's
frames, since each killed child starts from an empty log and the parent's batch beside that log runs to its end;
a put of an adapter that fails under the default body, where the port's unit case fails the put of a recording
double alone; a row that another writer removes behind the probes of a batch whose every payload is found stored,
which stays absent behind the batch's `Ok`, as behind a put's repeat; the count of the probes behind a batch's
last upsert, where a pass that reads the last written row as well passes every case; a busy lock, the page cap,
an engine error of a later row's second probe and a failed
sync met by a batch of several rows, and that a first batch of stored payloads in the mode with no sync makes no sync of the
log, all of which `put`'s cases hold only while the write path is shared; a failed batch of a plan narrowed
behind a refused arrival, where the kernel's case reads the batch calls of a sound store; a call of an empty batch
on a sound handle that opens no compartment and leaves the root's names as they stand, such as a sync of the root;
that a wiring hands the kernel a store whose batch
reaches the override, which the trace's 88 payload commits show for the bench's wiring alone; a hash index that
misses a stored hash, or holds two entries for one hash; a trigger's change to a row outside the batch. A second
probe that finds the payload unwritten is
observed over a hash index that names a row of another stored hash, the probe behind the last upsert that finds an
earlier written row removed or rewritten by its own case, whose trigger a peer creates after the handle's schema
check, that probe on a row that the first probe found stored by two cases: under such a trigger, with the stored
payload ahead of the new one and behind it, in
`a_batch_whose_write_removes_or_rewrites_a_row_its_first_probe_found_stored_fails_and_stores_none_of_it`, and
behind a peer that removes the stored row as the batch prepares its `BEGIN`, through an adopted connection's
authorizer, in `a_batch_fails_where_a_peer_removes_a_stored_row_between_its_first_probes_and_its_write_lock`, and
a log hook's error behind the commit by
its own case.

## The span's syncs at the base and at the head

A system-call trace of one run of the burst bench, from the binary that `cargo bench -p tod --bench
burst_intake --no-run` names, built with cargo started at the root of the commit's tree and `LIBSQLITE3_FLAGS`
unset, compares the merge base `6a9d755f` with the review-fix tree, whose production code is at `cb56c59e`.
The review-fix executable has SHA-256 `a6f48be38c29d6c985917d788941fa2d68bbbc6bcb5192b980ccb90443b948ae`.
Setup took 2,611 syncs and close took 12 on each side. Each of the 88 nonempty chunks at the head had one
payload commit, one record commit, then one acknowledgement. Each of the eight sources ended with one further
record commit and no acknowledgement sync. The span starts behind the sync of the commit that
stores the cursors and ends ahead of the stores' close, as issue 213 defines it; a commit is a sync of a log
directly behind a write of frames to that log. Every sync of the bench's process is an `fsync` call at both ends.
At `c7306da8`, behind the merge of ticket 292's branch, a trace by the same method reads the table's counts row for
row, 2,184 sync calls in the span without the batch at `34e14f4d` and 340 with it, as `fdatasync` calls but for 12
`fsync` calls in the span and 24 in the whole trace on each side, since that build has the compiled-in engine call
`fdatasync`.

| In the span, each an `fsync` call | Base | Head |
|---|---|---|
| Blob logs of the four compartment files: payload commits | 1,920 | 88 |
| Blob logs: first use, log restarts and checkpoints | 16 | 8 |
| Blob compartment files: checkpoints | 4 | 0 |
| The four files being built: the file, its journal, its log's layout commit, its log's other syncs | 12, 8, 4, 8 | 12, 8, 4, 8 |
| The blob store's root directory | 16 | 16 |
| Record store: log commits; other log syncs; file syncs | 96; 6; 3 | 96; 6; 3 |
| Spool: acknowledgements; other log syncs; file syncs | 88; 2; 1 | 88; 2; 1 |
| Sum of sync calls | 2,184 | 340 |
| Syncs of blob logs that grow their file; that overwrite; with no write | 1,101; 835; 12 | 100; 0; 8 |
| Syncs of the record log that grow their file, of all its syncs | 34 of 102 | 34 of 102 |

At the head each chunk with a new payload takes one payload commit, its record commit follows it, and the
acknowledgement's sync follows the record commit: no record sync stands ahead of its chunk's payload sync and no
acknowledgement's sync ahead of its chunk's record sync. Of the span's 96 record commits, 88 are of the chunks
that hold deliveries, each behind its chunk's payload commit and ahead of its acknowledgement's sync; the other 8
are the empty read that ends each of the bench's eight `intake` calls with no bound, a commit of the cursor's
check with no payload commit, whose acknowledgement leaves the spool's position where it stands and so writes and
syncs nothing. The call bounded at 30 deliveries ends with no empty read, and the burst holds no chunk of repeats
alone; the kernel's case `a_chunk_stores_its_pending_payloads_by_one_batch_ahead_of_its_commit` shows that such a
chunk makes no blob call. The 1,832 payload commits that leave, and the 12 syncs
of the blob files' checkpoints that leave the span with them (4 of the files and 8 of their logs), are term
B1's part under the ruling `ask:c24-batch-put`. Every other row reads the same at both ends. No line of this
change syncs or sets a sync level: the batch's one sync is the engine's sync of the log at the `COMMIT` of the
shared write path, a line that `put` already ran, and the first-use syncs keep their lines. The base's figures
equal those that issue 213 read at `140dd3a`, the commit of the burst pair's derived limit's byte counts; the
base holds the landings of tickets 190 and 206, which lengthen every stored event (206 by 7 bytes), so the byte
counts of the derived limit are those of `140dd3a`.

Outside the span the two traces read alike, call for call: 2,611 `fsync` calls from the bench's start through the
sync of the commit that stores the cursors, 2,578 of them the spool log's as the bench fills the spool, and 12
from the span's end to the process's exit, at the stores' close: the four compartment files and their four logs,
and one each of the record store's file and log and of the spool's file and log. The 12 checkpoint syncs that
leave the span stand nowhere else in the trace.

## The burst pair's readings and the terms that remain

The derived limits are those of "The burst pair's derived limit is 18 synced commits": 240,484 events/s for
`burst_intake` and 0.008 s for `oldest_pending_age`, with the byte counts of `140dd3a`. The measure gate's five
runs of each bench on the hardware class, base against this change's last code head, give the burst pair's
readings and their distances from those limits. The gate measured the commit `62e00f98` against its base
`965a5b39`, and `62e00f98` is the last head whose code lines equal this change's final head's, as issue 226's
definition of a decision entry has it. `burst_intake` read 571.559667 events/s at the base and 2723.222031
events/s at the head, and `oldest_pending_age` read 3.296 s at the base and 0.687 s at the head. The head's
`burst_intake` stands at 1.13 percent of its limit, the limit 88.3 times the reading, and the head's
`oldest_pending_age` at 85.9 times its limit. Runs on a host outside the hardware class are a rehearsal that
grades nothing, and this entry takes no distance from them. Close would be 216,436 events/s or more and 0.0088 s
or less. Neither reading reaches them, at the base or at the head.

The burst pair reads `owed`. Behind this change the span holds 272 synced commits, where the stair behind the
acknowledgement's ticket is 184 and the derived limit counts 18. The terms that remain, each with the rung of
issue 213's ladder that shows it. In the Size column, the counts of syncs and commits in B2, B4, B5 and B6 are
the head's trace above; every time, share and frame count, B2's times per sync and those of B3, B4,
B5, B7 and B8, is issue 213's reading at `ee1c63a` on the hardware class, taken before the batch, with shares of
rung 6's span of 3.600 s, and none of them was read behind the batch:

| Term | Rung | Size | What it waits on |
|---|---|---|---|
| B2. A sync that grows a log file | 3 | at the head 100 of the 108 syncs of the blob logs grow their file, each one that follows a write, and 34 of the record log's 102; 1.841 ms against 0.364 ms for a sync that overwrites | a blob log at its length ahead of a compartment's first new payload, whose condition in issue 213 (growing syncs of the blob logs at 2 percent of the span or more behind this change) the head's 100 of 340 meet; the record log at its length from `create`, in the burst's follow-up |
| B3. More than one block a commit | 4 | a put writes 3.79 log frames and waits 0.93 ms where one 4 KiB write takes 0.355 ms; a chunk's record commit writes 41.6 frames | fewer pages a commit, in the burst's follow-up |
| B4. The acknowledgement's sync | 5 | 88 synced commits; the spool alone takes 0.207 s | ruling 5, given with seven conditions; its ticket follows this one |
| B5. One synced record commit a chunk | 6 | 96 where 9 are necessary; the record store alone takes 0.321 s | the stair of 18, ruling 8, not given |
| B6. Checkpoints and first-use syncs inside the span | 4, 5 | 68 of the head's 340 syncs, where the base read 80 of 2,184 | ruling 7 |
| B7. The processor's share | 5, 6 | 0.161 s, 20 times the limit's 7.98 ms | the engine's and the adapters' work a row, in the burst's follow-up |
| B8. One durable write at a time runs under the provisioned rate | 2, 3 | a factor of 1.035 | `infeasible`: no rung does better at depth 1 |

Every term but B8 reads `owed`, so the pair keeps its word.

## Mutation decisions

The mutation runs reported at `cb56c59e` exercised the port, kernel intake and file adapter. A rollback case
distinguishes the transaction guard's rollback from the write path's final rollback: if the connection ignores
the first rollback, the write path must still release the write lock and discard the staged rows. Three mutants
of `write.rs` also stopped a page-fill loop of a case of the base from making progress: `holds` read as
`Ok(true)` (line 140 in that revision), its `==` read as `!=` (line 145), and `!held` read as `held` in `write`
(line 101). The run at the probe's head `5865fb3c` read each of the three as a timeout. The run at `41c25f1e`,
whose tree held a bound of 1,024 puts in that loop, caught all three. The case stands here as the default branch
has it, with no bound in its loop, so the three stand as timeouts, outside the missed count.

The five equivalent mutants remain in the raw count:

- At `tod-core/src/ports/blob_store.rs:81` in that revision, changing `|` to `^` when `conformance` mints a compartment gives the same ID. Shifting the
  run number by 16 clears every bit the `u16` draw can set.
- `Kernel::intake` and `Kernel::intake_into` both test `outcome.stored.is_empty() && outcome.duplicates == 0`
  (`tod-kernel/src/intake/mod.rs:60` and `:80` in that revision).
  At each site, replacing the guard with `true` or changing `&&` to `||` leaves the caller's outcome unchanged.
  The outer guard reads the same outcome after the inner returns an error. If the changed inner guard returns
  an error after a delivery was consumed, the outer guard returns the partial outcome and the worker caller
  discards the result of `intake_into`.

Two mutants of the loop exit (`tod-kernel/src/intake/mod.rs:86`) can keep an empty chunk running. Replacing
`||` with `&&` timed out in both runs. Replacing `consumed == 0` with `consumed != 0` was caught in the first
run and timed out in the second. A run that reaches its time limit counts as a timeout, even if another case failed earlier. These results describe the recorded runs;
they supply no mutation verdict for later revisions.
