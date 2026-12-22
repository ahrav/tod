# The first-use step judges every frame ahead of any write and lays what it writes
Area: SQLite record store

This entry replaces sentences of eight entries, each quoted under "The landed sentences" with what holds now. Four hold
the comparison:
`347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md` for the record store,
`348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md` for the blob store,
`349-the-first-open-compares-the-log-with-the-engine-s-index.md` for the intake spool and
`455-the-first-use-step-requires-a-whole-log-header-at-each-count.md` for all three. Three hold the write that the
comparison came to stand in, and later entries have narrowed them:
`293-the-first-use-step-writes-the-log-again-before-it-copies-a-f.md`,
`294-the-first-use-writes-the-log-again-before-it-copies-a-frame.md` and
`295-the-first-open-writes-the-log-again-before-it-copies-a-frame.md`. The eighth is
`456-a-sole-owner-s-last-close-empties-the-spool-s-log.md`, for one case. This entry changes no other line of the
eight. The run's decision panel ruled this form on 22 December 2026, and #484 holds it as an addition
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
  divide it, and what a write marks beyond that rests on the kernel, as "The kernel's part" states;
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

Where the kernel marks and writes back in units that divide a block, no completed write marks a block that holds a
byte the step did not lay, but for the tail of the last block behind the admitted range.

In the record store `rewrite_prefix` is pass 1: it reads the admitted range once, makes no write and answers the
running sum at each piece's end, or `Ok(None)` where the header's salts differ from the index's or the header is not
whole. It has no rustdoc, and this sentence stands in the place of one. `write_prefix` is pass 2. It answers
`Ok(false)` ahead of any write where the header, read again, holds other salts than the index's or is not whole;
ahead of a piece's write where that piece's sum differs from pass 1's; and behind its writes where the sums it was
given end ahead of the admitted range's end. `compare` turns each refusal of the two into the one answer, with no
sync, and blocks written ahead of a refusal stay written. In the blob store `write_prefix` holds both passes. It
refuses ahead of its first read where the salts it was given differ from the header's or the header is not whole,
which `compare` has judged ahead of the call. In the spool `compare` holds both passes.

## The kernel's part

The step gives the alignment of its writes, and the kernel decides what a write marks. By the source of upstream
Linux, XFS from 6.6 on tracks dirty bytes by file system block, and its write-back skips the clean blocks of a dirty
folio, so the condition holds there. From 5.18 to 6.5 XFS can hold a folio larger than a block in the cache, and it
writes such a folio back whole once a part of it is dirty, unless a backport adds that tracking. A write that ends
inside such a folio can then send the bytes behind its end to the device as the cache holds them, ahead of pass 2's
judgment of them. The first write of pass 2 shows it: it ends at 983,040, and a folio of 128 KiB over 917,504 to
1,048,575 also holds the head of the second piece's first frame at 1,046,512. A larger block would not close this,
since a folio can be larger again. No run was made on such a kernel. The landed entries read the source of Linux
6.18, where the condition holds, and nothing in the service refuses an older kernel.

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

The rows of the last column are of an outside scratch form, of which no line landed. The rows on this change's head
are pending at this commit: an outside measurement runs them, and acceptance 1 of #484 asks their readings in the
pull request's description before it lands. Every row rests on a model in which a write marks its whole page and the
write-back writes marked pages whole, on a host of 4,096-byte pages.

## What the form gives up

- **A second read of the log at a first use.** An outside measurement timed the whole process of a first use beside a
  record store log whose bytes stood in the cache, on the production files of this pull request's draft, `053ed135`:
  over 4,074,712 bytes 23.1 ms (21.9 to 23.8) against the default branch's 24.7 ms (20.1 to 34.5), five runs each, and
  over 244,406,672 bytes 1,176.2 and 1,184.7 ms against 1,106.8 and 1,115.6 ms, two runs each. The figures that #484
  gives are of an outside build ahead of the ticket, by the same measurement: this form's 25.1 ms against 21.6 ms, five
  runs each, and 1,212.4 and 1,193.8 ms against 1,179.6 and 1,136.7 ms, two runs each; the ticket's sentence names the
  two sides the wrong way round. So few runs bound no cost, and none of them had to read the log from the device. Both
  passes run under the engine's write lock, in the blob store also under the handle's
  mutex and in the spool under the first open's exclusive lock. Where the cache cannot hold the log from one pass to
  the next, the second read comes from the device and lengthens that hold, by a time that nobody has measured. A
  first use beside an empty log, or beside a log at a count of 0, reads as it did.
- **16 bytes of each frame as the log held them.** The step writes a frame's salts and stored sum from its own
  computation, so a changed byte there is laid anew and the open passes.
