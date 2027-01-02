# The first-use step requires a whole log header at each count
Area: SQLite record store

This entry replaces sentences of three entries, each quoted under "The landed sentences" with what holds now:
`347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md` for the record store,
`348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md` for the blob store and
`349-the-first-open-compares-the-log-with-the-engine-s-index.md` for the intake spool. Every other line of those
entries stands. The run's decision panel ruled this form on 21 December 2026, all three seats for it, and #455
holds it as an addition under package 1, "Records and store" (#19).

## The rule

The first-use step is `compare` and `rewrite_prefix` of `crates/tod-store-sqlite/src/lib.rs`, `compare` of
`crates/tod-intake-spool/src/lib.rs` and `compare` of `crates/tod-blob-fs/src/write.rs`, each under its
`rewrite`'s `BEGIN IMMEDIATE`. The count is the admitted frame count of the engine's index header. The log
header is the log's first 32 bytes; it is whole where bytes 24 to 31 equal the engine's checksum of bytes 0 to
23, summed in the byte order that the low bit of byte 3 names and stored as two big-endian words. One private
function of each crate, `whole_header`, says whether a header is whole, by the crate's own `checksum`, and the
step calls it at two places.

1. At a count above 0, behind the salts' comparison and ahead of the step's first write of the log, the step
   refuses a header that is not whole. In the record store that place is `rewrite_prefix`, which answers
   `Ok(None)` as it does for other salts, and `compare` turns that into the refusal; in the spool and the blob
   store it is `compare`.
2. At a count of 0, inline in each `compare`, the step reads the log's length through its descriptor. A log of
   fewer than 32 bytes passes with no read. Of a longer log the step reads 32 bytes at offset 0 by one
   `read_exact_at`: a header that is not whole answers the refusal, and a whole header passes.
3. A failed read of the length or of the header, an early end among them, answers the system's error.

The refusal is the landed answer at the step text "compare the log with the engine's index" with code 0: the
record store's `OpenError::Failed` of class `Other`, the spool's `Failed`, and the blob store's `Unavailable`,
which quarantines the handle. The system's error is the landed answer of the step's failed read of the log,
with the system's error number, or 0 where the error carries none, as an early end does: at "sync the store's
log" in the record store, at "sync the spool's log" in the spool and at "sync the compartment's log" in the
blob store, with the same quarantine.

Behind each answer that is no pass the step has written and synced nothing, and the stores run no truncating
pass, so the log keeps its bytes. Every other check, refusal, write and sync of the step stands, in its order.
The refusal by the frames' running checksum stays behind the frames' writes. The healthy start that entries 347
to 349 pin at a count of 0, an index under other salts beside a log that keeps its old header, still opens: that
header is whole. Counted from the code, the cost is a checksum of 24 bytes and, at a count of 0, a read of the
log's length and, of a log of 32 bytes or more, a read of its 32 bytes. As entries 347 and 348 state, no measure
of the workspace times the step.

## In the place of the spool's `compare` rustdoc

The run's comment check refused three wordings of the two sentences below in the rustdoc of `compare` in
`crates/tod-intake-spool/src/lib.rs`, so by the lead's ruling that rustdoc keeps its base wording, and the two
sentences stand here in its place:

> Where the index header passes its checks and holds an `iVersion` of `3_007_000` and an `mxFrame` of 0,
> `compare` returns `Ok(())` for a log shorter than 32 bytes; for a log of at least 32 bytes, it reads the first
> 32 bytes and returns `MISMATCH` where `whole_header` rejects them. At an `mxFrame` above 0, `compare` returns
> `MISMATCH` before `write_all_at` if `whole_header` rejects the log header.

The rule stands in the code's own words in the rustdoc of the spool's `whole_header` and in the open's list of
refusals.

## The blob store's second write leaves

The blob store's step wrote the log header a second time behind the verified chain, with bytes 24 to 31 set to
the checksum of the first 24 bytes, where they held another value. That write leaves. Behind the comparison no
state reaches it: a header that passes the comparison already holds that checksum. A comparison of one word
alone would let that write store the other word anew, and the form compares both. This is the one departure
from the ruling's sentence that the step's writes, syncs and order stay as landed; the lead took it on 21
December 2026 for that reason.

## Why

The engine's recovery admits no frame of a log whose header fails its own checksum. The landed step never
compared that checksum: it wrote the header back as read, and where the engine admitted no frame it emptied the
log unread. The campaign's outside seat measured two faults under the landed step: the step's one read of the
header answers one bit changed, or the page cache keeps a changed header over a device that holds it as
written. With a stop inside the step's pass the landed step left 40 of 70 acknowledged puts absent at 2 to 5
cuts in each store, and under a salt byte that stays changed it lost the same 40 with no stop. A scratch form of
this rule, of which no line landed, read no acknowledged put absent in any cell of either fault in any store.

The rule is no condition of the first deployment: the fault of one read needs a wrong read of eight bytes and a
stop inside the pass, and the fault that stays has no place under the service's own start where its leases stand
and its advice drops the log's cached pages (entry 386).

## What a caller sees

A first use beside a log whose header is not whole is refused at "compare the log with the engine's index" with
nothing written: at a count above 0, where the landed step wrote the header back and went on, and at a count of
0, where the landed step emptied the log unread. A first use at a count of 0 whose read of the log's length or
header fails answers the system's error at the store's log-sync step. A first use beside a whole header, or
beside a log of fewer than 32 bytes at a count of 0, answers as it did. No public item, port, error value or
step text changes.

## What an operator does

At a refusal at a count of 0 the operator removes no log by hand, since the store wrote nothing and the log
holds its frames. A start of the service on that root drops the log's clean cached pages under its lease, ahead
of the engine's open, where every lease stands (entry 386); where the device holds the header as written and the
drop reaches the header's page, that start comes up with every commit. The drop proves no page left the cache: a
start whose lease meets another holder ends with the store's reason, a start that proves no lease, as on a host
whose leases are off, opens with no drop, and a page that is dirty, under writeback, locked or held elsewhere by
the kernel stays cached (entry 386, limits 1 and 5). So a refusal at each start shows a changed header on the
device only behind a read past the page cache, with the store stopped: a read of the log behind a reboot of the
host, or a direct read (`O_DIRECT`) of the log's first block at offset 0, whose first 32 bytes are the header.
A direct read takes a buffer, an offset and a length aligned as the file and its device require, such as a
multiple of the device's logical block size; on XFS a direct read of 32 bytes fails with `EINVAL`. A direct
read passes the cache only where the file system serves it from the device; where it fails, returns fewer than
32 bytes or may come from the cache, the read behind a reboot is the one to use. The operator judges the 32
bytes by the checksum of "The rule": bytes 24 to 31 hold, as two big-endian words, the engine's checksum of
bytes 0 to 23 in the byte order that the low bit of byte 3 names.

Where a direct read shows a whole header and each start is still refused, a cached page may hold the changed
header. The direct read leaves that page in place, and a reboot clears it, so the operator leaves the files in
place, reboots the host with the store stopped and starts the service again, and restores nothing on that read.
A whole header shows nothing of the index or the frames.

A refusal at each start has a second cause. A power loss inside the engine's own write of a new log header,
where it restarts the log behind a checkpoint that copied every frame and synced the main file and ahead of the
next commit's return, can leave a header that is not whole on a device whose writes can tear inside a sector.
The main file then holds every acknowledged commit. The header's bytes alone do not tell that state from a
changed header over admitted frames, so the step refuses both.

Where each start is refused and a read past the cache shows a header that is not whole, or each start behind a
reboot is still refused, the operator restores, as at every start that is refused. The three stores restore as
one unit (`67-one-host-one-user-the-three-stores-restore-as-one-unit.md`): the operator stops the service and
every other process that holds a store open, keeps a copy of the whole root, each store file with its log,
outside the place the restore writes, makes that copy durable, and then restores all three stores from one copy,
which replaces each file and its log together. The refusal itself destroys nothing. A restore from an older copy
drops the commits made behind that copy in each store, even where the start then comes up, so the kept root
stands for a possible later recovery of the commits that the refused store's main file and log hold and of those
that the other two stores made behind that copy. A rollback-mode store beside such a log served nothing: before
this rule its first open emptied the log and each later open answered `JournalMode`; now the first open answers
the refusal. It takes the same restore.

## What waits

Each of these stays as it is, with what brings it forward:

- a sole owner's clean last close that empties the spool's log (the addition behind #420): it removes the log
  behind a clean stop, so this comparison then runs behind a kill alone;
- a start that refuses a store whose log is of another life than its main file: a row of the service's next
  round;
- the pages of the log beyond its header under a wrong read: the volume's own block check; no row. Its loss, as
  the outside seat's rows read it, stands in the point below on a wrong read by the engine's recovery;
- a log header that a power loss tears inside the engine's own write at a log restart, behind a checkpoint that
  copied every frame and synced the main file and ahead of the next commit's return: the main file then holds
  every acknowledged commit, each start refuses, and the operator keeps a copy of the whole root ahead of a
  restore, as "What an operator does" says. No case or row tears that write; a row that tears the engine's
  32-byte header write inside a sector brings it forward;
- a wrong read of the header by the engine's recovery alone, the step's read right: the step reads a whole
  header at a count of 0, and the pass empties the log. The outside seat's row loses 40 of 75 acknowledged puts
  in each store, under this form as under the landed step. A first-use step that walks the log's frames at a
  count of 0 refuses that state in 48 of 48 rows with nothing absent, at 53 to 57 lines a store. The lead ruled
  on 21 December 2026, behind the outside seat's rows, that the walk stays a measured form outside the repository
  and this state a stated limit, since the fault is one of a single read, the walk refuses one sound store beside
  a live holder that this rule opens, and the walk holds only with the order of the next point. The limit holds
  for a wrong read of the header or of a frame: where a read hands the engine wrong bytes for one frame at a
  start, the engine's admitted count moves only at a commit frame, so it admits the commits that end ahead of
  that frame; the step's comparison of that prefix with the index passes, or, at a count of 0 for a frame of the
  first commit, the step finds the header whole; and the pass empties the log with that frame's commit and every
  later commit in it that the main file does not hold. The outside seat's rows read 40 of 75 acknowledged puts
  absent for a frame of the first commit, 20 or 21 for the middle frame and 1 for the last, in each store, under
  this form as under the landed step. The stores rely on the volume for the integrity of a read;
- a record store that owes the form-level raise: `validate` commits it ahead of the step and writes the log's
  header anew over one that is not whole. The seat's row on a scratch raise loses 40 of 75 likewise. The
  comparison run ahead of the migration's commit refuses a header that fails its sum and keeps the log, with 0
  of 70 acknowledged puts absent against 40 of 75 under this rule. That comparison is the first Scope line of
  the first ticket that adds a layout step or raises the form level, and no part of this rule. No landed binary
  owes a migration against a store of the present level;
- the other points of #442.

## The cases

New cases: in the record store
`a_log_header_that_fails_its_own_checksum_is_refused_with_no_byte_written_and_opens_whole_behind_it`, at a count
above 0 with byte 24 and byte 31 changed at the step's stop and at a count of 0 with byte 24 changed ahead of the
call, and `at_a_count_of_0_a_changed_log_header_is_refused_a_failed_read_fails_and_a_log_of_31_bytes_passes`; in
the spool `a_first_open_refuses_a_log_header_read_with_a_changed_checksum_and_writes_nothing` and
`a_first_open_at_a_count_of_0_refuses_a_log_header_that_fails_its_checksum_and_answers_a_failed_read`, over two
read arms of the helper `recorded`, and
`at_a_count_of_0_the_comparison_reads_a_made_log_header_and_refuses_it_where_it_fails_its_checksum`; in the blob
store `a_log_header_that_fails_its_own_checksum_ahead_of_the_adoption_refuses_the_first_put` and
`at_a_count_of_0_a_changed_log_header_is_refused_a_failed_read_fails_and_a_log_of_31_bytes_passes`. Eight landed
cases change
a line. Five plant a made log whose bytes 24 to 31 held no checksum, and now hold one: in the record store
`the_rewrite_reads_the_checksum_order_from_byte_3_of_the_log`,
`the_comparison_takes_an_index_header_only_where_the_engine_would`,
`a_rollback_mode_store_beside_a_log_opens_until_the_log_goes` and
`a_rollback_mode_store_whose_log_the_first_open_emptied_refuses_a_second_call`, and in the spool the third of
the three cases that the next sentence names.
Three pin the step's positioned calls at a count of 0, which now hold the header's read where the step passes:
`a_first_open_beside_an_index_that_admits_no_frame_under_other_salts_reads_the_header_alone`, formerly ending
`requires_nothing_of_the_log`; `an_open_empties_a_log_that_holds_its_header_alone`; and
`the_comparison_refuses_index_header_copies_that_differ_and_reads_the_header_alone_at_a_count_of_0`, formerly
with `reads_no_log`. The blob store's
`a_changed_stored_checksum_of_the_log_header_is_written_anew_ahead_of_the_sync` is turned and renamed
`a_changed_stored_checksum_of_the_log_header_refuses_the_first_use`: its first use answers the refusal and
quarantines the handle with nothing synced, the log's header and time stand, and behind the header written back
a later handle beside the peer's connection reads both of the peer's payloads.

## The landed sentences

What holds now is one rule: at a count of 0 the step reads the log's length and, of a log of 32 bytes or more,
its header, requires it whole and writes nothing; at a count above 0 it writes the header back only where it is
whole; no step writes the stored checksum. Each sentence below is quoted whole from its entry, with its line,
and what holds now stands beside it.

### At a count of 0

- `347-`, line 34: "Where the admitted count is 0, it requires nothing of the log and reads and writes none of it."
  Now: where the admitted count is 0, the step reads the log's length and, of a log of 32 bytes or more, its
  header; it refuses a header that is not whole, and writes none of the log.
- `347-`, lines 95 to 97: "So at a count of 0 the comparison requires nothing of the log: it reads no byte of it,
  its length included, and the step goes on to its pass, which copies no frame." Now: at a count of 0 the
  comparison reads the log's length and, of a log of 32 bytes or more, its header, which it requires whole; then
  the step goes on to its pass, which copies no frame.
- `347-`, lines 123 to 124: "Beside such a connection the step reads the file at the index's name: a stale file
  there can pass the comparison or, at a count of 0, skip it, and a missing file is refused." Now: at that
  file's count of 0 the comparison reads the log's length and requires a whole header of a log of 32 bytes or
  more.
- `347-`, line 293, the row of an index that admits no frame under other salts: "closed: the step requires
  nothing of the log and reads and writes none of it, and the engine admits none of its frames". Now: closed:
  the step reads the log's length and header, requires the header whole and writes none of the log; a log that
  keeps its old whole header passes, and the engine admits none of its frames.
- `347-`, lines 376 to 377: "Under an older header with a count of 0 the step reads nothing of the log; under an
  older count with the log's salts, the shorter prefix passes." Now: under an older header with a count of 0
  the step reads the log's length and header and requires the header whole.
- `348-`, line 37: "at an admitted count of 0 it requires nothing of the log and reads and writes none of it".
  Now: at an admitted count of 0 it reads the log's length and, of a log of 32 bytes or more, its header,
  refuses a header that is not whole, and writes none of the log.
- `348-`, lines 105 to 107: "So at a count of 0 the comparison requires nothing of the log, its length included,
  and the step goes on to its pass, which copies no frame." Now: at a count of 0 the comparison reads the log's
  length and, of a log of 32 bytes or more, its header, which it requires whole.
- `348-`, line 256, the row of an index that admits no frame under other salts: "closed: the step requires
  nothing of the log and reads and writes none of it, and the engine admits none of its frames". Now: closed:
  the step reads the log's length and header, requires the header whole and writes none of the log, and the
  engine admits none of its frames.
- `348-`, line 257, the row of a count of 0 with no frame in the log: "closed: no step runs where the log holds no
  byte, and the step at a count of 0 reads nothing of it". Now: closed: no step runs where the log holds no
  byte, and the step at a count of 0 reads the log's length and, of a log of 32 bytes or more, its header.
- `348-`, lines 294 to 295: "Beside a file that an earlier connection left, the step compares the log with that
  file's header, and it passes where that header is initialized, its checksum holds and the log matches it; at
  that header's count of 0 the step reads none of the log, and the pass copies what the connection's own index
  admitted." Now: at that header's count of 0 the step reads the log's length and requires a whole header of a
  log of 32 bytes or more.
- `349-`, lines 17 to 18: "Where the header's count of admitted frames is 0, it reads and writes nothing of the
  log, its length included, and the step goes on to its checkpoint, which copies no frame." Now: where that count
  is 0, it reads the log's length and, of a log of 32 bytes or more, its header, refuses a header that is not
  whole and writes nothing of the log.
- `349-`, lines 80 to 81: "So at a count of 0 the step requires nothing of the log." Now: at a count of 0 the step
  requires a whole header of a log of 32 bytes or more, and nothing else of the log.
- `349-`, line 271: "Seventeen landed cases move by the four sentences of this rule: the count from the index
  header under the lock, nothing of the log at a count of 0, a cut log refused at the comparison's step text, and
  the write by the header and then pieces of whole frames." Now: the second of those sentences reads the log's
  length and header at a count of 0, and three landed cases of the spool move by it.
- `349-`, line 288: "Where the engine admitted no frame the step reads nothing of the log." Now: where the
  engine admitted no frame the step reads the log's length and, of a log of 32 bytes or more, its header.
- `349-`, line 325, the row of an index that admits no frame under other salts: "closed: the step requires
  nothing of the log and reads and writes none of it, and the engine admits none of its frames". Now: closed:
  the step reads the log's length and header, requires the header whole and writes none of the log, and the
  engine admits none of its frames.
- `349-`, line 355: "A stale index file at that name whose header is initialized, holds its own checksum, holds
  the engine's format version, 3007000, and admits no frame would pass the step with the log unread; a header of
  zeros, one whose own checksum fails or one of another format version is refused." Now: such a stale index file
  passes the step where the log is shorter than 32 bytes or its header is whole, and the step reads the log's
  length and header.

### At a count above 0

- `347-`, lines 37 to 39: "Where they are equal it writes the header back and starts the running checksum over the
  header's first 24 bytes; where they differ it refuses and writes nothing." Now: where they are equal and the
  header is whole it writes the header back and starts the running checksum over the header's first 24 bytes;
  where they differ or the header is not whole it refuses and writes nothing.
- `348-`, lines 40 to 42: "else it reads the log's header of 32 bytes through the block's descriptor and compares
  its salts with the index header's, and where they are equal it writes the header back and starts the running
  checksum over the header's first 24 bytes". Now: where they are equal and the header is whole it writes the
  header back and starts the running checksum; where the header is not whole it refuses and writes nothing.
- `349-`, lines 21 to 22: "Where they are equal it writes the header back and starts the engine's running
  checksum over the header's first 24 bytes." Now: where they are equal and the header is whole it writes the
  header back and starts that checksum; where the header is not whole it refuses and writes nothing.

### The blob store's second write

- `348-`, lines 46 to 48: "behind the last piece it compares the running checksum with the index header's; where
  they are equal and the log header's stored checksum, its bytes 24 to 31, differs from the checksum of its first
  24 bytes as two big-endian words, it writes the header again with those words, and then it syncs the log".
  Now: behind the last piece it compares the running checksum with the index header's, and where they are equal
  it syncs the log; the step writes the header once, ahead of the frames.
- `348-`, lines 99 to 101: "Where the chain over the header's first 24 bytes and the admitted frames equals
  `aFrameCksum`, those 24 bytes are the ones the engine admitted, so their checksum is the value it stored, and
  the step writes that value where the header holds another." Now: the step refuses a header whose bytes 24 to
  31 hold another value, ahead of its first write, so it writes no stored checksum.
- `348-`, lines 268 to 271: "The log header's stored checksum, its bytes 24 to 31, stands outside the comparison's
  refusals: behind a verified chain the step writes it anew, as the checksum of the header's first 24 bytes in
  two big-endian words, ahead of the log's sync, so a stop inside the pass leaves a header the engine's recovery
  admits." Now: the log header's stored checksum stands among the comparison's refusals: the step refuses a
  header that is not whole ahead of its first write, and a stop inside the pass leaves the whole header that the
  step wrote back as read.
- `348-`, lines 331 to 333, in the sentence that opens at line 328: "The cases of a failed sync of the written log
  and of a refusal by the checksum, and the moved case of a failed final sync, reach the block's sync through its
  function argument; the case `a_first_get_syncs_the_log_through_the_handles_sync_ahead_of_the_pass` reaches it
  through a first `get` and the handle's sync, and the case
  `a_changed_stored_checksum_of_the_log_header_is_written_anew_ahead_of_the_sync` reads the log header at that
  sync behind a change of its stored checksum; no case stops the process inside the pass and runs the engine's
  recovery over the header it leaves." Now: that case is
  `a_changed_stored_checksum_of_the_log_header_refuses_the_first_use`, whose first use behind a change of the
  stored checksum answers the refusal with no sync; no case stops the process inside the pass.
