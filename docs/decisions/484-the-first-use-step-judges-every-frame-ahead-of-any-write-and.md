# The first-use step judges a log of at most 8 MiB ahead of any write and lays what it writes
Area: SQLite record store

This entry replaces sentences of seven entries, each quoted under "The landed sentences" with what holds now. Four hold
the comparison:
`347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md` for the record store,
`348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md` for the blob store,
`349-the-first-open-compares-the-log-with-the-engine-s-index.md` for the intake spool and
`455-the-first-use-step-requires-a-whole-log-header-at-each-count.md` for all three. Three hold the write that the
comparison came to stand in, and later entries have narrowed them:
`293-the-first-use-step-writes-the-log-again-before-it-copies-a-f.md`,
`294-the-first-use-writes-the-log-again-before-it-copies-a-frame.md` and
`295-the-first-open-writes-the-log-again-before-it-copies-a-frame.md`. This entry changes no other line of the
seven. The run's decision panel ruled this form on 22 December 2026, in the place of an earlier form of this ticket
that read each piece twice. What a refusal writes was ruled on 23 December 2026, behind a review of the form as
built. #484 holds the change as an addition under package 1, "Records and store" (#19).

## The rule

The first-use step is `compare`, `write_prefix`, `lay_prefix` and `rewrite_prefix` of
`crates/tod-store-sqlite/src/lib.rs`, `compare` of `crates/tod-intake-spool/src/lib.rs`, and `compare`,
`write_prefix` and `lay_prefix` of `crates/tod-blob-fs/src/write.rs`, each under its `rewrite`'s `BEGIN IMMEDIATE`.
The words of this entry:

- a frame is 24 bytes and one page of the log; its bytes 8 to 15 are its salts, and its bytes 16 to 23 are its
  stored sum, two big-endian words;
- the running sum is the engine's checksum over the log header's first 24 bytes and then each frame's first 8 bytes
  and page;
- the admitted range runs from offset 0 to 32 bytes and as many frames as the index header counts;
- a piece is one read of whole frames, at most 1 MiB;
- a block is 65,536 bytes of the log, counted from offset 0. Cache pages of 4,096, 16,384 and 65,536 bytes each
  divide it, and what a write marks beyond that rests on the kernel, as "The kernel's part" states;
- a short log is one whose admitted range ends at or below 8 MiB, 8,388,608 bytes, and a long log is one whose
  admitted range ends above it. The constant `SHORT` of each store holds the bound;
- the refusal is each store's landed answer at the step text "compare the log with the engine's index";
- a frame continues the chain where its salts are the log header's and its stored sum is the running sum behind it,
  each as read. The break is the first frame that does not.

The landed checks of the index header, the counts, the log's length and the log's header stand first, in their
order and with their refusals. At a count above 0 the step then takes one of two paths.

1. **A short log is judged whole ahead of any write.** The step reads the header and each piece once into one buffer,
   whose memory it reserves whole and fills piece by piece, each part ahead of its read. For each frame it adds the
   first 8 bytes and the page to the running sum, and it notes where the break is. The buffer stays as read. Behind the
   last piece it compares the running sum with the index header's two words.
   - **Where they are equal** it sets, in the buffer, each frame's salts to the index header's and its stored sum to the
     running sum, from the break on: ahead of the break the frames hold those bytes already. It writes the buffer from
     offset 0, in writes of 1 MiB, which are 16 blocks; the last write ends at the admitted range's end. Then it syncs
     the log.
   - **Where they differ** it writes back, from the buffer as read and with no sync, the whole blocks that end at or
     ahead of the break's first byte, and answers the refusal. With no break it writes the whole blocks of the admitted
     range. Where no whole block ends there, as on each log under 65,536 bytes, it writes nothing. These writes start
     at offset 0 and take at most 1 MiB each. One that fails ends them, and the answer stays the refusal.

   It reads no byte of the log a second time.
2. **A long log takes the landed path.** The step writes the header back, reads each piece and writes it back right
   behind its read, with the bytes as read, and compares the running sum behind the last piece. Where the sums are
   equal it syncs the log; where they differ it answers the refusal behind those writes.

On a short log of n pieces the calls of a pass are the header's read, n reads and then one write for each 1 MiB of the
admitted range or part of it. On a long log they are the header's read and write and then each piece's read and its
write in turn. A failed read answers the landed error for the log's I/O, and so does a failed write, but for one behind
a refusal. A buffer whose memory cannot be had answers that error too, with code 0, ahead of the first read of a frame
and of every write.