- **The stops inside pass 2, up to its sync.** The third limit below names them.
- **The hold on a piece's pages between the passes.** The landed step wrote each piece back right behind its read, so
  its pages were dirty from then on and the kernel could not drop them. Pass 1 writes nothing, so a page that an
  earlier failed sync left clean and off the device stays clean until pass 2 writes its piece. The landed step had
  the same exposure up to its own read of a piece: this form widens the window and does not open it. The fourth
  limit below says what a drop in it costs.

## The limits

- A wrong read that leaves the running sum equal passes both passes: the engine's checksum is the one judge of a
  frame's first 8 bytes and page. As read; no row.
- The engine's own wrong read at a start stays the stated limit of entry 455, in its point on a wrong read by the
  engine's recovery.
- A stop inside pass 2, up to its sync, can lose puts where the device held other bytes at bytes 8 to 23 of a frame
  behind a prefix, or zeros there in a batch's spilled frames. A row of the outside measurement counts those stops,
  pending at this commit. A write
  that fails behind a part of its bytes leaves the last block that it reached laid in part, as a failed write of the
  landed step did; no row.
- A drop of a piece's clean pages between the passes, over a device that lacks them. Pass 2 then reads the device's
  bytes. Where they give another sum the step refuses, and a later start reads what the device holds, where the
  landed step had already marked that piece for its sync. The answer of a commit whose own sync failed was its error,
  so such a drop loses no acknowledged put by itself. A put that answered `Ok` is at stake where an earlier failed
  sync left frames ahead of it off the device, and under `Durability::NoSync` in the blob store. The loss is read
  from the code and unmeasured: #484 lists no row that drops the pages behind pass 1's read of a piece and ahead of
  pass 2's, on this form or, behind that piece's write, on the landed step.
- A kernel that writes back a folio larger than a block whole, as "The kernel's part" states. No row: the outside
  model marks pages of 4,096 bytes, and a run that shows it needs XFS on such a kernel, a folio over the end of a
  write that is not the last, and a read of the device's copy.
- Behind an index header of an older count that is whole in both copies, the step judges the frames up to that count
  and none behind it, as landed.
- The tail of the last block behind the admitted range holds what the cache holds there. A changed byte there left 0
  of 505 puts absent in an outside measurement of the record store, one run a row, over a log of 1,001 frames with 8
  admitted and byte 12 of the ninth changed in the cache alone, on four builds: the default branch, the form of #469,
  another outside form and the outside build of this form. No single changed byte makes such a frame chain.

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
that serves each read in two halves and can change one byte the second time it serves it. Both also run a log of two
whole pieces; the record store's a list of sums that ends early and salts other than the header's; the blob store's
other salts, salts of 7 bytes and a header that is not whole. A failed read has a case in each store: the second
read of the header, of the first piece and of the second in the record store's
`a_failed_read_of_the_second_pass_ends_it_with_the_system_s_error`; a read of either piece in either pass in the blob
store's `a_failed_read_of_a_frame_in_either_pass_answers_the_system_s_error`; and the second read of the second piece
through an open in the spool's
`a_failed_second_read_of_a_piece_refuses_the_open_at_the_logs_step_with_the_systems_code`. The others: in the blob
store `the_comparison_lays_each_frames_salts_and_stored_checksum_over_changed_ones`; and in the spool
`a_first_open_writes_a_log_of_two_whole_pieces_to_its_end`,
`a_first_open_refuses_a_changed_page_byte_of_a_later_piece_and_writes_nothing`,
`a_first_open_lays_each_frames_salts_and_stored_checksum_over_changed_ones` and
`a_first_open_refuses_a_page_byte_that_changed_behind_its_first_read_ahead_of_that_pieces_write`.

Thirteen landed cases change an expectation by the form, and the description names each with its old and its new
value. Two of them take a new name, since the form makes the old one false: the spool's
`a_failed_write_of_a_piece_of_frames_refuses_the_open_at_the_logs_step_with_the_systems_code` is
`a_failed_write_of_a_block_of_judged_frames_refuses_the_open_at_the_logs_step_with_the_systems_code`, and the blob
store's `beside_a_log_just_past_two_pieces_the_second_write_takes_four_write_calls` ends in `three_write_calls`. The
blob store's `at_the_bound_a_pass_beside_a_reader_waits_the_busy_timeout_out` holds its peer's lock by a channel in
the place of a sleep of 100 ms, which a stall of the test's thread could outlast. With the lock held for up to
2,500 ms, a wait that the handle puts back at any length from 25 ms up to that bound passes this case; no wait, one
of 5,000 ms and one with no end do not.

