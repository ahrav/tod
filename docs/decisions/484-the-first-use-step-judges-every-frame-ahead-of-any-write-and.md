# The first-use step judges every frame ahead of any write and lays what it writes
Area: SQLite record store

This entry replaces sentences of four entries, each quoted under "The landed sentences" with what holds now:
`347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md` for the record store,
`348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md` for the blob store,
`349-the-first-open-compares-the-log-with-the-engine-s-index.md` for the intake spool and
`455-the-first-use-step-requires-a-whole-log-header-at-each-count.md` for all three. Every other line of those
entries stands. The run's decision panel ruled this form on 22 December 2026, and #484 holds it as an addition
under package 1, "Records and store" (#19).

## The rule

The first-use step is `compare`, `rewrite_prefix` and `write_prefix` of `crates/tod-store-sqlite/src/lib.rs`,
`compare` of `crates/tod-intake-spool/src/lib.rs`, and `compare` and `write_prefix` of
`crates/tod-blob-fs/src/write.rs`, each under its `rewrite`'s `BEGIN IMMEDIATE`. The words of this entry:

- a frame is 24 bytes and one page of the log; its bytes 8 to 15 are its salts, and its bytes 16 to 23 are its
  stored sum, two big-endian words;
- the running sum is the engine's checksum over the log header's first 24 bytes and then each frame's first 8 bytes
  and page;
- the admitted range runs from offset 0 to 32 bytes and as many frames as the index header counts;
- a piece is one read of whole frames, at most 1 MiB;
- a block is 65,536 bytes of the log, counted from offset 0. Cache pages of 4,096, 16,384 and 65,536 bytes each
  divide it;
- the refusal is each store's landed answer at the step text "compare the log with the engine's index".

The landed checks of the index header, the counts, the log's length and the log's header stand first, in their
order and with their refusals. At a count above 0 two passes follow.

1. **Pass 1 judges and writes nothing.** The step reads each piece, adds each frame's first 8 bytes and page to the
   running sum and keeps the sum at each piece's end. Behind the last piece it compares the sum with the index
   header's two words and answers the refusal where they differ. A refusal there leaves every byte of the log.
2. **Pass 2 judges again and writes what it laid.** The step holds one run of laid bytes, which starts at offset 0
   as the 32 header bytes that it read and judged. It reads each piece again. For each frame it adds the first
   8 bytes and the page to a second running sum, started as the first, sets the frame's salts to the index
   header's, and sets its stored sum to that running sum. At the piece's end it compares the second sum with the
   one that pass 1 kept for that piece. Where they differ it answers the refusal and writes nothing more. Where
   they are equal the piece joins the laid bytes, and the step makes one write from the offset where they start:
   behind the last piece all that it holds, which ends at the admitted range's end, and behind any other piece the
   bytes up to the last block bound that they reach, with the rest kept. Then it syncs the log.

On a log of n pieces the calls are the header's read, n reads of pass 1, and then for each piece its second read
and one write. The record store reads and judges the header once more ahead of pass 2. A write that is not the last
is at most 1 MiB. The last write, and the laid bytes that the step holds, stay under 1,114,112 bytes, 1 MiB and one
block together. A failed read or write of either pass answers the landed error for the log's I/O.

No completed write marks a block that holds a byte the step did not lay, but for the tail of the last block behind
the admitted range.

In the record store `rewrite_prefix` is pass 1: it reads the admitted range once, makes no write and answers the
running sum at each piece's end, or `Ok(None)` where the header's salts differ from the index's or the header is not
whole. It has no rustdoc, and this sentence stands in the place of one. `write_prefix` is pass 2 and answers
`Ok(false)` where it refuses. In the blob store `write_prefix` holds both passes, and in the spool `compare` does.

## A sound log keeps every byte

The engine writes each admitted frame with the header's salts and the running sum, so on a log with no fault the
laid bytes equal the bytes read. The step writes them all the same: the write marks the pages for the sync, which
then covers pages that an earlier refused sync left clean.

## Why

A write of part of a block marks the whole block. The landed step wrote the header ahead of its first read of a
frame, and each piece ahead of the comparison that would refuse it. The form of #469 put a judgment of each frame
ahead of its piece's write. It did not land: behind its refusal, a byte that the page cache alone holds changed can
reach the device inside a block that an earlier write of the step marked, and the next start then admits less of the
log.

An outside measurement read three rows over a log of four pieces that the device holds as written, with one cached
byte changed behind the engine's admission:

| The changed byte | The landed step | The form of #469 | This form |
|---|---|---|---|
| at bytes 8 to 23 of the first frame, or of the second piece's first frame | opens, no put absent | refuses; the next start opens over 460 or 338 of 490 puts absent | opens, none absent |
| in a page of those frames | refuses with every piece written; 460 or 338 absent | the same | refuses with nothing written; none absent |
| in a page of a block that no earlier write shares | 337 of 490 absent | refuses; none absent | refuses with nothing written; none absent |

The rows of the last column are of an outside scratch form, of which no line landed; the pull request's description
names the rows on its own head. Every row rests on a model in which a write marks its whole page and the write-back
writes marked pages whole, on a host of 4,096-byte pages.

## What the form gives up

- **A second read of the log at a first use.** The outside build read 25.1 ms against 21.6 at 4,074,712 bytes, and
  1,212 and 1,194 ms against 1,180 and 1,137 at 244,406,672 bytes. A first use beside an empty log, or beside a log
  at a count of 0, reads as it did.
- **16 bytes of each frame as the log held them.** The step writes a frame's salts and stored sum from its own
  computation, so a changed byte there is laid anew and the open passes.
- **The stops inside pass 2, up to its sync.** The third limit below names them.

## The limits

- A wrong read that leaves the running sum equal passes both passes: the engine's checksum is the one judge of a
  frame's first 8 bytes and page. As read; no row.
- The engine's own wrong read at a start stays the stated limit of entry 455, in its point on a wrong read by the
  engine's recovery.
- A stop inside pass 2, up to its sync, can lose puts where the device held other bytes at bytes 8 to 23 of a frame
  behind a prefix, or zeros there in a batch's spilled frames. The outside measurement counts those stops. A write
  that fails behind a part of its bytes leaves the last block that it reached laid in part, as a failed write of the
  landed step did; no row.
- Behind an index header of an older count that is whole in both copies, the step judges the frames up to that count
  and none behind it, as landed.
- The tail of the last block behind the admitted range holds what the cache holds there. A changed byte there left 0
  of 505 puts absent on four outside builds, and no single changed byte makes such a frame chain.

No measurement ran the service's own start over a byte changed in the cache, a real kernel's write-back, or a first
use under a memory bound that cannot hold the log.

## What a caller and an operator see

A first use beside a sound log answers as it did and leaves the same bytes. A first use beside a log whose frames
differ from what the engine admitted is refused as it was, now with the log's bytes and its modification time as
they stood where pass 1 refuses. A first use beside a log whose admitted frames hold other bytes at bytes 8 to 23
alone still passes, and the log then holds the engine's own bytes there. Where a page, or a frame's first 8
bytes, reads otherwise in pass 2 than in pass 1, the step refuses ahead of that piece's write. No public item,
port, error value, step text or statement changes, and the operator's acts at a refusal stay those of entry 455.

## The cases

New cases: in the record store and in the blob store, under one name,
`the_second_pass_lays_salts_and_sums_in_whole_blocks_and_refuses_a_piece_that_changed`, over a file of the case's own
that serves each read in two halves and can change one byte the second time it serves it; in the blob store
`the_comparison_lays_each_frames_salts_and_stored_checksum_over_changed_ones`; and in the spool
`a_first_open_refuses_a_changed_page_byte_of_a_later_piece_and_writes_nothing`,
`a_first_open_lays_each_frames_salts_and_stored_checksum_over_changed_ones` and
`a_first_open_refuses_a_page_byte_that_changed_behind_its_first_read_ahead_of_that_pieces_write`.

Thirteen landed cases change an expectation by the form, and the description names each with its old and its new
value. Two of them take a new name, since the form makes the old one false: the spool's
`a_failed_write_of_a_piece_of_frames_refuses_the_open_at_the_logs_step_with_the_systems_code` is
`a_failed_write_of_a_block_of_judged_frames_refuses_the_open_at_the_logs_step_with_the_systems_code`, and the blob
store's `beside_a_log_just_past_two_pieces_the_second_write_takes_four_write_calls` ends in `three_write_calls`. The
blob store's `at_the_bound_a_pass_beside_a_reader_waits_the_busy_timeout_out` holds its peer's lock by a channel in
the place of a sleep of 100 ms, which a stall of the test's thread could outlast.

A changed byte that the page cache alone holds, a stop inside pass 2 and a refused sync stand outside the
repository's cases. The outside measurement alone observes them. No case fails a read of pass 2, and no case of the
blob store fails a read of a frame.

## The landed sentences

What holds now is one rule: the step reads and judges the whole admitted range ahead of its first write, and then
writes whole blocks from bytes that it judged a second time, with each frame's salts and stored sum laid. Each
sentence below is quoted whole from its entry, with its lines, and what holds now stands beside it.

### Of entry 347

- Lines 38 to 39: "Where they are equal it writes the header back and starts the running checksum over the header's
  first 24 bytes; where they differ it refuses and writes nothing." Now: where they are equal and the header is
  whole it starts the running checksum over the header's first 24 bytes and writes nothing yet; the header goes out
  at the head of pass 2's first write. Where they differ or the header is not whole it refuses and writes nothing.
- Lines 40 to 42: "Each frame of a piece enters the running checksum, and then the piece is written back at its own
  offset from the buffer that was summed." Now: each frame of a piece enters the running checksum, whose value at the
  piece's end is kept, and pass 1 writes no piece. Pass 2 writes blocks, not pieces at their own offsets.
- Line 42: "No second read of a piece stands between its sum and its write." Now: pass 2 reads each piece a second
  time, sums it again, requires the sum of pass 1 and writes from the buffer that it summed the second time.
- Lines 43 to 44: "Behind the last piece it compares the running checksum with the index header's. Where they are
  equal it syncs the log through the step's sync function; where they differ it refuses." Now: where they are equal
  pass 2 runs, and the sync follows it; where they differ the step refuses with nothing written.
- Lines 199 to 201: "A refused call's step has copied no frame: the store file keeps the bytes it held at the step,
  no checkpoint ran in the step, and the log's file holds what the step read. The pieces that the step wrote back
  hold the bytes it read, with no sync behind them." Now: a refusal of pass 1 leaves every byte of the log with no
  write. Behind a refusal of pass 2 the blocks written hold bytes that both passes judged, with each frame's salts
  and stored sum laid, and no sync behind them.
- Lines 273 to 274: "Each `open` and `from_connection` beside a log that holds admitted frames runs the engine's
  checksum over the bytes it reads to write back; the section on the cost states the figures." Now: each such call
  reads the admitted range twice, runs the engine's checksum over both reads and writes the range once.
- Lines 305 to 307: "A frame of an earlier generation of the log with the admitted frame's page number, commit mark
  and page passes the comparison with other bytes there; a later recovery would end its prefix ahead of that frame."
  Now: such a frame passes the comparison, and the step lays the admitted salts and stored sum over those bytes, so
  behind the step's sync a later recovery reads past it.
- Lines 452 to 457: "`a_drop_behind_the_step_s_first_piece_is_refused_with_the_pieces_written_back_as_read`: a log of
  955 frames in 3,934,632 bytes, four pieces, whose device's copy equals the log through an offset behind the first
  piece and lacks the last commit. The call is refused, the pieces written back hold the bytes read, the log's
  modification time has moved, the step's thread wrote 3,934,632 bytes between the stop and the call's return, the
  whole admitted range, and a later `open` reads record 1 and the large records 2 to 5 whole and no record 6." Now:
  the case keeps its name, no piece is written back, the log's modification time stands and the step's thread wrote
  0 bytes; the log, the refusal and what the later `open` reads hold.
- Lines 549 to 552: "`a_failed_read_or_write_of_the_log_ends_the_rewrite_with_the_system_s_error` calls
  `rewrite_prefix` over a file of the case's own that fails one read or one write with the code 5: the header's read,
  the header's write, the second piece's read and the second piece's write each answer that error, the first two with
  0 bytes written and the last two with 1,046,512; with no failure the call answers the sum and writes the whole
  range." Now: the case calls `rewrite_prefix` and then, where it answered sums, `write_prefix`. The header's read,
  the first write at offset 0 and the second piece's read answer the error with 0 bytes written, and the write at
  983,040 answers it with 983,040. With no failure the calls answer three sums and `Ok(true)`, and the whole range is
  written.
- Lines 563 to 567: "A piece written back from a second read of it through the step's descriptor, behind its sum,
  turns `the_second_write_puts_back_no_piece_longer_than_1_mib` red at `next read offset` (left 32, right 1,046,512):
  that case's file checks the offset of each read. A change of the log's bytes between two reads of one piece inside
  the step has no case, since the crate gives a case no call between them; the diff shows each piece written from the
  buffer that was summed." Now: the second read is the rule, that case sets its file's read offset back to 0 between
  the passes, and the new case of the two passes changes a byte between two reads of one piece.
- Lines 576 to 577: "Each `open` and `from_connection` beside a log that holds admitted frames runs the engine's
  checksum over the bytes it reads to write back." Now: as the point of lines 273 to 274 above.
- Lines 580 to 583: "A refused call that passes the index, length and salts checks does the passing call's read,
  checksum and write-back of the admitted range under the write lock, with no sync and no pass, so its cost stays
  under a passing call's; a refusal ahead of the salts check writes nothing, and a retry over an unchanged log and
  index does the same work over the same pages." Now: a call that pass 1 refuses does one read and one checksum of
  the range and no write, and a retry does the same work.

### Of entry 348

- Lines 40 to 42: "else it reads the log's header of 32 bytes through the block's descriptor and compares its salts
  with the index header's, and where they are equal it writes the header back and starts the running checksum over
  the header's first 24 bytes;" Now: where they are equal and the header is whole it starts the running checksum and
  writes nothing yet.
- Lines 43 to 45: "it reads the frames in pieces of whole frames, of at most 1 MiB and of at least one frame; each
  frame of a piece enters the running checksum, and then the piece is written back at its own offset from the buffer
  that was summed;" Now: pass 1 reads and sums the pieces and writes none; pass 2 reads each piece again and writes
  whole blocks from bytes it judged and laid.
- Lines 208 to 210: "A refused call has copied no frame: the compartment's file keeps its bytes, no checkpoint ran,
  the pieces that the step wrote back hold the bytes it read with no sync behind them, and the handle's close leaves
  both files as they are." Now: a refusal of pass 1 has written nothing; behind a refusal of pass 2 the blocks
  written hold judged bytes with salts and stored sums laid, and no sync behind them.
- Lines 271 to 276: "The step writes each frame's bytes 8 to 23 back as it read them, so a frame whose salts or
  stored checksum are not the ones the engine's recovery computes for it, a frame of an earlier generation among
  them, passes the comparison. Behind a stop inside the pass that leaves the log to a recovery that rebuilds the
  index from it, that recovery admits the frames ahead of such a frame alone (`67919` to `67921`, `67944` to
  `67948`), and a later frame's page stands only where the pass copied it into the file ahead of the stop; a pass
  that ends with the log truncated leaves no log to recover." Now: the step lays those bytes from the index's salts
  and its own running sum. Such a frame still passes, and behind the step's sync a recovery admits it. A stop inside
  pass 2, ahead of that sync, can leave it on the device as it was.
- Lines 309 to 311: "A first `get` beside N admitted frames reads and writes back 32 + N x (page size + 24) bytes
  under the write lock, syncs the log, runs the truncating pass and syncs it again; the service's start pays it at
  its first read of a compartment." Now: it reads the header once and the frames twice, and writes those bytes once;
  the rest holds.

### Of entry 349

- Lines 21 to 22: "Where they are equal it writes the header back and starts the engine's running checksum over the
  header's first 24 bytes." Now: where they are equal and the header is whole it starts that checksum and writes
  nothing yet.
- Lines 23 to 25: "Each frame of a piece enters the checksum, over its header's first 8 bytes and its page, and then
  the piece is written back at its own offset from the buffer that was summed, with no second read of it." Now: pass
  1 writes no piece, and pass 2 reads each piece a second time, requires pass 1's sum of it and writes whole blocks.
- Lines 26 to 27: "Behind the last piece it compares the checksum with the index header's. Where they are equal it
  syncs the log through the function that takes the open's other syncs." Now: where they are equal pass 2 runs, and
  the sync follows it.
- Lines 189 to 190: "A refused open has copied no frame: the spool's file keeps its bytes, no checkpoint ran, and the
  log's file holds what the step read. The pieces that the step wrote back hold the bytes it read, with no sync
  behind them." Now: a refusal of pass 1 leaves every byte of the log with no write; behind a refusal of pass 2 the
  blocks written hold judged bytes with salts and stored sums laid, and no sync behind them.
- Lines 213 to 214: "Each open that runs the step beside a log that holds admitted frames runs the engine's checksum
  over the bytes it reads to write back." Now: each such open reads the admitted range twice, runs the engine's
  checksum over both reads and writes the range once.
- Lines 235 to 245, in the clause on the log's calls, lines 237 to 238: "its control (passed, the record of the log's
  calls the header's read and write and then one read and one write of each piece of whole frames)". Now: that record
  is the header's read, one read of each of the four pieces, and then for each piece its second read and one write,
  at 0, 983,040, 2,031,616 and 3,080,192.
- Lines 265 to 268: "One case fails the read of the second piece of a log of four pieces and one its write: each open
  answers `Failed` at "sync the spool's log" with that code, with `BEGIN` and `ROLLBACK` alone, the directory's sync
  alone and the positioned calls made ahead of the failed one; the two files keep their bytes and the next open runs
  the step whole." Now: the second case fails the second write, at offset 983,040, and the calls ahead of the failed
  one are two for the read and eight for the write.
- Lines 270 to 272: "Seventeen landed cases move by the four sentences of this rule: the count from the index header
  under the lock, nothing of the log at a count of 0, a cut log refused at the comparison's step text, and the write
  by the header and then pieces of whole frames." Now: the fourth sentence is the write of whole blocks behind a pass
  that judged every frame.
- Lines 334 to 338: "The step then syncs such a frame as it stands. From the checkpoint's first write to `spool.db` to
  the emptied log's sync, a stop of the process, a failed write of `spool.db` or a power loss behind the truncation
  leaves that log in place, and a later recovery stops at that frame; where the checkpoint had written pages of
  frames behind it, the file can then hold pages that the next checkpoint does not bring back to one state." Now: the
  step lays that frame's salts and stored sum and syncs them, so behind that sync a later recovery reads past the
  frame. A stop inside pass 2, ahead of the sync, can leave the frame on the device as it was.

### Of entry 455

- Line 39: "The refusal by the frames' running checksum stays behind the frames' writes." Now: that refusal stands
  ahead of the step's first write.
- Line 140, in its point: "the pages of the log beyond its header under a wrong read: the volume's own block check; no
  row." Now: a wrong read of a page by the step is refused with nothing written in pass 1, and ahead of that piece's
  write in pass 2, unless it leaves the running sum equal. The engine's own wrong read stays the limit of that
  entry's later point.
- Lines 268 to 270, under "Now:": "where they are equal and the header is whole it writes the header back and starts
  the running checksum over the header's first 24 bytes; where they differ or the header is not whole it refuses and
  writes nothing." Now: as the first point of entry 347 above.
- Lines 273 to 274, under "Now:": "where they are equal and the header is whole it writes the header back and starts
  the running checksum; where the header is not whole it refuses and writes nothing." Now: as the first point of
  entry 348 above.
- Lines 276 to 277, under "Now:": "where they are equal and the header is whole it writes the header back and starts
  that checksum; where the header is not whole it refuses and writes nothing." Now: as the first point of entry 349
  above.
- Lines 284 to 285, under "Now:": "behind the last piece it compares the running checksum with the index header's,
  and where they are equal it syncs the log; the step writes the header once, ahead of the frames." Now: where they
  are equal pass 2 runs and then the sync; the step writes the header once, at the head of the first write, with the
  first frames.