**The property of a refusal.** Each byte that a refusal by the comparison writes on a short log equals the byte that the
one read took at that offset. The landed step writes every piece back as read ahead of the same refusal, so a refusal
here writes no byte that the landed step does not write there. Behind a failed read, a failed reservation or a refusal
at the header a short log has no byte written.

In the record store `write_prefix` chooses the path, `lay_prefix` is the first and `rewrite_prefix`, unchanged, is the
second. `compare` turns every answer but a pass into the refusal, with no sync. In the blob store `write_prefix`
chooses the path and holds the second, and `lay_prefix` is the first. `write_prefix` refuses ahead of any call where
the salts it was given differ from the header's or the header is not whole, which `compare` has judged ahead of the
call. `lay_prefix` of the blob store judges nothing of the header it is given: `write_prefix`, its one caller, does so
ahead of the call, and in both stores `write_prefix` alone holds `lay_prefix` to a short log. In the spool `compare`
holds both paths.

## The bound

8 MiB stands above the logs that the stores' own passes leave. The record store and the spool run a pass from 1,000
frames on, which at the engine's page of 4,096 bytes end at 4,120,032 bytes, and the blob store from 1,024,000 bytes
of pages on. A log grows past that where a reader or a refused pass holds the copy back, or where one commit is large.
A first use of a short log then holds the admitted range once in memory, at most 8 MiB, and frees it when its writes
end. The record store and the spool run the step in their open, and the blob store at the first put or get of each
compartment, one at a time under its handle's lock. The service's start opens the record store and then the spool on
one thread, so one such buffer stands at a time there. First uses that run at once on separate handles hold one buffer
each: one handle of each of the three stores holds at most 24 MiB together, and each further handle adds up to 8 MiB.
These figures count the step's own buffers and not the process's resident memory, which has no reading on this form.
No page size of the engine gives a range that ends at 8 MiB itself, since no frame length of 536 to 65,560 bytes
divides 8,388,576; the cases at the bound use frames of 4,256 bytes, 1,971 of which end there.

## The kernel's part

The step gives the alignment of its writes, and the kernel decides what a write marks. By the source of upstream
Linux, XFS from 6.6 on tracks dirty bytes by file system block, and its write-back skips the clean blocks of a dirty
folio, so the condition that `BLOCK` states holds there. From 5.18 to 6.5 XFS can hold a folio larger than a block in
the cache, and it writes such a folio back whole once a part of it is dirty, unless a backport adds that tracking. A
write that ends inside such a folio can then send the bytes behind its end to the device as the cache holds them.
Between two writes of a short log that takes a folio of more than 1 MiB, since the page cache aligns a folio to its
own length and those writes end at multiples of 1 MiB; at the admitted range's end a smaller folio does it. The same
condition reaches the refusal of a short log, whose last write ends at a multiple of a block. Where the kernel's dirty
unit is larger than a block, a unit across that write's end holds the breaking frame too, and the write-back can then
carry that frame to the device as the cache holds it. No run was made on such a kernel. The landed entries read the
source of Linux 6.18, where the condition holds, and nothing in the service refuses an older kernel.

## A sound log keeps every byte

The engine writes each admitted frame with the header's salts and the running sum, so on a log with no fault the
laid bytes equal the bytes read. The step writes them all the same: the write marks the pages for the sync, which
then covers pages that an earlier refused sync left clean.

## Why

Two states of a log ask opposite things of this step, and the landed step answers one of them.

**The cache holds a wrong byte over a sound device.** The landed step writes the header ahead of its first read of a
frame, and each piece ahead of the comparison that would refuse it. A write of part of a block marks the whole block,
so behind the refusal a byte that the page cache alone holds changed can reach the device, and the next start then
admits less of the log. The form of #469 judged each frame ahead of its piece's write and did not land: behind its
refusal such a byte reaches the device inside a block that an earlier write of the step marked.

**The device holds stale bytes under a sound cache.** An earlier refused sync left the log's pages clean and off the
device. The landed step reads each piece from the cache and marks it dirty right behind that read, so the kernel
cannot drop it ahead of the sync. An earlier form of this ticket judged every frame in a first pass and read each
piece again in a second. It left a piece's pages clean between the two reads, and where the kernel drops them there,
the second read answers the device's bytes, the step refuses, and a put that answered `Ok` is absent at a later start.

A short log that the step goes on to write now has its bytes in the step's own buffer from their one read to their
write, so no drop of the cache's pages behind that read reaches them. Nothing is written ahead of the judgement of the
last frame.