A third takes a new name for what it counts: the blob store's
`beside_a_log_just_past_two_pieces_the_second_write_reads_each_piece_once` ends in `reads_each_piece_twice`, for nine
reads over three pieces. The record store's
`a_drop_behind_the_step_s_first_piece_is_refused_with_the_pieces_written_back_as_read` keeps a name that the form
makes false: it holds that no byte is written.

Two names hold in part. The spool's
`a_first_open_passes_a_long_log_and_writes_each_piece_of_whole_frames_back_once` writes each admitted byte once, by
writes that do not follow the pieces. In the record store's `the_second_write_puts_back_no_piece_longer_than_1_mib`
the bound on a write holds for its log of 600 frames; a last write can reach 1 MiB and one block.

A changed byte that the page cache alone holds, a stop inside pass 2 and a refused sync stand outside the
repository's cases. The rows of the outside measurement alone can observe them, and they are pending at this commit.
No case drives the record store's `compare` through a refusal of `write_prefix`: `compare` takes a file, which no
case can change between the passes. The two refusals share one branch there, which the case of pass 1's refusal
holds through a real open.

## The landed sentences

What holds now is one rule: the step reads and judges the whole admitted range ahead of its first write, and then
writes whole blocks from frames that it judged a second time, with each frame's salts and stored sum laid, behind the
log header as its judged read gave it. Each sentence below is quoted whole from its entry, with its lines, and what
holds now stands beside it.

### Of entry 293

- Lines 37 to 38: "It reads those bytes through the descriptor in pieces of at most 1 MiB (`PIECE`), writes each piece
  back at its own offset, and syncs the log through the function that takes the step's other syncs." Now: at a count
  above 0 it reads the frames twice in such pieces and the log's header ahead of each pass, writes whole blocks from
  offset 0 behind a pass that judged every frame, and then syncs the log as that sentence says.
- Lines 165 to 166: "The bytes it writes are the bytes it read, under the engine's write lock." Now: on a sound log
  they are. In a frame whose bytes 8 to 23 differ from the engine's, the step writes the index's salts and its own
  running sum there.
- Lines 167 to 169: "The second write holds the write lock while it reads, writes and syncs the log: beside a log whose
  frames reach near the bound of 256 MiB, the length at which a handle's pass runs ahead of a commit, that is a read
  and a write of that much and one sync, and a peer's commit waits behind it under the peer's own busy policy." Now:
  that is two reads and one write of that much and one sync.

### Of entry 294

- Lines 30 to 32: "it reads the log's header of 32 bytes and that many frames, 24 bytes and one page each, through its
  descriptor in pieces of at most 1 MiB and writes each piece back at its own offset, up to the log's length that the
  descriptor reads under the lock;" Now, beside what entry 348 changed there: it reads the header once and the frames
  twice, and pass 2 writes whole blocks from offset 0.
- Lines 304 to 308: "By the code, each such first use reads and writes the smaller of 32 + frames x (page size + 24)
  bytes and the log's length under the write lock, from `BEGIN IMMEDIATE` to `ROLLBACK`, and syncs the log once more;
  beside a log file longer than its live frames it writes as many bytes as the header and the counted frames hold, by
  the count of written bytes of the case
  `beside_a_log_longer_than_its_frames_the_first_use_writes_the_counted_bytes_alone`." Now: a first use that passes
  reads the header once and the counted frames twice, and writes those bytes once.
- Lines 308 to 309: "The piece of 1 MiB bounds the buffer; the bytes written and the time the lock is held grow with the
  log." Now: a block and a piece together bound the buffer, at most 1,114,112 bytes; the rest holds.

### Of entry 295 of the spool

- Lines 19 to 20: "It reads those bytes through its descriptor in pieces of at most 1 MiB and writes each piece back at
  its own offset, then syncs the log through the function that takes the open's other syncs." Now: it reads the header
  once and the frames twice, writes whole blocks from offset 0 in pass 2, and then syncs the log as that sentence
  says.
- Lines 103 to 105: "The step's cost grows with the frame count: the write reads and writes back at most 32 bytes and,
  for each counted frame, 24 bytes and one page, whether or not a later frame wrote the same page again; the sync
  behind it syncs the log's file, whatever that write's range." Now: it reads each counted frame twice and writes it
  once; the rest holds.
- Lines 112 to 113: "The bytes it writes are the bytes it read, under the engine's write lock." Now: as the point of
  lines 165 to 166 of entry 293.
