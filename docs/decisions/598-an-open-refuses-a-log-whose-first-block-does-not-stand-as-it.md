# An open refuses a log whose first block does not stand as it was written
Area: SQLite record store

An open of the record store, an open of the spool and a compartment's first use refuse a log whose header is not the
engine's, or is older than a frame behind it. The log and the store's file keep their bytes. This entry widens the
first-use step of `455-the-first-use-step-requires-a-whole-log-header-at-each-count.md` for the three stores, and it
stands under the record store's area as that entry does. It ends two sentences of
`577-an-open-of-the-record-store-refuses-a-log-with-later-commits.md`, widens several of
`588-a-compartment-s-first-use-refuses-a-log-with-a-later-put-beh.md` and changes others, and it changes one sentence or
two of each of entries 295, 311, 348 and 349. Each is quoted whole under "The landed sentences". Where another line of
these entries says otherwise of the first-use step than "The rule", "The rule" holds. Issue 598 holds the rule as a defect
of the first milestone under package 1, "Records and store" (#19).

The code is `not_as_written` with `past_zeros`, two private functions that each adapter holds as copies, since an adapter
depends on no adapter: in `crates/tod-store-sqlite/src/lib.rs`, called by `inspect`; in
`crates/tod-intake-spool/src/lib.rs` and in `crates/tod-blob-fs/src/write.rs`, called by `compare`.

## The rule

The count is the admitted frame count of the engine's index header. A frame is 24 bytes and a page of the main file's
size. It is numbered where its bytes 0 to 3 are above 0, and whole where its last byte lies inside the file. The first
salt is a frame's bytes 8 to 11 and the log header's bytes 16 to 19, big-endian. A filling is the log from one write of
its header to the next, and the log starts anew at each.

1. The test stands under the step's `BEGIN IMMEDIATE`, behind the landed checks of the index header, of the copied count,
   of the log's length and of a whole log header, and ahead of the step's first write of the log. Above a count of 0 it
   also stands behind the comparison of the two salts. In the record store it takes the place of #577's `numbered` and
   stands ahead of the walk of `later_commit`. In the blob store it stands ahead of entry 588's walk of that name, at each
   count.
2. The test reads bytes 0 to 11 of each whole frame from the count to the file's end, one positioned read a frame, and
   refuses at the first numbered frame for which one of two holds:
   - (a) the count is 0 and the engine ignores the header, for a first word that is neither `0x377f0682` nor
     `0x377f0683` or for a page size that is no power of two from 512 to 65,536;
   - (b) at each count, the frame's first salt is not 0, and that salt less the header's, wrapping at 32 bits, is 1 to
     65,536.
3. Behind 256 frames in a row whose first 12 bytes are all zero, the test reads on in pieces of 1 MiB up to the first byte
   above 0 or the end of the last whole frame. An unreadable partial frame cannot fail this read. The test resumes its
   12-byte reads at the frame that holds the first nonzero byte. A frame whose first
   12 bytes are zero is not numbered, so the pieces change no answer.
4. A log shorter than 32 bytes at a count of 0 passes, as landed. A failed read of the 12 bytes or of a piece answers as
   the step's failed read of the log does. In the record store `not_as_written` gives that answer itself, and a case of
   the spool fails such a read through an open. In the blob store one case fails the reads of 12 bytes alone through
   `compare`, and one fails the walk's longer reads alone.

Part (a) is #577's refusal as that ticket built it, its page size among it. The record store then answers it with the
text below, in the place of "compare the log with the engine's index".

## The refusals

Each has one text and names no path, no credential and no engine message:

> `the first block of <the log> does not stand as it was written; copy the data directory aside with the service stopped and run no word on this root`

`<the log>` is `the store's log` in the record store, `the spool's log` in the spool and `this compartment's log` in the
blob store. The record store and the spool answer with the unit variant `OpenError::FirstBlockNotAsWritten` of each
crate. The blob store answers through the port: `Unavailable` with the text as its detail, and the handle is quarantined
under the step text `find the log's first block as it was written`, the fourth of the five that `FIRST_USE` lists.
`settle` of the record store keeps its cleanup of an empty log away from the new variant, as from #577's.

The step has then written and synced nothing and runs no pass. On a stopped root each word named here ends at status 1 and
prints `tod <word>: the stores did not open: ` and then, by the log, at a count of 0:

- the record store's log: `stores: <data directory>: the record store's adapter refused the store: ` and the text at
  `tod status` and `tod replace-spool`, and the same without `stores: <data directory>: ` at `tod pause`, `tod resume`
  and `tod cancel`;
- the spool's log: `spool: <data directory>/spool: ` and the text at `tod status` and `tod replace-spool`. Where the
  stored cursor of `intake` or of `triage` stands past the last position that the spool holds as found, the landed early
  check of `588-the-cursor-is-judged-against-the-spool-s-last-position-ahead.md` answers first at these two and at a
  start, with `the stored cursor <n> stands past the last position <m>` in the text's place, and keeps every byte;
- the log of a registered source's compartment: `stores: <data directory>/blobs: the blob of no bytes does not read back:
  unavailable: ` and the text at the same two, which read that blob.

A start's refusal holds the reason `stores`, `spool` and `stores`. `tod pause`, `tod resume` and `tod cancel` open no spool
and no registered source's compartment, so over a refused log of these two they answer as landed.

The store's own scope has a compartment too, and a `tod pause` of a store that is not paused puts its alert's text there
ahead of its commit. Over a refused log of that compartment it ends at status 1 with `tod pause: a store is unavailable:
unavailable: ` and the text, and the store stays unpaused. On a store that is already paused `tod pause` puts nothing and
answers as landed. So do `tod status`, `tod resume`, `tod cancel` and a start, which use no blob of that compartment. No
line of `crates/tod/src` changed.

Above a count of 0 two landed answers can come first, each with the bytes kept. One is the engine's own read of the file,
where the admitted commit counts fewer pages than the file's first page: the record store answers `the store file is
damaged or is no database`, and a compartment `Damaged`. The other is the step that a start and each word run on the
records' files ahead of the open: issue 598 read its landed line of `rows` there. Over a laid log whose commits each
update one page, neither answered, and each word and a start gave the text above.

## What answers as landed

- The earlier header over the whole earlier filling, which a kill ahead of the new header's write leaves.
- A header of the present filling with no frame behind it, with frames of its own, or ahead of an earlier filling's
  frames.
- An absent log, a log of 0 bytes and a log shorter than its header.
- A log header that is not whole, a cut log, and other salts in the header above a count of 0: the landed refusals.

## In the place of four rustdoc sentences

The run's comment check refused each wording of the sentences below that was tried, so by the lead's ruling the code
holds none of them, and they stand here:

> `OpenError::FirstBlockNotAsWritten`, in the record store and in the spool: beyond the admitted frames, `not_as_written`
> found a numbered frame whose nonzero first salt is 1 to 65,536 above the log header's, wrapping at 32 bits, or, at an
> admitted count of 0, a numbered frame under a header whose magic or page size the engine ignores.
>
> `IntakeSpool::open`: where `not_as_written` returns `Ok(true)`, the open returns `FirstBlockNotAsWritten` with the log
> unchanged.
>
> `compare` of the blob store: where `not_as_written` returns `Ok(true)`, it returns `NOT_AS_WRITTEN` as the port's detail
> and a fault at `FIRST_BLOCK`, with the log unchanged.

## Two choices inside the rule

**The test stands ahead of the record store's walk.** Issue 598 places it where #577 tested the magic, and names each
landed refusal as one that answers ahead of it. The two sentences meet in one state alone: an earlier filling's header
over the present filling, with enough marks of the earlier filling chained behind the live end. #577's walk refuses that
log, and so does the test. The test answers it, since its place is the one the ticket names; both refusals order the same
copy, and neither writes. In a compartment the test stands ahead of entry 588's walk by the lead's ruling at the join of
the two, so a log that fails both gets this entry's refusal.

**The page size is part of (a) in each store.** The ticket's words name the first word alone. #577 added the page size
in the review round behind which the ticket was written, since the engine's recovery leaves a log for either word, and the
lead gave the same check of the spool and of a compartment to this ticket. So one test and one answer stand for a header
that the engine ignores.

## Why

The engine takes its index's salts from the log's header and admits the frames that carry them. Behind a header of zeros
it reads no frame, and behind the header of an earlier filling no frame of the present one. The index then holds a count
of 0, the landed step found the header whole, and its pass emptied the log: the answered commits, appends and blobs that
the main file lacked were gone, the root was served, and no line said so. Where earlier frames stood whole behind their
own header, the engine admitted them and the pass copied their pages into a main file that was ahead of them. In the
record store entry 577 had closed two parts of this: a header that the engine ignores ahead of a numbered frame, and an
earlier header where enough marks of the earlier filling chain behind the live end.

A lost write of the log's first block leaves the second state on every log that has started anew, since the block then
holds what the earlier filling wrote there. The issue's search over logs of killed roots read 108 of 144 such copies
served with a loss at `tod status` 0, 36 refused, 32 of these by another store's line, and none whole. Its 448 rows of
earlier frames admitted under their header read 220 opened with earlier pages copied into the main file, 12 opened
unreadable and 216 refused, 44 of these behind such a copy.

**Why a sound log is not refused.** The engine adds one to the header's first salt each time the log starts anew behind
a checkpoint (`walRestartHdr`), so earlier fillings stand below the header. A connection whose checkpoint sequence is 0
draws both salts at random for a header that it writes at frame 0 (`walFrames`). Its recovery reads that sequence from
bytes 12 to 15 of the log's header, and each restart adds one to it. "The limits" holds the one draw in 65,536 that this
rule then refuses. The engine writes a filling's header and syncs the log ahead of that filling's first frame
(`walFrames`) at `synchronous` NORMAL and FULL, and no store runs lower. So neither a kill nor a power cut on a device
that keeps its syncs leaves a frame of a later filling behind an earlier header.

**Why a first salt of 0 passes part (b).** Inside a transaction that rewrites a page it had spilled, the engine writes
frames with zeros in bytes 8 to 23 (`walEncodeFrame`), and a sound log can hold them. A filling can also hold a first salt
of 0 of its own, behind the counter's wrap from `0xffffffff` or by a random draw. The first 12 bytes do not tell the two
apart, so the test passes both, and "The limits" names what the second one costs.

**Why the window ends at 65,536.** The first salt is a counter from a random start. A frame that is newer than its header
stands a small count above it; a frame of an unrelated filling stands anywhere. The window holds more fillings than a
lost block can span and leaves 65,535 of 65,536 unrelated salts outside.

**Why the walks do not cover it.** This test and the walks of #587 and #588 judge disjoint things: the walks judge frames
by their sums behind the count, and this test judges the header against the first 12 bytes of the frames behind the
count.

## The deployed builds

A deployed build empties such a log at its first word where the root stands at form level 2. At form level 3, which this
build and the one ahead of it write, it refuses the root by its form level and keeps every byte. Behind an emptied log it
serves the root without the log's commits, or with earlier pages copied, or refuses it by another line. Under "Refused
with no loss proved" below, it serves whole most roots of the first row and each root that a commit of its own left in
the state of the second. No stored number tells it otherwise: a raise is a commit, and a commit writes over the log that
the refusal keeps. So on a suspected root the copy of the data directory comes ahead of a word of any build.

## The cost

Behind the checks of rule 1, at each count, the step makes one positioned read of 12 bytes for each whole frame from the
count to the file's end, or reads pieces by rule 3, under the write lock, and in the blob store under the handle's one
lock too. The number of frames follows the file's length, and a log that started anew keeps its earlier filling there. A
log at a compartment's bound of 2^28 bytes takes 0.14 seconds in an optimised loop of these reads at 500,812 frames of 536
bytes, and 0.02 seconds at 65,154 frames of 4,120, both warm.

These are warm figures of a loop, and no time of a whole first use. At frames of 536 to 4,120 bytes nearly each page of
4,096 bytes holds a frame's first bytes, so where the page cache holds none of the tail the step reads about all of it from
the device. Read from the code, not timed: the cold cost of a first use, on this build and on the one ahead of it, is a row
of the device step of issue 598.

What stood ahead of this build differs by store. In the spool the landed step read the log's header and, above a count of
0, the admitted frames, and nothing behind the count. In a compartment the step of entry 588 already read each whole frame
behind the count, in pieces of at most 1 MiB, where the header holds the index's salts and, at a count of 0, the engine's
magic. In the record store the step of entry 577 already read each whole frame behind the count, in pieces of at most
1 MiB, where the header's salts are the index's, up to
the frame that refused. It also read the page number of each whole frame, up to the first one above 0, under a header that
the engine ignores at a count of 0. The test's reads stand ahead of both walks. No row of the pull request's
description times the record store.

A hole of the file reads as zeros, and a sparse log at the frame bound holds 268,402,654 frames. Read 12 bytes at a time in
an optimised loop, an eighth of such a hole took 9.3 to 9.7 seconds at frames of 536 and 1,048 bytes and 12.5 to 16.9 at
4,120, three runs each. By that rate a whole one takes about 75 to 135 seconds. So the lead ruled the pieces of rule 3
behind a run of zero frames. `ZERO_RUN` is a piece counted in pages of 4,096 bytes, 256 frames: the run then spans about
one piece at the page of the record store and of the spool. Its 256 reads took 0.07 to 0.13 milliseconds. A piece inside a
long hole takes about as long, 0.09 to 0.11, and the first piece of a run took 0.71 to 1.08, since it also fills the two
buffers of `past_zeros`; five runs at each of the three frame sizes.

What stays is a limit: a start over a log with such a hole takes the times below ahead of its refusal or its open. The
pieces read a hole at 9 to 12 GB a second, the page cache's rate on one thread.

Read 12 bytes at a time, a hole at the frame bound takes minutes. In the pieces of rule 3 it takes seconds to about two
minutes, by the frame's size. The figures and the runs behind them stand in the description of the pull request that
added this file. A frame that the engine wrote
holds a page number, so the test reaches a piece only over bytes that the engine did not write or that a volume lost. No
write of the service makes such a hole.

A skip by the file system's own map of holes (`lseek` with `SEEK_DATA`) would pass a hole without a read of it. It is not
built: the standard library has no safe call for it, the three adapters forbid `unsafe`, and issue 598 takes no new
dependency. In the record store and in a compartment `later_commit` reads the same range again where the salts are the
index's, so a skip in `past_zeros` alone would leave that open as slow as its walk. A written run of zeros costs by its
length in any form.

## The limits

The first counts are of the rig of issue 598, over logs laid outside the repository. The second are of this build, over
logs that a scratch case laid from each store's own commits: two starts anew, each behind first commits of three sizes
(1, 2 and 5 frames in the record store; 3 and 6 frames, and three acknowledgements of 9 frames together, in the spool; 2, 5
and 11 frames in a compartment). "With the test off" is the same build without this rule. A compartment's counts were read
ahead of the join with entry 588, whose walk can refuse more of these logs, but for the fourth row of the first table.

### Opened with a loss that no read of the first block tells

| The log | The rig | This build |
|---|---|---|
| the present filling stands inside the lost block, behind an earlier filling's header | a first commit of one frame in the record store, 8 of 12 rows; 0 of 24 in the spool; commits inside a compartment's first seven frames, 12 of 48 | a first commit of one frame in the record store: 3 of 6, the other 3 refused by the engine's own read of the file; 0 of 18 in the spool; a compartment's first commit of 2 or 5 frames: 7 of 12, 4 refused by the engine's own read and 1 by the test; 0 of 6 at 11 frames |
| an earlier header, with a part of the next filling behind it that holds no frame's first 12 bytes; the engine admits earlier frames and the pass copies them | 6 of 2,006 tails of a volume that does not keep the header's sync; 158 with the test off | record store 0 of 800, and 0 with the test off; spool 46 of 1,732 and 318; compartment 1 of 4,164 and 3 |
| a whole header that the engine takes and that is not the one written, ahead of a numbered frame at a count of 0, with a changed word at bytes 12 to 15 or a changed second salt under a fitting sum; laid over a log of one commit | not laid | the commit is gone in 12 of 12 in each store |
| the same header over the log of several commits | not laid | the spool opens 12 of 12 and empties the log, with the commits that the main file lacks gone in 6; the record store opens 6 of 12, with 3 such, and #577's walk refuses 6; a compartment, read behind the join, opens 18 of 18 with a changed second salt, and entry 588's walk refuses 18 of 18 with a changed word |
| a header of fresh salts under a fitting sum, with the frames outside its window (65,537 or 2^31 above it, or 1 below) | not laid | opens 18 of 18 in each store and empties the log, with the commits that the main file lacks gone in 9 |

- The third row is a class, and the log of one commit is its laid case. The frame's first salt equals such a header's, so
  this test reads nothing in it.
- An open beside a sparse log at the frame bound is slow by "The cost".
- Read, not laid: a header more than 65,536 fillings old.
- Read, not laid: a present filling whose own first salt is 0, one value of 2^32, behind an earlier filling's header. Part
  (b) passes its frames, and the pass then empties the log. Its commits are gone where the main file lacks them and no
  other check refuses. The counter's wrap alone loses nothing. A test of both salts, bytes 8 to 15, would tell such a
  frame from a frame of a rewritten page, whose two salts are both 0; the ticket orders the 0 and the 12 bytes.
- A frame whose bytes 0 to 3 are 0 is not numbered, and the test reads past it. So does #577's walk where one whole
  commit alone stands behind a commit frame of zeros: that log opens without both commits. Read, not laid here.

### Refused with no loss proved

An old frame can fall inside the window without a second random draw. For example, a long filling with first salt
65,537 leaves a numbered frame beyond the end of every later, shorter filling. After `2^32 - 65,536` restarts the
header's first salt is 1. The old frame is then 65,536 above the header in unsigned arithmetic. The test refuses it
just as it refuses a frame 65,536 fillings newer. This is a consequence of the 32-bit counter, not a measured run.

- After 2^32 less 65,536 shorter restarts of a log, a tail frame of an earlier, longer filling reads as newer than the
  header, and the next open refuses that tail: read from the engine's restart of the header (`walRestartHdr`), and no
  run made it. The specified refusal stands.

| The log | The rig | This build |
|---|---|---|
| an earlier header ahead of a part of the first commit in flight, on a volume that reported the header's sync done and lost it | 1,658 of 2,006 | the spool 1,426 of 1,732; a compartment 4,158 of 4,164; the record store 154 of 800 by this test and 453 by #577's walk, which refuses the same 607 with the test off |
| a header of fresh salts with the frames inside its window | 42 of 42 as made | 18 of 18 in each store |

- In the first row the frame proves no answered commit. It proves a header that is older than a frame behind it, and
  under such a header the landed step copied earlier pages into the store's file in the rows above. A rule that asks a
  commit mark of the frame opens 70 of the rig's 2,006 tails with such a copy, and this rule opens 6.
- The second row needs a header that a connection with a checkpoint sequence of 0 writes over older numbered frames, some
  of which stay behind the new count, and then a draw of one in 65,536 for each pair of that header and an older filling.
  These roads lead there on a sound device, and others can. Read, not run: `migrate` of an unpopulated older layout of the
  record store commits ahead of the emptying, and writes such a header over a first filling that was killed in its first
  commit; that filling's header holds the sequence 0. Read, not run: a second connection writes behind another
  connection's restart of the log whose transaction was undone or killed, with older frames left in the file. Read, not
  run: a batch of the blob store holds a row that passes the length probe and fails the insert as too big, behind a row
  that spilled; `write_failure` then leaves the handle usable. Laid: a record store opened beside an empty log, whose
  first transaction outgrew the engine's page cache, spilled its
  frames and was then refused for a conflict. The handle stays usable, and its next commit writes a header of fresh salts
  over those frames: 6 of 6, with 509 numbered frames of the first header behind. As the draws fell, each opened with its
  commit behind a kill. With the second first salt made to stand 40,000 below the first, each was refused, 6 of 6, with
  no commit lost. I found no such road through one handle of the spool, which closes the handle where a write fails
  behind a spill; read, not laid.
- A device that hands back zeros for the first block, cut inside the header's write of a start anew, leaves a header of
  zeros ahead of the earlier filling's frames on a store that lost no commit. The open refuses that root. Read, not laid;
  entry 577 names the state.

### Neither

- No laid tail of a kill or of a power cut on a device that keeps its syncs was refused: 0 of 2,576 on the rig, and 0 of
  1,624, 3,488 and 8,352 of this build in the record store, the spool and a compartment, each with every answered commit
  read back.
- The engine's own check of a stopped root passes on a log that it takes as empty, so the refusal at the open alone tells
  the state.
- A refusal leaves the refused store's index made anew. At `tod status`, at `tod replace-spool` and at a start it also
  leaves the logs of the stores that open ahead of the refused one emptied by their own opens, with nothing lost. The copy
  aside holds them so. This build refuses the log again at every later open or first use of its store.
- No part of this rule: a header whose salts or checksum alone are wrong; zeros over a frame in the middle; a block of
  another store's log; a repair; a stored mark; an operator's check of a stopped root.

## The landed sentences

Each sentence is quoted from its entry with its lines: those of entry 455 at commit `d87cf2b634ae`, those of the other
entries at commit `5576d44ad`. "The checks of rule 1" are a whole log header at each count and, above a count of 0, the
index's salts in it.

### Entry 455, widened

- Lines 17 to 19: "One private function of each crate, `whole_header`, says whether a header is whole, by the crate's own
  `checksum`, and the step calls it at two places." Now: the step of the spool and of the blob store calls it at one
  place, for each count. The record store calls it in `inspect` and again in `rewrite_prefix`.
- Lines 21 to 22: "At a count above 0, behind the salts' comparison and ahead of the step's first write of the log, the
  step refuses a header that is not whole." Now: in the spool and the blob store too, as entry 577 has it for the record
  store, that check stands ahead of the salts' comparison, with the same answer.
- Lines 25 to 28: "At a count of 0, inline in each `compare`, the step reads the log's length through its descriptor."
  "Of a longer log the step reads 32 bytes at offset 0 by one `read_exact_at`: a header that is not whole answers the
  refusal, and a whole header passes." "A failed read of the length or of the header, an early end among them, answers the
  system's error." Now: the length is read at each count, ahead of the two arms. A whole header passes where the test
  refuses nothing, and the test reads the first 12 bytes of each whole frame by a `read_exact_at` of its own, whose
  failure answers the same system's error. Where the length's read itself fails above a count of 0 beside a copied count
  above it, the spool and the blob store now answer that error in the place of the refusal by the copied count. The sentence between them, "A log of fewer than 32 bytes passes with no
  read.", stands.
- Lines 39 to 41: "The healthy start that entries 347 to 349 pin at a count of 0, an index under other salts beside a log
  that keeps its old header, still opens: that header is whole." It stands, for a second reason beside the first: no
  frame behind that header is newer than it.
- Lines 41 to 42: "Counted from the code, the cost is a checksum of 24 bytes and, at a count of 0, a read of the log's
  length and, of a log of 32 bytes or more, a read of its 32 bytes." Now: behind the checks of rule 1 the cost also holds,
  at each count, the reads of "The cost". Lines 42 to 43, "As entries 347 and 348 state, no measure of the workspace
  times the step.", stand.
- Lines 51 to 53: "Where the index header passes its checks and holds an `iVersion` of `3_007_000` and an `mxFrame` of 0,
  `compare` returns `Ok(())` for a log shorter than 32 bytes; for a log of at least 32 bytes, it reads the first 32 bytes
  and returns `MISMATCH` where `whole_header` rejects them." Now: behind a header that `whole_header` accepts, `compare`
  returns `OpenError::FirstBlockNotAsWritten` where `not_as_written` returns `Ok(true)`.
- Lines 87 to 88: "A first use beside a whole header, or beside a log of fewer than 32 bytes at a count of 0, answers as
  it did." Now: a first use beside a whole header is refused where the test refuses.
- Lines 105 to 107: "The operator judges the 32 bytes by the checksum of "The rule": bytes 24 to 31 hold, as two
  big-endian words, the engine's checksum of bytes 0 to 23 in the byte order that the low bit of byte 3 names." Now: 32
  zero bytes and an earlier filling's header pass that checksum too, so at this refusal a header that passes it is no
  ground to restore nothing. The act is the copy that the text orders.
- Lines 109 to 111: "Where a direct read shows a whole header and each start is still refused, a cached page may hold the
  changed header." "The direct read leaves that page in place, and a reboot clears it, so the operator leaves the files in
  place, reboots the host with the store stopped and starts the service again, and restores nothing on that read." Now:
  that act belongs to the refusal "compare the log with the engine's index". At this entry's refusal the copy that the
  text orders comes ahead of a start.
- Lines 200 to 202: "What holds now is one rule: at a count of 0 the step reads the log's length and, of a log of 32
  bytes or more, its header, requires it whole and writes nothing; at a count above 0 it writes the header back only
  where it is whole; no step writes the stored checksum." Now: at each count, behind the checks of rule 1, the step also
  runs the test, and it writes the header back only where the test refuses nothing.

Of each sentence in the next list this holds now: where the count is 0, the log holds 32 bytes or more and its header is
whole, the step also reads the first 12 bytes of each whole frame behind the header, in pieces by rule 3, and it refuses
by "The rule". A log or an index that the sentence lets pass, passes where the test refuses nothing.

- Lines 208 to 209, on line 34 of entry 347: "Now: where the admitted count is 0, the step reads the log's length and, of
  a log of 32 bytes or more, its header; it refuses a header that is not whole, and writes none of the log."
- Lines 211 to 213, on lines 95 to 97 of entry 347: "Now: at a count of 0 the comparison reads the log's length and, of a
  log of 32 bytes or more, its header, which it requires whole; then the step goes on to its pass, which copies no
  frame."
- Lines 215 to 217, on lines 123 to 124 of entry 347: "Now: at that file's count of 0 the comparison reads the log's
  length and requires a whole header of a log of 32 bytes or more."
- Lines 219 to 221, on line 293 of entry 347: "Now: closed: the step reads the log's length and header, requires the
  header whole and writes none of the log; a log that keeps its old whole header passes, and the engine admits none of its
  frames."
- Lines 223 to 224, on lines 376 to 377 of entry 347: "Now: under an older header with a count of 0 the step reads the
  log's length and header and requires the header whole." An older header ahead of a frame of a later filling is the
  state that this entry refuses.
- Lines 226 to 227, on line 37 of entry 348: "Now: at an admitted count of 0 it reads the log's length and, of a log of 32
  bytes or more, its header, refuses a header that is not whole, and writes none of the log."
- Lines 229 to 230, on lines 105 to 107 of entry 348: "Now: at a count of 0 the comparison reads the log's length and, of
  a log of 32 bytes or more, its header, which it requires whole."
- Lines 232 to 234, on line 256 of entry 348: "Now: closed: the step reads the log's length and header, requires the
  header whole and writes none of the log, and the engine admits none of its frames."
- Lines 236 to 237, on line 257 of entry 348: "Now: closed: no step runs where the log holds no byte, and the step at a
  count of 0 reads the log's length and, of a log of 32 bytes or more, its header."
- Lines 241 to 242, on lines 294 to 295 of entry 348: "Now: at that header's count of 0 the step reads the log's length and
  requires a whole header of a log of 32 bytes or more."
- Lines 244 to 246, on lines 17 to 18 of entry 349: "Now: where that count is 0, it reads the log's length and, of a log
  of 32 bytes or more, its header, refuses a header that is not whole and writes nothing of the log."
- Lines 247 to 248, on lines 80 to 81 of entry 349: "Now: at a count of 0 the step requires a whole header of a log of 32
  bytes or more, and nothing else of the log." The clause "and nothing else of the log" ends.
- Lines 251 to 252, on line 271 of entry 349: "Now: the second of those sentences reads the log's length and header at a
  count of 0, and three landed cases of the spool move by it."
- Lines 253 to 254, on line 288 of entry 349: "Now: where the engine admitted no frame the step reads the log's length
  and, of a log of 32 bytes or more, its header."
- Lines 256 to 258, on line 325 of entry 349: "Now: closed: the step reads the log's length and header, requires the
  header whole and writes none of the log, and the engine admits none of its frames."
- Lines 261 to 263, on line 355 of entry 349: "Now: such a stale index file passes the step where the log is shorter than
  32 bytes or its header is whole, and the step reads the log's length and header."

Of the three sentences at a count above 0 this holds now: behind the salts and the whole header, the step writes the
header back where the test refuses nothing either, and at the test's refusal it writes nothing.

- Lines 268 to 270, on lines 37 to 39 of entry 347: "Now: where they are equal and the header is whole it writes the
  header back and starts the running checksum over the header's first 24 bytes; where they differ or the header is not
  whole it refuses and writes nothing."
- Lines 273 to 274, on lines 40 to 42 of entry 348: "Now: where they are equal and the header is whole it writes the
  header back and starts the running checksum; where the header is not whole it refuses and writes nothing."
- Lines 276 to 277, on lines 21 to 22 of entry 349: "Now: where they are equal and the header is whole it writes the
  header back and starts that checksum; where the header is not whole it refuses and writes nothing."

### Entry 577, ended

- Line 90: "The spool and the blob store keep theirs until the ticket on the log's first block." This is that ticket: the
  two stores refuse a header that the engine ignores ahead of a numbered frame, as the record store does.
- Line 209: "That state is the later ticket's on the log's first block." The state is a whole header of an earlier filling
  ahead of the present filling's frames, and each store now refuses it by part (b).

### Entry 577, changed for the record store

- Lines 12 to 13: "At a count of 0 the open also refuses a log that the engine ignores for the first word or the page size
  of its header, where a whole frame behind that header names a page. That refusal is the landed one of the comparison."
  Now: the refusal is `OpenError::FirstBlockNotAsWritten`.
- Line 15: "The code is `inspect`, `numbered` and `later_commit` of `crates/tod-store-sqlite/src/lib.rs`." Now:
  `not_as_written` stands in the place of `numbered`.
- Lines 27 to 28: "At zero the step passes if the header check, including its scan for a page number when the engine
  ignores the header, has passed." Now: the scan is the test, which runs behind the checks of rule 1.
- Lines 62 to 63: "`settle` runs no cleanup of an empty log behind this refusal, as behind "compare the log with the
  engine's index"." It stands, and `settle` treats the new variant alike.
- Lines 74 to 75: "Such a frame refuses the open with "compare the log with the engine's index", and the step has written
  and synced nothing." Now: it refuses with the text of "The refusals".
- Lines 76 to 77: "A page size that the engine takes and that is not the store's is judged by the salts and the walk
  alone." Now: part (b) judges the frames under it too.
- Lines 111 to 112: "Where the log's header is not whole, or at a count above 0 holds other salts, and a later commit also
  stands behind a failing frame, the step answers "compare the log with the engine's index"." It stands. Where the header
  passes those checks and both the test and the walk would refuse, the test answers.
- Line 176, the row of the log's first block lost and the log cut at the live end: "opens with each update of the present
  filling gone, as the landed step does", 8 of 8. Now: refused.
- Line 177, the row of that log with the earlier filling still behind the live end: "refused where enough marks chain
  behind the earlier filling's first remaining frame: one where that frame holds a mark, two where it holds none. A shorter
  remnant opens as the row above". Now: refused by the test, for a shorter remnant too.
- Lines 199 to 201: "The open refuses that root with "compare the log with the engine's index" and writes nothing, where
  the build ahead of this change opened it: read, not laid." Now: it refuses with the text of "The refusals".
- Lines 207 to 209: "So a whole header of an earlier filling ahead of the present filling's frames still opens with the
  log truncated where the log is cut at the live end, 8 of 8, or where too few marks of the earlier filling chain behind
  it." Now: it is refused, outside "The limits".
- Lines 283 to 285: "At a count of 0 under a whole header that the engine ignores, the step also reads the 4-byte page
  number of each whole frame, one positioned read a frame, up to the first one above 0, or to the last whole frame where
  none is." Now: behind the checks of rule 1, at each count, it reads the first 12 bytes of each whole frame from the count
  on, in pieces by rule 3 behind a run of zero frames, up to the frame that refuses or to the last whole frame.
- Lines 285 to 286: "That scan comes ahead of the salts' comparison, so it runs under any salts." Now: that holds at a
  count of 0. Above it the test stands behind the salts' comparison.
- Lines 206 to 207: "Where the first frame of the earlier filling still sums, the engine can admit it, and the pass then
  copies its page into the main file: read, not laid." Now: the engine can still admit it, and the test refuses the open
  ahead of the pass where a numbered frame behind the count is newer than that header.
- Lines 218 to 219: "What holds now is for the record store alone; for the spool and the blob store each sentence stands
  as it is." Now: for these two stores the sentences of entry 455 hold as the lists above have them.

Of each sentence in the next list this holds now: the step also runs the test, behind the checks of rule 1 and ahead of
the walk, and a log that the sentence lets pass, passes where the test refuses nothing. The scan for page numbers under a
header that the engine ignores is part (a) of the test. An earlier filling's frames behind a header of the present filling
still open.

- Lines 72 to 74: "At a count of 0, behind the check that the header is whole, the step reads these two words of the
  header." "Where the engine ignores either, the step reads the page number of each whole frame behind the header, by the
  frame size that the main file's page size gives, up to the first one above 0."
- Lines 101 to 102, under "What answers as landed": "a failing frame with nothing chained behind it, or with its own
  commit's mark alone;" and "frames under other salts behind the live end, an earlier filling among them;"
- Lines 105 to 106, of the same list: "a count of 0 beside an index under other salts, where the header holds the engine's
  magic and a page size that the engine takes."
- Lines 262 to 263: "Where a sentence below has a whole header pass at a count of 0, that header now also holds the
  engine's magic and a page size that the engine takes, or no whole frame behind it names a page."
- Lines 273 to 274: "Now: a whole header whose salts are the index's passes where the walk of the frames behind it finds
  no later commit's mark behind a failing frame."
- Lines 308 to 310: "At a count above 0 it writes the header back only where the header is whole, its salts are the
  index's and the walk refuses nothing." "Under other salts the checksum walk reads no frame." "A positive count refuses;
  at zero the separate header check still applies."
- Lines 312 to 315: "Now: it also reads the log's frames where the header's salts are the index's, and refuses at a later
  commit's mark behind a failing frame." "Under a header that the engine ignores it first reads page numbers, whatever the
  salts are, and refuses at the first one above 0."
- Lines 318 to 319: "Now: where the log header's salts are the index's, the walk stands between the header's check and the
  pass."
- Lines 321 to 323: "Now: where that file holds the log header's salts, the comparison also walks the log's frames, and
  under a header that the engine ignores it first reads their page numbers, whatever the salts are."
- Line 326: "It stands: the index holds other salts, so the walk reads no frame."
- Line 332: "Now: it writes the header back where the walk refuses nothing as well."

### Entries 295, 311, 348 and 349

- `295-the-first-open-writes-the-log-again-before-it-copies-a-frame.md`, lines 123 to 126: "In the crate's test build
  `rewrite` reads and writes through a trait that records each completed positioned call: from the reading to the log's
  first sync the record holds `BEGIN` and then each piece of the header and the counted frames, at most 1 MiB, read and
  written back at its own offset, and nothing of the zeros past them, and at that sync the log holds the bytes it held
  ahead of the open." Now: between the header's read and its write the record also holds the test's read of the first 12
  bytes of each whole frame of those zeros.
- `311-the-spool-s-open-admits-a-standing-file-by-its-type-its-owne.md`, line 131: "It has nine, with `Schema`, which
  `create` and `open` answer; `NowNotLater` stays `replacement`'s alone." Now: ten, with `FirstBlockNotAsWritten`, which
  `open` and `open_sole` answer.
- `348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md`, lines 64 to 68: "A `get` or `get_within` on a
  handle whose fault carries one of the block's three step texts, `empty the compartment's log`, `sync the compartment's
  log` and `compare the log with the engine's index`, answers that quarantine for a compartment whose block has not passed
  on the handle, an unopened one among them, ahead of any open, block or statement, as a put does: `Unavailable` with the
  detail `the handle is quarantined by its first fault:` and the fault." Now: one of five step texts, with entry 588's
  `find no whole commit behind a frame that fails` and with `find the log's first block as it was written`.
- The same entry, line 393: "Where the fault's step is one of the block's three, a `get` of a compartment whose block has
  not passed on the handle answers the quarantine and opens nothing." Now: one of the block's five.
- `349-the-first-open-compares-the-log-with-the-engine-s-index.md`, lines 257 to 259, a clause: "a log header whose one
  salt differs and whose checksum holds, the first salt in one leg and the second in the other (each refused behind the
  header's one read; `first` alone)". Now: the first open is refused as landed. The made header also holds a page size of
  4,095 or 4,097, so the later open is refused by part (a), and both files keep their bytes.

### Entry 588, on a compartment's first use

Its lines are those at commit `fa3ad0722cd6`.

- Lines 19 to 20: "`compare` walks under the block's `BEGIN IMMEDIATE`, behind the landed checks of the index header, of
  the log's length and of the log header, and ahead of its first write of the log." Now: and behind this entry's test.
- Lines 22 to 23: "At a count of 0 the block passes as landed where the log header's salts are not the index's, or where
  its first word is neither `0x377f0682` nor `0x377f0683`, the two values of the engine's magic." Now: it passes there
  where the test refuses nothing.
- Lines 43 to 44, a clause: "under a fourth step text of `FIRST_USE`, `find no whole commit behind a frame that fails`."
  Now: that text is the fifth of five, in the order in which a first use runs the steps.
- Lines 96 to 98: "The block passes that log as landed, and a first use still empties it: the last row but one of the first
  table below." "The refusal of a first block that is not the present filling's is a ticket of its own across the three
  stores." Now: this entry is that ticket, and the test refuses that log at its first numbered frame.
- Line 129, a row of the first table: "| the log's first 32, 512 or 4,096 bytes zero | opens with every blob of the log
  gone, as the landed step does | 2 of 2 | 30 of 30 |". Line 130, the row behind it: "| an earlier filling's first 512 or
  4,096 bytes back on a log that started anew, cut at its live end | opens with every blob of the filling gone, as the
  landed step does | not laid | 10 of 10 |". Now: the test refuses each where a numbered whole frame of the present
  filling stands behind the lost bytes.
- Lines 162 to 163: "The refusal is the later ticket's on the log's first block." Now: the test refuses such a log, or the
  engine's own read of the file answers `Damaged` ahead of it, by "The refusals".
- Lines 164 to 165: "An earlier filling's first block on a log that keeps that filling behind its live end is refused, 10 of
  10, since the earlier filling's marks chain." Now: the test refuses it first.
- Lines 168 to 169: "Issue 598 takes the log's first block." Now: by part (a) the test refuses a header with the magic and
  a page size that the engine ignores.
- Line 204: "Now: the block has four step texts, and the fourth is `find no whole commit behind a frame that fails`." Now:
  it has five.
- Line 235: "one of the block's four." Now: one of the block's five.

### Entry 587, on the spool's open

Its lines are those at commit `a08961f20f81`.

The spool's step runs this entry's test ahead of entry 587's walk, at each count: behind the checks of rule 1, and ahead
of the walk's read of the three values and of the step's first write of the log. So a log that fails both the test and
the walk gets `the first block of the spool's log does not stand as it was written`, and a log that passes the test
reaches the walk as that entry has it. At a count of 0 under salts that are not the index's the walk still reads no
frame, and the step passes there where the test refuses nothing. Its lines 264 to 265, "Where the log's first block reads
as zeros, or as another filling's whole header, the spool takes the log as empty, as it did; that is a ticket of its own
across the stores.", end: this entry is that ticket, and outside "The limits" the test refuses such a log. Its line 175,
the row of "the log's first 4,096 bytes zero", "opens without every commit of the log, as the landed step does", ends too.
"The cost" and "The limits" above read the spool ahead of this join. Now the walk also reads each whole frame behind the
count where the header's salts are the index's. The row of a changed header over several commits was read again behind
the join, on 12 logs of the spool. With a changed second salt 6 of 6 open, 2 of them without commits that the main file
lacks. With a changed word the 4 logs whose commits the main file holds open, and the walk refuses the other 2.
