# The first-use step judges each frame ahead of its piece's write
Area: SQLite record store

This entry is the second half of the rule of
`455-the-first-use-step-requires-a-whole-log-header-at-each-count.md`, that nothing is written ahead of its
comparison. That entry holds the log's header to it, and this one holds each frame to the comparison of its own salts and
stored checksum. The comparison of the final sum with the index header's stays behind the last write. This entry replaces
sentences of four entries, each quoted under "The landed sentences" with what holds now: entry 455,
`347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md` for the record store,
`348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md` for the blob store and
`349-the-first-open-compares-the-log-with-the-engine-s-index.md` for the intake spool. Every other line of those
entries stands. The lead of the run ruled the change a ticket on 21 December 2026, the run's decision panel ruled its
form on the same day, and #469 holds it as an addition under package 1, "Records and store" (#19).

Each figure of an outside measurement below is that measurement's row as the lead read it; no step of this ticket ran
it. A row that reads this rule ran on the outside seat's own build of the form, ahead of this change's head, so none is a
reading of the head's production files. The rows on the head are pending at this commit.

## The rule

The first-use step is `compare` and `rewrite_prefix` of `crates/tod-store-sqlite/src/lib.rs`, `compare` of
`crates/tod-intake-spool/src/lib.rs` and `compare` of `crates/tod-blob-fs/src/write.rs`. A frame is 24 bytes and one
page. Its bytes 8 to 15 are its salts, and its bytes 16 to 23 are its stored checksum, two big-endian words. The
running checksum is the engine's, over the log header's first 24 bytes and then each frame's first 8 bytes and page. A
frame passes where its salts equal the index header's and its stored checksum equals the running checksum behind it. A
piece is the step's buffer of whole frames, of at most 1 MiB and at least one frame.

Inside the loop that adds each frame of a piece to the running checksum, behind that frame's sum and ahead of the
piece's write, the step compares the frame's salts and its stored checksum. Where either differs it answers the refusal
at once. In the record store `rewrite_prefix` answers `Ok(None)`, which `compare` turns into the refusal; in the spool
and the blob store `compare` answers it.

The refusal is the landed answer of the store's failed comparison, at the step text "compare the log with the engine's
index" with code 0: the record store's `OpenError::Failed` of class `Other`, the spool's `Failed`, and the blob store's
`Unavailable`, which quarantines the handle. Every other check, refusal, write and sync of the step stands, in its
order. Behind the last piece the step still compares the running checksum with the index header's.

## Four answers from the code

- *The lock.* Each store's `rewrite` runs `BEGIN IMMEDIATE` ahead of `compare` and `ROLLBACK` behind it, and `compare`
  reads the index header and the log inside that span. Every write of the index header stands under that lock (entry
  348, lines 128 to 132), and the engine writes each admitted frame with the header's salts and the running checksum.
  So beside any holder the step refuses no log that the engine wrote and that reads as written. With no wrong read it
  refuses the two roads that entry 349 names in its limit 2, and the third limit below is the exception that costs an
  acknowledged write.
- *What a refusal leaves.* The step has written the header and each piece ahead of the failing one, each from the buffer
  that it read and judged, and has synced nothing. It has written nothing of the failing piece or of a later one, and
  has read no later one. Where the page cache and the device hold the log as written, both hold every byte as before the
  call, but for a read consistent with the chain, the first limit below.
- *The admitted count.* The step reads no frame beyond it: its range ends at 32 bytes and that many frames. A log longer
  than its admitted frames passes, and the record store's case
  `the_second_write_puts_back_a_log_of_several_pieces_byte_for_byte` and the blob store's case
  `beside_a_log_longer_than_its_frames_the_first_use_writes_the_counted_bytes_alone` hold that.
- *Inline.* The comparison stands inline in each store, at 4 lines a store. A private helper would cost about 9 lines a
  crate for one caller.

## Why

The step wrote each piece back ahead of the comparison that would refuse it, and its running checksum leaves out two
fields of each frame, the salts and the stored checksum. An outside measurement read what that costs where one read of a
piece by the step answers one bit changed, over a log that the page cache and the device hold as written:

| The changed bit | The step ahead of this entry | Behind it |
|---|---|---|
| in a page or in a frame's first 8 bytes | writes the piece back with the wrong byte, then refuses | with no stop, the next open admits the frames ahead of that byte and empties the log: up to 40 of 70 acknowledged puts absent with no word, in each store |
| in a frame's salts or stored checksum | passes, and writes and syncs the wrong byte | with a stop inside the pass, puts are absent at 8 of 52 stops in the record store, 47 of 75 in the spool and 74 of 100 in the blob store, and at 4 stops no open admits the record store |

Over such a log, one changed bit of a piece's read is refused under this rule with that piece unwritten, and the log
keeps its bytes. The fifth limit below holds the changed byte that the page cache itself keeps. The rule is no condition
of the first deployment, since the fault needs one wrong read by the step at a start beside a standing log.

The step compares 16 bytes a frame beside a checksum that it already computes. As entries 347 and 348 state, no measure
of the workspace times the step.

## What a caller sees

A first use beside a log with a frame whose salts or stored checksum differ from what the engine's chain gives them
answers the refusal, where the step ahead of this entry passed. A first use whose step reads a changed page or a changed
size field answers the refusal as before, now with nothing of that piece written. A first use beside a log whose frames
all pass answers as it did. No public item, port, error value, step text or statement changes.

## What an operator does

Behind a wrong read the operator starts the service again: a start whose reads are right comes up with every commit that
the log holds. A changed byte that reached the device by the fifth limit below is no longer a wrong read, and that start
loses what the fifth limit states. In the state of the third limit, the start behind the refusal comes up with that
limit's puts absent. That clause rests on one outside row, on the seat's own build, in which the start behind the refusal
read 35 of 40 appends.

In that state the start behind the refusal admits the commits that end ahead of the refused frame and then empties the
log, and the refusal does not tell the state from a wrong read. Where an earlier pass had copied frames at or behind the
refused one, that start can also leave a store file whose pages are of different commits, as the third limit states. A
copy of the whole root made ahead of that start, with the service stopped and each store file beside its log, keeps the
frames behind the refused one. The copy repairs nothing: a start on it admits the same commits and can leave the same
pages.

A refusal at each start is the state that entry 455 describes under "What an operator does", and its steps stand: a
read past the page cache, a copy of the whole root, and a restore of the three stores from one copy.

## The limits

1. *A read consistent with the chain.* A read that answers bytes consistent with the chain passes each frame's
   comparisons, so its piece is written back, ahead of the refusal where a later frame or the final sum differs: a
   changed page and matching stored words in a piece's last frame, or a whole older run of frames under the same salts.
2. *The engine's own wrong read at a start.* It stays the stated limit of entry 455, lines 147 to 160.
3. *A write that was lost with no error, the stated exception.* The rule gives up one state, in each of the record
   store, the spool and the blob store: a write that the kernel, the file system or the device lost with no error to the
   sync behind it, where the lost frame's page still stands on the device under other words at bytes 8 to 23. A start
   whose step reads the device's bytes refuses, and the put of that frame and every put behind it in that log are
   absent. The step ahead of this entry copies the cached log and keeps them, or loses them where a stop falls inside
   its copy. The stores rest on a volume that tells its owner of a lost write. The next section holds the measured rows.

   Absent puts are the whole cost where no pass had copied a frame at or behind the refused one into the store file. Each
   store's threshold pass, `PRAGMA main.wal_checkpoint(FULL)`, copies frames and leaves the log in place, so a pass in an
   earlier life of the process can have copied such frames. The refusing call itself copies none. The start behind it
   recovers the commits that end ahead of the refused frame, with the copied count at 0 (`68421`, `68483`). Its pass
   writes the pages of those commits over the store file's and cuts the file to their page count (`69275`, `69285`). The
   file can then hold an older page beside a page that a later commit wrote, which is no commit's state. A recovery that
   admits no commit writes no page. Limit 12 of entry 347 and the last row of entry 348's table name this state for a copy
   that another connection or handle made; under this rule the store's own earlier pass is such a copy as well. Where the
   engine admitted the whole log and the step alone reads the device's bytes, the step ahead of this entry passes, and
   its pass, run to its end, leaves the last commit's state. Where the engine's recovery reads the device's bytes too,
   both steps pass on the shorter log and either can leave such a file. This is read in the code and in the engine's
   source and not run; the outside rows on this change's head are asked for it.
4. *An older index header.* Where the step's one read of the index header answers an older header that is whole in both
   copies, the frames behind the older count are judged by no step in that start, under this rule and under the step
   ahead of it alike. The outside row on this change's head is asked for it.