Where the step refuses, both states can stand in one log: a frame that the step cannot vouch for, and sound frames
ahead of it that an earlier refused sync left off the device. A step that writes nothing there leaves those sound pages
clean, and a drop of them can lose puts that answered `Ok`. The landed step had marked them. So the refusal writes
back the blocks that hold nothing but the header and frames that continue the chain, by the rule with which the
engine's recovery takes a frame, and leaves the block that holds the break unwritten.

An outside measurement read the first two states on 22 December 2026. Each column names what it was read on. The last
is of a scratch form that is no commit of this branch, holds the bytes as this one does on a pass and shares no line
with it:

| The rows | The default branch at `e50ddda5` | The form that read twice, at `053ed135` | The scratch form |
|---|---|---|---|
| one byte changed in the cache alone, in three stores, with no stop and with a stop ahead of each of 11 events, at pieces of 1 MiB and of 65,536 bytes: 864 rows | a put absent in 538 | in 0 | in 0 |
| stale bytes on the device, with the log's clean pages dropped behind the first read of a piece: 12 rows | in 0 | in 12 | in 0 |

In the second kind of row the form that read twice left 337 or 338 of 490 puts absent in the record store and 109 or
110 of 190 appends in the spool, and it cut a compartment's log at 1,956 or 1,958 of 6,104 frames; this entry has no
length of those logs. Where the drop comes ahead of its read of the piece the default branch refuses too, behind the
writes of the pieces ahead of that one.

**These rows are of forms ahead of this one. The rows on this change's head are owed and none stands at this commit**:
the two kinds above on both sides of the bound and beside the default branch, and a third kind, the state of a
refusal over sound frames that the device lacks. In that one the device's copy is stale in two pieces with puts that
answered `Ok` between the two places, the earlier piece is sound in the cache, and the later one is dropped ahead of the
step's read. It is owed on this head and on the default branch, once with the frames that the device lacks in the
partial block ahead of the break. Every row rests on a model in which a write marks its whole page and the write-back
writes marked pages whole, on a host of 4,096-byte pages.

## What the form gives up

- **Memory at a first use of a short log**: the admitted range once, at most 8 MiB, where the landed step held one
  piece of at most 1 MiB. By the code a first use over 1,000 admitted frames of a 4,096-byte page asks for a buffer of
  4,120,032 bytes where the landed step asked for 1,046,480, which is 3,073,552 bytes more. These are sizes of the
  step's buffer and not resident memory.
- **The bytes of a refused short log from the last block bound ahead of the break on.** The landed step wrote each
  piece back right behind its read, so behind a refusal every page it had read was dirty and the write-back could carry
  it to the device. This form writes back the whole blocks ahead of the break and no byte behind them:
  - the frames of the last partial block ahead of the break, under 65,536 bytes, are not written back;
  - behind a failed read, a failed reservation or a refusal at the header nothing is written back. At the header the
    landed step writes nothing either.

  Where an earlier refused sync left such frames clean and off the device and the kernel then drops them, a later start
  can miss puts that answered `Ok` in them, and puts under `Durability::NoSync` in the blob store. The landed step's
  write-back could have kept them. A retry while those pages are still cached can write and sync the admitted range, so
  the loss needs a further drop or a reboot ahead of that retry. As read from the code; no row.
- **16 bytes of each frame of a short log as the log held them.** The step writes a frame's salts and stored sum from
  its own computation, so a changed byte there is laid anew and the open passes.
- **One path.** A log's length decides which of the two states above it is safe against, for a short log where the step
  does not refuse, and the two paths hold two loops over the frames in each store.

The time of a first use has no reading on this form. It reads and writes the admitted range once, as the landed step
does. It also fills each piece's part of the buffer with zeros ahead of its read, and on a pass it sums the frames from
the break on a second time.

## The limits

- **Above the bound the landed step's loss stays**: over a long log a byte that the page cache alone holds changed can
  reach the device behind the refusal, and puts that answered `Ok` are then absent at the next start.
- **The kernel's condition of the block rule**, as "The kernel's part" states. No row: the outside model marks pages of
  4,096 bytes.
- **A failed allocation** of a short log's buffer fails the first use at the log's I/O step with code 0, with nothing
  written. In the record store and the spool the open fails, and the next open tries it again. In the blob store it
  quarantines the handle as a failed read of the log does: where it is the handle's first fault, each later put of one
  or more payloads, in every compartment, and each `get` of a compartment whose first use has not passed answer that
  quarantine, and a `get` of a used compartment still answers. A new handle tries the first use again, and memory may
  still be short. On a kernel that overcommits memory the reservation can pass and the process can be killed where it
  fills the buffer, still ahead of the first write.