- Lines 123 to 126: "In the crate's test build `rewrite` reads and writes through a trait that records each completed
  positioned call: from the reading to the log's first sync the record holds `BEGIN` and then each piece of the header
  and the counted frames, at most 1 MiB, read and written back at its own offset, and nothing of the zeros past them,
  and at that sync the log holds the bytes it held ahead of the open." Now: behind `BEGIN` the record holds the
  header's read, one read of each piece, and then for each piece its second read and one write of blocks; the rest
  holds.

### Of entry 347

- Lines 22 to 23: "`rewrite`, the function of the second write, does these things in this order beside a log that holds
  bytes, for `open` and for `from_connection` alike, and `compare`, `index_header` and `rewrite_prefix` hold its
  comparison:" Now: `write_prefix` holds a part of the comparison too, the header's second read and each piece's
  second sum.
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
- Lines 185 to 188, in the clause on a block that runs again: "that block would read and write back the admitted log
  under the write lock each time, and one that then passed would give the close setting back on a handle whose puts
  stay refused." Now: such a block, which the store does not have, would read the log and write nothing each time pass
  1 refused it, and could follow writes of blocks where pass 2 did. The second reason stands.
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
  over the bytes it reads to write back." Now: each such open that passes reads the log's header once and each
  admitted frame twice, runs the engine's checksum over both reads of the frames and writes the range once. An open
  that pass 1 refuses reads the range once and writes nothing.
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

- Lines 13 to 15: "The first-use step is `compare` and `rewrite_prefix` of `crates/tod-store-sqlite/src/lib.rs`,
  `compare` of `crates/tod-intake-spool/src/lib.rs` and `compare` of `crates/tod-blob-fs/src/write.rs`, each under its
  `rewrite`'s `BEGIN IMMEDIATE`." Now: `write_prefix` of the record store and of the blob store belong to the step too,
  as "The rule" lists.
- Lines 17 to 19: "One private function of each crate, `whole_header`, says whether a header is whole, by the crate's own
  `checksum`, and the step calls it at two places." Now: that holds in the spool. The record store calls it at three
  places, the third in `write_prefix` on the header read again, once pass 1's last sum equals the index's. The blob
  store calls it at three, the third in `write_prefix` on the header that `compare` read and judged.
- Lines 22 to 24: "In the record store that place is `rewrite_prefix`, which answers `Ok(None)` as it does for other
  salts, and `compare` turns that into the refusal; in the spool and the blob store it is `compare`." Now: in the
  record store it is also `write_prefix`, which answers `Ok(false)`, and `compare` turns each into the refusal. In the
  spool and the blob store it stays `compare`, whose check stands ahead of `write_prefix`'s in the blob store.
- Lines 37 to 38: "Every other check, refusal, write and sync of the step stands, in its order." Now: the checks
  ahead of the frames and the sync stand in their order; the header has no write of its own, and each write follows a
  pass over every frame.
- Lines 41 to 42: "Counted from the code, the cost is a checksum of 24 bytes and, at a count of 0, a read of the log's
  length and, of a log of 32 bytes or more, a read of its 32 bytes." Now: at a count above 0 the header's rule costs a
  second checksum of 24 bytes in the record store and in the blob store, and in the record store a second read of 32
  bytes.
- Line 39: "The refusal by the frames' running checksum stays behind the frames' writes." Now: that refusal stands
  ahead of the step's first write.
- Line 140, in its point: "the pages of the log beyond its header under a wrong read: the volume's own block check; no
  row." Now: a wrong read of a page by the step is refused with nothing written in pass 1, and ahead of that piece's
  write in pass 2, unless it leaves the running sum equal. The engine's own wrong read stays the limit of that
  entry's later point.
- Lines 268 to 270, under "Now:": "where they are equal and the header is whole it writes the header back and starts
  the running checksum over the header's first 24 bytes; where they differ or the header is not whole it refuses and
  writes nothing." Now: as the point of lines 38 to 39 of entry 347 above.
- Lines 273 to 274, under "Now:": "where they are equal and the header is whole it writes the header back and starts
  the running checksum; where the header is not whole it refuses and writes nothing." Now: as the point of lines
  40 to 42 of entry 348 above.
- Lines 276 to 277, under "Now:": "where they are equal and the header is whole it writes the header back and starts
  that checksum; where the header is not whole it refuses and writes nothing." Now: as the point of lines 21 to 22
  of entry 349 above.
- Lines 284 to 285, under "Now:": "behind the last piece it compares the running checksum with the index header's,
  and where they are equal it syncs the log; the step writes the header once, ahead of the frames." Now: where they
  are equal pass 2 runs and then the sync; the step writes the header once, at the head of the first write, with the
  first frames.