5. *A changed byte that the page cache keeps in a block that a judged write shares.* A write to the log marks each cached
   block that it touches for writeback, whole. Two writes of the step touch a block that also holds bytes of a frame not
   yet judged. The header's 32 bytes share the log's first block with the first frame, or with several where pages are
   small. A piece that ends inside a block shares that block with the first bytes of the next piece's first frame; a piece
   that ends on a block's edge shares none. Suppose the engine admitted the log, the device holds it as written, and the
   cache holds a changed byte of a frame in such a block. The step marks the block and then refuses at that frame, and the
   kernel can later write the changed byte to the device, though the step wrote nothing of the failing piece. The refusal
   does not show whether that has happened. A later start whose recovery reads that byte admits the commits that end ahead
   of that frame and empties the log, so the put of that frame and every put behind it in that log are absent, or the
   store file is left as the third limit states where an earlier pass had copied such frames. Where the changed byte
   stands in bytes 8 to 23 and the pages are whole, the step ahead of this entry kept those puts if its pass ran to its
   end. Where it stands in a page or in a frame's first 8 bytes, that step wrote the whole piece back, and the puts were
   lost there too. A bit changed in the step's own buffer alone is outside this limit, since no write carries it. This is
   read in the code and not run. A write order that closes it is a change of the form: the header's write behind the
   first piece's judgment closes the first block alone, and the third form of "What waits" judges every frame ahead of
   any write.

## The third limit as an outside measurement read it

Two instances of the third limit's state were measured with no byte of the log laid by hand, each on the outside seat's
own build of this rule and ahead of this change's head:

- *A batch of the blob store.* A batch's spilled frames held zeros at bytes 8 to 23 ahead of its commit. Where the kernel
  writes the log out ahead of the fill-in and the fill-in's write is lost with no error, the batch answers `Ok` and the
  step refuses the log, so none of the batch's payloads reads, where the step ahead of this entry keeps them.
- *The spool, over a real earlier generation.* Beneath a lowered acknowledgement of a sole owner, one block of 4,096
  bytes held earlier bytes equal to the new ones outside one frame's bytes 8 to 23. Where the device keeps that block
  behind a write lost with no error, the step refuses and the 5 appends behind the lost frame are absent. The step ahead
  of this entry loses nothing with no stop, and every acknowledged append, 255, at 2 stops on the image and at 41 on the
  live files. The third form of "What waits" loses none. In that one run 3,697 of 77,059 changed blocks of the spool's log
  were such blocks; the table below reads that share under the service's own commits.

How often a log holds the place of this state, a block whose earlier bytes equal the new ones outside one frame's bytes 8
to 23, was measured under the service's own commits, in eight rows of one run each on one host:

| Store | Such blocks an arrival |
|---|---|
| Record store | 0.34 to 0.70 |
| Spool, bodies of 3,000 bytes | 0.15 to 0.23 |
| Spool, bodies of 200 bytes or less | 0.76 to 0.97 |
| Blob store, a compartment | 0.0002 to 0.0008 |

Of the blocks that a sync changes, 1.1 to 2.4 in 100 of the record store's and 1.6 to 3.2 in 100 of the spool's are such
blocks. These are measured rows and no property of the engine. The exception still needs, beside such a block, the lost
write that the third limit names.

## The two roads of limit 2 in entry 349

Entry 349 names two roads by which an admitted frame can stand under other bytes 8 to 23. The step now refuses both.
Where every write beneath a sync that passed reached the device, the expectation is that no put that answered `Ok` is
absent on either road; the outside rows on this change's head, pending at this commit, read it for each. Where such a
write was lost with no error, the state is the third limit's.

Road 1, a frame of an earlier generation at the same place, arises by the blob store's own calls. In 213,900 puts of one
process that only puts, 125 blocks of 4,096 bytes and 14 whole frames held an earlier generation's bytes equal to the new
ones outside a frame's bytes 8 to 23. That count shows that the road arises, and the table above holds the rate under the
service's own commits. Where the device keeps such a block and the commit at the refused frame answers its error, no put
that answered `Ok` is absent in any row: not under the step ahead of this entry (97 rows), not under this rule (11 rows)
and not under the third form (97 rows). These rows ran on the outside seat's own builds, ahead of this change's head. The
record that this entry rests on gives the three counts alone. It states neither which stops each count covers nor why
this rule's count is 11, so the counts claim no coverage of every stop.