- **The write-back behind a refusal is no promise.** The step marks those blocks and does not sync them, as the landed
  step did not. A stop or a power loss ahead of the kernel's write-back leaves the device as it was.
- **Memory pressure from the buffer itself.** The step fills the buffer piece by piece, so ahead of its last read it
  holds up to 8 MiB. Under a memory limit that this reaches, the kernel can drop the log's clean pages of the pieces it
  has yet to read; where an earlier refused sync left them off the device, the step then reads the device's bytes and
  refuses. The landed step held at most 1 MiB. As read from the code: no measurement ran a first use under a memory
  bound that cannot hold the buffer beside the cached log.
- A drop of the log's clean pages ahead of the step's read of them, over a device that lacks them: the step reads the
  device's bytes and refuses. As landed are the answer and the bytes written up to the last block bound ahead of the
  break. From that bound on nothing is written, as "What the form gives up" states.
- A wrong read that leaves the running sum equal passes: the engine's checksum is the one judge of a frame's first
  8 bytes and page. As read; no row.
- The engine's own wrong read at a start stays the stated limit of entry 455, in its point on a wrong read by the
  engine's recovery.
- A stop inside the writes of a pass over a short log, up to the sync, can lose puts where the device held other bytes
  at bytes 8 to 23 of a frame behind a prefix, or zeros there in a batch's spilled frames. A row of the outside
  measurement counts those stops, owed on this head. A write that fails behind a part of its bytes leaves the last block
  that it reached laid in part, as a failed write of the landed step did; no row.
- Behind an index header of an older count that is whole in both copies, the step judges the frames up to that count
  and none behind it, as landed.
- The tail of the last block behind the admitted range holds what the cache holds there. A changed byte there left 0
  of 505 puts absent in an outside measurement of the record store, one run a row, over a log of 1,001 frames with 8
  admitted and byte 12 of the ninth changed in the cache alone, on four builds made ahead of this branch: the default
  branch, the form of #469, another outside form and an outside build of the form that read twice. No single changed
  byte makes such a frame chain.

No measurement ran the service's own start over a byte changed in the cache or a real kernel's write-back.

## What a caller and an operator see

A first use beside a sound log answers as it did and leaves the same bytes. Beside a short log whose frames differ
from what the engine admitted it is refused as it was. The step then writes no byte other than the byte it read there,
and the log's modification time moves where a whole block stands ahead of the break. Pages from that block's bound on
that an earlier refused sync left clean and off the device stay so behind the refusal, and a reboot drops them. Beside
a short log whose admitted frames hold other bytes at bytes 8 to 23 alone it still passes, and the log then holds the
engine's own bytes there. Beside a long log nothing changes. No public item, port, error value, step text or statement
changes, and the operator's acts at a refusal stay those of entry 455.

## The cases

Four new cases stand in the record store and four in the blob store, over a file of the case's own that serves
each read in two halves and answers other bytes at a second read:

- `a_log_below_8_mib_is_read_once_and_judged_ahead_of_writes_of_whole_blocks_with_salts_and_sums_laid`: the calls of
  one pass, the bytes written, and a changed page, header, salt or checksum refused. Its frames hold other bytes at 8 to
  23, so the break is the first frame and no refusal there has a whole block to write;
- `a_failed_call_over_a_log_below_8_mib_ends_the_step_with_its_error_behind_the_calls_ahead_of_it`: each read and each
  write fails in turn, and so does a buffer that no memory holds;
- `a_log_that_ends_at_8_mib_is_judged_whole_and_one_of_a_frame_more_is_written_piece_by_piece`;
- `a_log_above_8_mib_is_read_and_written_back_piece_by_piece_and_a_changed_page_is_refused_behind_it`: a log of the
  store's own writes, its calls, the refusal behind them, and a first use that passes.

Each of the three stores holds two cases of a refusal over a short log, over such a file or, in the spool, over a made
file whose calls the crate's test build records:

- `a_refused_log_below_8_mib_is_written_back_as_read_in_whole_blocks_that_end_ahead_of_the_broken_frame`: the break in
  the middle of a log of 38 blocks, by each kind of byte that breaks a chain and with a changed page in a later frame; a
  break in the first block; one that starts at a block's bound; no break; and a log under one block. Each written byte
  equals the byte read. In the spool the case also counts no sync;
- `a_failed_write_behind_a_refusal_ends_the_writes_and_the_answer_stays_the_refusal`: the first and the second write
  fail, and in the record store and the blob store the retry of a write that took a part.