## What waits

Each of these stays as it is, with what brings it forward:

- a defense against a read that is consistent with the chain: an observed wrong read of that kind;
- a shared helper for the three steps: a fourth caller;
- a third form, which judges the whole admitted range with nothing written and then writes each frame's bytes 8 to 23
  from the index's salts and the running checksum. An outside measurement built it, at 81 added lines, twelve landed
  cases that turn and one more read of the log, and read no put absent on the two roads. The decision panel read it as a
  built form and left it a measured candidate. A ticket on it follows only where a row shows a put that answered `Ok`
  absent behind this rule's refusal though every write beneath a sync that passed reached the device, or where a
  deployment's volume is known not to tell its owner of a lost write.

The enrollment of the three stores in a formal lane is recorded as later, behind the first milestone's gate.

## The cases

New cases, one a store, each of five legs in this order: the low bit changed in byte 8 of a frame (its salts' first
word), in byte 16 (its stored checksum's first word), in the frame's last byte (a page byte), in byte 15 (its salts'
second word) and in byte 23 (its stored checksum's second word). The frame is the second of its piece. Each leg holds the
refusal, no checkpoint statement, the store's file and the log as the case left them, and a next open that reads every
commit that the log then holds.

- The record store's
  `a_changed_bit_in_the_log_s_second_frame_is_refused_in_its_salts_its_stored_sum_and_its_page` writes the changed byte
  into the log at the step's `BEGIN` and holds that nothing is synced. Behind the refusal's checks the case itself writes
  the log's admitted bytes back, and the next open runs over those.
- The spool's
  `a_first_open_refuses_a_changed_bit_in_the_second_piece_s_read_and_writes_the_first_piece_alone` changes the bit in
  what the read of the second piece answers and leaves the file. The step's positioned calls end at that read: the
  header and the first piece are written back, and the second piece is not.
- The blob store's
  `a_changed_bit_in_the_logs_second_frame_refuses_a_first_get_with_the_header_alone_written` writes the changed byte into
  the log at the step's `BEGIN` and holds that the thread writes 32 bytes from there to the call's return. Behind the
  refusal's checks the case itself writes the log's admitted bytes back, and the later handle opens over those. It runs
  on Linux, where the thread's count of written bytes stands.

No leg reads what an open over a log that keeps the changed byte answers.

A fourth new case, the record store's `a_frame_that_fails_one_comparison_leaves_its_piece_unwritten`, calls
`rewrite_prefix` over the log of the record store's case above, served from memory by a file that lists each write. One
bit changed in byte 8, 15, 16 or 23 of the second frame fails one of the two comparisons alone: the answer is `Ok(None)`,
and the header's 32 bytes are the only write. Over the unchanged log the header and the piece are written. The case of the
drop below fails both comparisons at once, so its count does not tell a build that moves one of them behind the write.

Three landed cases change, each in a commit of its own. Two are the record store's, and "The two landed cases of the
record store" below holds each. The third:

- The blob store's `at_the_bound_a_pass_beside_a_reader_waits_the_busy_timeout_out` takes its peer's hold of the write
  lock on the test's own thread, from ahead of the handle's statement to behind its answer. The landed form took it from
  a helper that slept 100 ms on a thread of its own, so a stall of 75 ms on the test's thread ended the hold inside the
  handle's wait of 25 ms and failed a correct tree. The case keeps its two assertions and gains one, that the time spent
  is under 2,500 ms. It gives up two readings: a wait put back between about 100 ms and 2,500 ms passes it, where the
  landed form told it, and a wait with no end hangs it, where the landed form turned red. The decision panel ruled this
  form on 22 December 2026.

## The cases of entry 455

Entry 455's section "The cases" opens "New cases:", names seven, and goes on "Eight landed cases change a line." Three
more new cases came with it, one a store, each a rollback-mode file beside a log whose header fails its checksum: the
record store's `a_rollback_mode_store_beside_a_log_whose_header_fails_its_checksum_is_refused_at_each_open`, in
`tests/store_file.rs`, the spool's
`a_first_open_of_a_rollback_mode_file_beside_a_log_whose_header_fails_its_checksum_is_refused_each_time` and the blob
store's `a_rollback_mode_file_beside_a_log_whose_header_fails_its_checksum_refuses_each_first_use`. Its count of eight
sums two groups, "Five plant a made log" and "Three pin the step's positioned calls", which share one case of the spool,
so the two groups hold seven distinct cases. The blob store's turned case is named behind them, and with it eight
distinct landed cases changed: four of the record store, three of the spool and one of the blob store.

## The landed sentences

What holds now is one rule: each frame's salts and stored checksum are compared ahead of its piece's write, and the step
refuses at the first frame that fails. Each sentence below is quoted whole from its entry, with its lines, and what
holds now stands beside it.

### The order of a piece's sum and its write

- `347-`, lines 40 to 42: "It reads the frames in pieces of whole frames, of at most 1 MiB (`PIECE`) and of at least one
  frame. Each frame of a piece enters the running checksum, and then the piece is written back at its own offset from
  the buffer that was summed. No second read of a piece stands between its sum and its write." Now: each frame of a
  piece enters the running checksum and is then compared by its salts and its stored checksum; the piece is written
  back, from that buffer, only where each of its frames passed.
- `348-`, lines 43 to 45: "it reads the frames in pieces of whole frames, of at most 1 MiB and of at least one frame;
  each frame of a piece enters the running checksum, and then the piece is written back at its own offset from the
  buffer that was summed;". Now: the piece is written back only where each of its frames passed.
- `349-`, lines 23 to 25: "It reads the frames in pieces of whole frames, at most 1 MiB and at least one frame. Each
  frame of a piece enters the checksum, over its header's first 8 bytes and its page, and then the piece is written back
  at its own offset from the buffer that was summed, with no second read of it." Now: the piece is written back only
  where each of its frames passed.
- `455-`, line 39: "The refusal by the frames' running checksum stays behind the frames' writes." Now: the comparison of
  the running checksum with the index header's stays behind the last piece's write; the comparison of each frame's salts
  and stored checksum stands ahead of its piece's write.

### The cost of a refusal

- `347-`, lines 580 to 583: "A refused call that passes the index, length and salts checks does the passing call's read,
  checksum and write-back of the admitted range under the write lock, with no sync and no pass, so its cost stays under
  a passing call's; a refusal ahead of the salts check writes nothing, and a retry over an unchanged log and index does
  the same work over the same pages." Now: a call refused at a frame reads the pieces up to the one that holds that
  frame, checksums the frames up to it, and writes back the header and the pieces ahead of that one, with no sync and no
  pass; a call refused by the final sum does the passing call's read, checksum and write-back.

### Bytes 8 to 23 of a frame

- `347-`, lines 304 to 307: "The engine's checksum covers a frame header's first 8 bytes and its page, and no frame's
  salts or stored checksum. A frame of an earlier generation of the log with the admitted frame's page number, commit
  mark and page passes the comparison with other bytes there; a later recovery would end its prefix ahead of that frame.
  No run showed such a log." Now: the step compares both fields itself and refuses such a frame. The place arises under
  the service's own commits, as "The third limit as an outside measurement read it" states.
- `348-`, lines 265 to 268: "The engine's checksum covers a frame header's first 8 bytes and its page, and no frame's
  salts or stored checksum. A frame of an earlier generation with the admitted frame's page number, commit mark and page
  passes the comparison, and so does a change of a page that leaves the engine's sum equal, as the moved cases of the
  cached pages make one." Now: the first claim ends, since the step refuses such a frame. The second stands: a change of
  a page that leaves the engine's sum equal passes each frame's comparisons and the final one. A read with such a change
  is consistent with the chain, the first limit above.
- `348-`, lines 271 to 277: "The step writes each frame's bytes 8 to 23 back as it read them, so a frame whose salts or
  stored checksum are not the ones the engine's recovery computes for it, a frame of an earlier generation among them,
  passes the comparison. Behind a stop inside the pass that leaves the log to a recovery that rebuilds the index from
  it, that recovery admits the frames ahead of such a frame alone (`67919` to `67921`, `67944` to `67948`), and a later
  frame's page stands only where the pass copied it into the file ahead of the stop; a pass that ends with the log
  truncated leaves no log to recover. Read in the engine's source, not run." Now: the step refuses at such a frame ahead
  of its piece's write, so the refusing call runs no pass over it, and each frame that the step writes back holds the
  salts and the stored checksum that the engine's recovery computes for it. An earlier pass of the store can have copied
  such a frame or a later one, and the third limit above holds what a later start then leaves.
- `349-`, lines 329 to 339: "The engine's checksum covers a frame header's first 8 bytes and its page, and no frame's
  salts or stored checksum. Two roads can leave other bytes there under an admitted frame's first 8 bytes and page, and
  both pass the comparison: a frame of an earlier generation of the log that holds the same page number, the same commit
  mark and the same page; and a frame of the same generation that a transaction wrote behind a page it wrote again,
  whose bytes 8 to 23 the engine writes as zeros and fills in at the commit ahead of its sync, where that sync failed
  and the kernel dropped the filled-in header's page. The step then syncs such a frame as it stands. From the
  checkpoint's first write to `spool.db` to the emptied log's sync, a stop of the process, a failed write of `spool.db`
  or a power loss behind the truncation leaves that log in place, and a later recovery stops at that frame; where the
  checkpoint had written pages of frames behind it, the file can then hold pages that the next checkpoint does not bring
  back to one state. No run showed either road or measured that sequence." Now: the step refuses both roads and syncs no
  such frame, and the refusing call runs no checkpoint over it. A checkpoint of an earlier life can have copied frames at
  or behind it, and the file can then hold such pages behind a later start, as the third limit above states. "The two
  roads of limit 2 in entry 349" and "The third limit as an outside measurement read it" hold what was measured.

### The two landed cases of the record store

- `347-`, lines 452 to 457: "`a_drop_behind_the_step_s_first_piece_is_refused_with_the_pieces_written_back_as_read`: a
  log of 955 frames in 3,934,632 bytes, four pieces, whose device's copy equals the log through an offset behind the
  first piece and lacks the last commit. The call is refused, the pieces written back hold the bytes read, the log's
  modification time has moved, the step's thread wrote 3,934,632 bytes between the stop and the call's return, the whole
  admitted range, and a later `open` reads record 1 and the large records 2 to 5 whole and no record 6." Now: the case is
  `a_drop_behind_the_step_s_first_piece_is_refused_with_the_pieces_ahead_written_back`, and the step's thread writes
  3,139,472 bytes, the header and the three whole pieces ahead of the drop, 32 + 3 x 254 x 4,120.
- `347-`, lines 509 to 512: "`the_rewrite_reads_the_checksum_order_from_byte_3_of_the_log` calls `rewrite_prefix` over a
  log of one frame of 32 bytes, once with the low bit of byte 3 set and once with it clear, each with asymmetric words
  and the frame header's bytes 8 to 23 at 0xff: each leg sums to 41 and 64, worked out by hand, and leaves the file's
  bytes as they were. It covers the parser's choice of order; no store of this host writes the big-endian order." Now:
  the frame header's bytes 8 to 15 are zeros, the salts that the case hands over, and its bytes 16 to 23 hold 41 and 64.
  Both expectations stand.

### A frame and the log's own chain

- `348-`, lines 185 to 188, among the forms not taken: "A frame checked against the log's own chain beside the comparison
  (limit 2), a new error variant in place of a new step text, and a block that runs again at each `get` behind a
  refusal: that block would read and write back the admitted log under the write lock each time, and one that then passed
  would give the close setting back on a handle whose puts stay refused." Now: the first of the three stands in the
  step, beside the comparison with the index header; the other two stay out.
- `349-`, lines 183 to 184: "No frame is checked against the log's chain beside the comparison: no run showed a log that
  such a check would refuse and the comparison pass." Now: each frame is checked against the log's chain ahead of its
  piece's write, and the final comparison stays, since a turned-back write's frames hold a chain of their own.

### The log beyond its header

- `455-`, lines 140 to 141, among what waits: "the pages of the log beyond its header under a wrong read: the volume's own
  block check; no row. Its loss, as the outside seat's rows read it, stands in the point below on a wrong read by the
  engine's recovery;". Now: a wrong read of a frame by the step is refused with nothing of its piece written, but for a
  read consistent with the chain, the first limit above. The engine's own wrong read keeps that point.

### What a refusal leaves

Both sentences stand where the step's reads are right. Behind a wrong read the step writes no byte of the failing piece
or of a later one, so each keeps the log's own bytes, but for the writeback of the fifth limit above.

- `347-`, lines 199 to 201: "A refused call's step has copied no frame: the store file keeps the bytes it held at the
  step, no checkpoint ran in the step, and the log's file holds what the step read."
- `349-`, lines 189 to 190: "A refused open has copied no frame: the spool's file keeps its bytes, no checkpoint ran, and
  the log's file holds what the step read."