The file of the record store's and the blob store's cases has no sync to try. That none is tried there behind such a
write-back stands in the record store's landed case of a drop behind the first piece, through an open, and in the blob
store's `a_refused_comparison_that_writes_blocks_back_tries_no_sync_and_leaves_the_logs_bytes`, over a real file.

Two more in the record store:

- `a_torn_header_or_other_salts_above_8_mib_are_refused_behind_the_headers_read_alone`;
- `a_write_below_8_mib_that_takes_a_part_goes_on_from_there_and_a_failed_retry_ends_the_step`.

The spool holds what the first four hold through its opens:
`a_first_open_refuses_a_changed_page_byte_of_a_later_piece_and_writes_back_the_blocks_ahead_of_it`,
`a_first_open_reads_each_piece_of_a_log_below_8_mib_once_and_writes_what_it_read`,
`a_first_open_lays_each_frames_salts_and_stored_checksum_over_changed_ones`,
`a_first_open_writes_a_log_of_two_whole_pieces_to_its_end`,
`a_first_open_beside_a_log_above_8_mib_reads_and_writes_each_piece_in_turn_and_refuses_a_changed_page` and the case at
the bound under the name above. In a test binary of its own, `tests/reservation.rs`,
`a_first_open_that_cannot_reserve_the_logs_bytes_fails_at_the_logs_step_and_writes_nothing` fails the spool's
reservation through an open: its global allocator refuses one armed size and holds the crate's one `unsafe` code. The
blob store also holds
`the_comparison_lays_each_frames_salts_and_stored_checksum_over_changed_ones`.

Ten landed cases change an expectation, and the pull request's description names each with its old and its new value.
Four of them take a new name, since the form makes the old one false: the record store's
`a_drop_behind_the_step_s_first_piece_is_refused_with_the_pieces_written_back_as_read` ends in
`is_refused_with_the_blocks_ahead_of_the_break_written_back_as_read`; the spool's
`a_failed_write_of_a_piece_of_frames_refuses_the_open_at_the_logs_step_with_the_systems_code` is
`a_failed_write_of_a_block_of_judged_frames_refuses_the_open_at_the_logs_step_with_the_systems_code`, and its
`a_first_open_passes_a_long_log_and_writes_each_piece_of_whole_frames_back_once` is
`a_first_open_passes_a_log_of_four_pieces_and_reads_each_piece_and_writes_each_byte_once`; and the blob store's
`beside_a_log_just_past_two_pieces_the_second_write_takes_four_write_calls` ends in `three_write_calls`. The
record store's `the_second_write_puts_back_no_piece_longer_than_1_mib` and
`a_failed_read_or_write_of_the_log_ends_the_rewrite_with_the_system_s_error` call `rewrite_prefix` and so hold the
second path.

The blob store's `at_the_bound_a_pass_beside_a_reader_waits_the_busy_timeout_out` holds its peer's lock by a channel in
the place of a sleep of 100 ms, which a stall of the test's thread could outlast. With the lock held for up to
2,500 ms, a wait that the handle puts back at any length from 25 ms up to that bound passes this case; no wait, one
of 5,000 ms and one with no end do not.

A changed byte that the page cache alone holds, a page that the kernel drops and a refused sync stand outside the
repository's cases. The rows of the outside measurement alone can observe them, and they are owed on this head.

## The landed sentences

Over a long log each sentence below holds as its entry has it, but for the points on entry 455's lines 13 to 24 and 41
to 42, which hold at each length. What stands under "Now" is of a short log, and it is one rule: the step reads the
header and each piece once into one buffer and judges the whole admitted range. On a pass it then writes that buffer
from offset 0, with each frame's salts and stored sum laid. On a refusal it writes back as read the whole blocks ahead
of the break. Each sentence is quoted whole from its entry, with its lines.

### Of entry 293

- Lines 37 to 38: "It reads those bytes through the descriptor in pieces of at most 1 MiB (`PIECE`), writes each piece
  back at its own offset, and syncs the log through the function that takes the step's other syncs." Now: it reads
  them in such pieces, writes none of them until the last is judged, writes from offset 0 in writes of 1 MiB, and then
  syncs the log as that sentence says.
- Lines 165 to 166: "The bytes it writes are the bytes it read, under the engine's write lock." Now: on a sound log
  they are. In a frame whose bytes 8 to 23 differ from the engine's, the step writes the index's salts and its own
  running sum there.

### Of entry 294

- Lines 30 to 32: "it reads the log's header of 32 bytes and that many frames, 24 bytes and one page each, through its
  descriptor in pieces of at most 1 MiB and writes each piece back at its own offset, up to the log's length that the
  descriptor reads under the lock;" Now, beside what entry 348 changed there: it reads them so, and writes from offset
  0 in writes of 1 MiB behind the last read.
- Lines 308 to 309: "The piece of 1 MiB bounds the buffer; the bytes written and the time the lock is held grow with the
  log." Now: the admitted range bounds the buffer, at most 8 MiB; the rest holds.

### Of entry 295 of the spool

- Lines 19 to 20: "It reads those bytes through its descriptor in pieces of at most 1 MiB and writes each piece back at
  its own offset, then syncs the log through the function that takes the open's other syncs." Now: as the point of lines
  37 to 38 of entry 293.
- Lines 112 to 113: "The bytes it writes are the bytes it read, under the engine's write lock." Now: as the point of
  lines 165 to 166 of entry 293.
- Lines 123 to 126: "In the crate's test build `rewrite` reads and writes through a trait that records each completed
  positioned call: from the reading to the log's first sync the record holds `BEGIN` and then each piece of the header
  and the counted frames, at most 1 MiB, read and written back at its own offset, and nothing of the zeros past them,
  and at that sync the log holds the bytes it held ahead of the open." Now: behind `BEGIN` the record holds the
  header's read, one read of each piece and then the writes from offset 0; the rest holds.

### Of entry 347

- Lines 22 to 23: "`rewrite`, the function of the second write, does these things in this order beside a log that holds
  bytes, for `open` and for `from_connection` alike, and `compare`, `index_header` and `rewrite_prefix` hold its
  comparison:" Now: `write_prefix` and `lay_prefix` hold it in the place of `rewrite_prefix`.
- Lines 38 to 39: "Where they are equal it writes the header back and starts the running checksum over the header's
  first 24 bytes; where they differ it refuses and writes nothing." Now: where they are equal and the header is
  whole it starts the running checksum over the header's first 24 bytes and writes nothing yet; the header goes out
  at the head of the first write. Where they differ or the header is not whole it refuses and writes nothing.
- Lines 40 to 42: "Each frame of a piece enters the running checksum, and then the piece is written back at its own
  offset from the buffer that was summed." Now: each frame of a piece enters the running checksum, and no piece is
  written until the last frame has entered it. The writes are of the buffer that was summed, on a pass with the salts
  and stored sums laid.
- Line 42: "No second read of a piece stands between its sum and its write." This holds at both lengths. The short
  path retains the piece in its buffer while it reads the remaining frames.
- Lines 43 to 44: "Behind the last piece it compares the running checksum with the index header's. Where they are
  equal it syncs the log through the step's sync function; where they differ it refuses." Now: where they are equal it
  writes the buffer and then syncs the log; where they differ it writes back the whole blocks ahead of the break as read
  and refuses.
- Lines 199 to 201: "A refused call's step has copied no frame: the store file keeps the bytes it held at the step,
  no checkpoint ran in the step, and the log's file holds what the step read. The pieces that the step wrote back
  hold the bytes it read, with no sync behind them." Now: a refused call has written back, as read and with no sync,
  the whole blocks ahead of the break, and no byte from their end on; the rest holds.
- Lines 305 to 307: "A frame of an earlier generation of the log with the admitted frame's page number, commit mark
  and page passes the comparison with other bytes there; a later recovery would end its prefix ahead of that frame."
  Now: such a frame passes the comparison, and the step lays the admitted salts and stored sum over those bytes, so
  behind the step's sync a later recovery reads past it.
- Lines 452 to 457: "`a_drop_behind_the_step_s_first_piece_is_refused_with_the_pieces_written_back_as_read`: a log of
  955 frames in 3,934,632 bytes, four pieces, whose device's copy equals the log through an offset behind the first
  piece and lacks the last commit. The call is refused, the pieces written back hold the bytes read, the log's
  modification time has moved, the step's thread wrote 3,934,632 bytes between the stop and the call's return, the
  whole admitted range, and a later `open` reads record 1 and the large records 2 to 5 whole and no record 6." Now:
  the case has a new name, and the step's thread wrote 3,145,728 bytes, the 48 whole blocks ahead of offset 3,147,712,
  where the copy stops holding the log. The log's modification time has moved, as there; the log, the refusal and what
  the later `open` reads hold.
- Lines 549 to 552: "`a_failed_read_or_write_of_the_log_ends_the_rewrite_with_the_system_s_error` calls `rewrite_prefix` over a file of
  the case's own that fails one read or one write with the code 5: the header's read, the header's write, the
  second piece's read and the second piece's write each answer that error, the first two with 0 bytes written and
  the last two with 1,046,512; with no failure the call answers the sum and writes the whole range." This case still
  calls `rewrite_prefix` directly. On the short path a failed read of the second piece returns before any write.
- Lines 563 to 567: "A piece written back from a second read of it through the step's descriptor, behind its sum,
  turns `the_second_write_puts_back_no_piece_longer_than_1_mib` red at `next read offset` (left 32, right 1,046,512):
  that case's file checks the offset of each read. A change of the log's bytes between two reads of one piece inside
  the step has no case, since the crate gives a case no call between them; the diff shows each piece written from the
  buffer that was summed." Now: that case holds the long log's path. For a short log a case's file answers other
  bytes at a second read, and the case pins the calls and the bytes written.
- Lines 576 to 577: "Each `open` and `from_connection` beside a log that holds admitted frames runs the engine's checksum over the bytes it
  reads to write back." Both paths compute the checksum. On a passing short log the step computes it again from the
  first frame with different stored salts or checksum, using the bytes already in memory.
- Lines 580 to 583: "A refused call that passes the index, length and salts checks does the passing call's read,
  checksum and write-back of the admitted range under the write lock, with no sync and no pass, so its cost stays
  under a passing call's; a refusal ahead of the salts check writes nothing, and a retry over an unchanged log and
  index does the same work over the same pages." Now: such a call does the read and the checksum and writes the whole
  blocks ahead of the break alone, and a retry does the same work.

### Of entry 348

- Lines 40 to 42: "else it reads the log's header of 32 bytes through the block's descriptor and compares its salts
  with the index header's, and where they are equal it writes the header back and starts the running checksum over
  the header's first 24 bytes;" Now: where they are equal and the header is whole it starts the running checksum and
  writes nothing yet.
- Lines 43 to 45: "it reads the frames in pieces of whole frames, of at most 1 MiB and of at least one frame; each
  frame of a piece enters the running checksum, and then the piece is written back at its own offset from the buffer
  that was summed;" Now: it reads and sums the pieces so and writes none of them until the last frame is summed; then
  it writes the buffer from offset 0.
- Lines 185 to 188, in the clause on a block that runs again: "that block would read and write back the admitted log
  under the write lock each time, and one that then passed would give the close setting back on a handle whose puts
  stay refused." Now: such a block, which the store does not have, would read the log and write back the blocks ahead
  of the break each time it was refused. The second reason stands.
- Lines 208 to 210: "A refused call has copied no frame: the compartment's file keeps its bytes, no checkpoint ran,
  the pieces that the step wrote back hold the bytes it read with no sync behind them, and the handle's close leaves
  both files as they are." Now: a refused call has written back, as read and with no sync, the whole blocks ahead of the
  break, and no byte from their end on; the rest holds.
- Lines 271 to 276: "The step writes each frame's bytes 8 to 23 back as it read them, so a frame whose salts or
  stored checksum are not the ones the engine's recovery computes for it, a frame of an earlier generation among
  them, passes the comparison. Behind a stop inside the pass that leaves the log to a recovery that rebuilds the
  index from it, that recovery admits the frames ahead of such a frame alone (`67919` to `67921`, `67944` to
  `67948`), and a later frame's page stands only where the pass copied it into the file ahead of the stop; a pass
  that ends with the log truncated leaves no log to recover." Now: the step lays those bytes from the index's salts
  and its own running sum. Such a frame still passes, and behind the step's sync a recovery admits it. A stop inside
  the step's writes, ahead of that sync, can leave it on the device as it was.
- Lines 309 to 311: "A first `get` beside N admitted frames reads and writes back 32 + N x (page size + 24)
  bytes under the write lock, syncs the log, runs the truncating pass and syncs it again; the service's start
  pays it at its first read of a compartment." The byte count and syncs still describe a successful first use.
  A short log whose final checksum differs is read in full; only the whole blocks before the break are written,
  and the refusal performs no sync or checkpoint. If every frame chains, the refusal writes every whole block instead.

### Of entry 349

- Lines 21 to 22: "Where they are equal it writes the header back and starts the engine's running checksum over the
  header's first 24 bytes." Now: where they are equal and the header is whole it starts that checksum and writes
  nothing yet.
- Lines 23 to 25: "Each frame of a piece enters the checksum, over its header's first 8 bytes and its page, and then
  the piece is written back at its own offset from the buffer that was summed, with no second read of it." Now: no
  piece is written until the last frame has entered the checksum, and the writes are of the buffer that was summed;
  no second read of a piece stands.
- Lines 26 to 27: "Behind the last piece it compares the checksum with the index header's. Where they are equal it
  syncs the log through the function that takes the open's other syncs." Now: where they are equal it writes the
  buffer from offset 0 and then syncs the log so.
- Lines 189 to 190: "A refused open has copied no frame: the spool's file keeps its bytes, no checkpoint ran, and the
  log's file holds what the step read. The pieces that the step wrote back hold the bytes it read, with no sync
  behind them." Now: a refused open has written back, as read and with no sync, the whole blocks ahead of the break, and
  no byte from their end on; the rest holds.
- Lines 235 to 245, in the clause on the log's calls, lines 237 to 238: "its control (passed, the record of the log's
  calls the header's read and write and then one read and one write of each piece of whole frames)". Now: that record
  is the header's read, one read of each of the four pieces, and then four writes, at 0, 1,048,576, 2,097,152 and
  3,145,728.
- Lines 265 to 268: "One case fails the read of the second piece of a log of four pieces and one its write: each open
  answers `Failed` at "sync the spool's log" with that code, with `BEGIN` and `ROLLBACK` alone, the directory's sync
  alone and the positioned calls made ahead of the failed one; the two files keep their bytes and the next open runs
  the step whole." Now: the second case fails the second write, at offset 1,048,576, and the calls ahead of the failed
  one are two for the read and six for the write.
- Lines 270 to 272: "Seventeen landed cases move by the four sentences of this rule: the count from the index header
  under the lock, nothing of the log at a count of 0, a cut log refused at the comparison's step text, and the write
  by the header and then pieces of whole frames." Now: the fourth sentence is the write from offset 0 behind the
  judgement of every frame.
- Lines 334 to 338: "The step then syncs such a frame as it stands. From the checkpoint's first write to `spool.db` to
  the emptied log's sync, a stop of the process, a failed write of `spool.db` or a power loss behind the truncation
  leaves that log in place, and a later recovery stops at that frame; where the checkpoint had written pages of
  frames behind it, the file can then hold pages that the next checkpoint does not bring back to one state." Now: the
  step lays that frame's salts and stored sum and syncs them, so behind that sync a later recovery reads past the
  frame. A stop inside the step's writes, ahead of the sync, can leave the frame on the device as it was.

### Of entry 455

- Lines 13 to 15: "The first-use step is `compare` and `rewrite_prefix` of `crates/tod-store-sqlite/src/lib.rs`,
  `compare` of `crates/tod-intake-spool/src/lib.rs` and `compare` of `crates/tod-blob-fs/src/write.rs`, each under its
  `rewrite`'s `BEGIN IMMEDIATE`." Now, at each length: `write_prefix` and `lay_prefix` of the record store and of the
  blob store belong to the step too, as "The rule" lists.
- Lines 17 to 19: "One private function of each crate, `whole_header`, says whether a header is whole, by the crate's own
  `checksum`, and the step calls it at two places." Now, at each length: that holds in the spool. The record store has
  three such places, at a count of 0, in `rewrite_prefix` and in `lay_prefix`, and a call reaches one of them. The blob
  store has three, two in `compare` and one in `write_prefix`, on the header that `compare` read and judged.
- Lines 22 to 24: "In the record store that place is `rewrite_prefix`, which answers `Ok(None)` as it does for other
  salts, and `compare` turns that into the refusal; in the spool and the blob store it is `compare`." Now: beside a short
  log it is `lay_prefix` in the record store, which answers `Ok(false)`. At each length `write_prefix` hands the answer
  to `compare`, and in the blob store `write_prefix` judges the header again behind `compare`.
- Lines 37 to 38: "Every other check, refusal, write and sync of the step stands, in its order." Now: the checks
  ahead of the frames and the sync stand in their order; the header has no write of its own, and each write follows the
  judgement of every frame.
- Lines 41 to 42: "Counted from the code, the cost is a checksum of 24 bytes and, at a count of 0, a read of the log's
  length and, of a log of 32 bytes or more, a read of its 32 bytes." Now, at each length: at a count above 0 the blob
  store computes that checksum twice.
- Line 39: "The refusal by the frames' running checksum stays behind the frames' writes." Now: the checksum is compared
  ahead of the step's first write, and a refusal by it answers behind the write-back of the whole blocks ahead of the
  break.
- Line 140, in its point: "the pages of the log beyond its header under a wrong read: the volume's own block check; no
  row." Now: a wrong read of a page by the step is refused with the whole blocks ahead of that page's frame written
  back as read and no byte from their end on, unless it leaves the running sum equal. The engine's own wrong read stays
  the limit of that entry's later point.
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
  are equal it writes the buffer and then syncs the log; the step writes the header once, at the head of the first
  write, with the first frames.
