# A compartment's first use refuses a log with a later put behind a failing frame
Area: Local blob store

Under `Durability::Full` a handle's first `put`, `get` or `get_within` of a compartment refuses a log in which a later
commit stands whole behind a frame that fails. The log and the compartment's file keep their bytes. This entry widens the
first-use block of `348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md` and
`455-the-first-use-step-requires-a-whole-log-header-at-each-count.md` for the blob store alone. "The landed sentences"
quotes each sentence that it ends or widens, and every other line of the two entries stands. The rule is the form of
issue 577, which gives the record store its own. The spool takes another rule in issue 587, since it commits some
acknowledgements with no sync of its own.

The code is `compare` and `later_commit` of `crates/tod-blob-fs/src/write.rs`.

## The rule

The count is the admitted frame count of the engine's index header. A mark is a frame's bytes 4 to 7, above 0. The engine
writes it in a commit's last frame alone. A put is one commit, and so is a batch.

1. **Where it stands.** `compare` walks under the block's `BEGIN IMMEDIATE`, behind the landed checks of the index header,
   of the log's length and of the log header, and ahead of its first write of the log. It reads the log's whole frames
   from the count to the file's end, in pieces of whole frames of at most 1 MiB.
2. **Where it reads no frame.** At a count of 0 the block passes as landed where the log header's salts are not the
   index's, or where its first word is neither `0x377f0682` nor `0x377f0683`, the two values of the engine's magic. Above
   a count of 0 other salts get the landed refusal of the comparison.
3. **A chained frame.** A frame chains where its salts are the log header's, its page number is above 0 and its stored
   sum, its bytes 16 to 23, equals the sum continued over its first 8 bytes and its page. The sum starts as the index
   header's sum of the last admitted frame, and at a count of 0 as the log header's own.
4. **A failing frame** is one that does not chain. Behind it the walk holds three sums: the frame's stored sum, and the
   first two sums that it held ahead of the frame, each continued over it. The next frame chains from any of the three. A
   chained frame leaves its stored sum alone.
5. **Whose mark it is.** Where the failing frame holds no mark, the first chained mark behind it is its own commit's.
   Every other chained mark behind a failing frame is a later commit's, and the first of them refuses. Each further
   failing frame starts anew, by its own mark. Up to the first failing frame the walk judges nothing.
6. **A failed read** of a frame answers as the block's other failed reads of the log do, at "sync the compartment's log"
   with the system's code, and quarantines the handle.

## The refusal

The call that ran the first use answers `Unavailable` with this detail, whole:

> `whole commits stand in this compartment's log behind a frame that fails; copy the data directory aside with the service stopped and run no word on this root`

The handle is quarantined with a fault of class other and code 0 under a fourth step text of `FIRST_USE`, `find no whole
commit behind a frame that fails`. Each later put of the handle answers that quarantine, and so does a `get` of a
compartment whose block has not passed there. The port gains no variant. The detail names no path, by constraint C7 of
issue 19: no path enters an error value.

At the refusal the block has written and synced nothing. It runs no checkpoint, and the connection keeps its close
checkpoint held, so the handle's drop leaves both files as they are.

On a root that serves, `tod status` prints
`tod status: the stores did not open: stores: <data directory>/blobs: the blob of no bytes does not read back:
unavailable: ` on one line, then the text, at status 1. A start prints the same from `stores: ` on, behind `tod serve: `,
with the reason `stores`. `tod replace-spool` on a stopped root prints the same from `stores: ` on, behind
`tod replace-spool: the stores did not open: `, at status 1.

`tod resume` and `tod cancel` run no first use and end as landed. The ticket says the same of `tod pause`, and that does
not hold: a pause of a store that is not paused puts its alert's text into the compartment of the store's own scope,
ahead of the commit of the record store (`set_paused`, `crates/tod/src/operator.rs`). Where this rule refuses that
compartment's log, the word ends at status 1 with `tod pause: a store is unavailable: unavailable: ` and the text, and
neither the pause nor its note is committed. A pause of a store that is paused returns ahead of the put. `tod status` and
a start open the compartment of the intake's root scope alone, so `tod status` ends at 0 on such a root.

## Why

The engine reads its log up to the last commit ahead of the first frame that fails. The first-use block compared that
prefix with the index that the same recovery wrote, so it passed, and its checkpoint copied the prefix and emptied the
log. Each blob behind the frame was gone at the first word on the root. No line said so: `tod status` ended at 0, a start
came up healthy, and each event whose payload was among them stayed pending.

**Why a tail holds no later mark.** Under `synchronous=FULL` the engine syncs each commit's frames at the commit's end,
ahead of the next commit's first write. So behind a frame that a kill or a power cut left failing stand frames of the one
put in flight, and no later put's mark. A log that starts anew takes a new first salt, so an earlier filling never chains.
Two commits whose syncs failed leave two runs of frames behind the live end, each ending in its own mark, and the walk
tells each run its own, outside the torn header that "The limits" names.

**Why the condition is the block's own.** `first_use` runs under `Durability::Full` alone, where that ground holds. A store
of `Durability::NoSync` syncs no commit, so a power cut can leave a later put whole behind a lost frame of an earlier one.
Such a store runs no block and answers as landed. The service's stores open refuses such a store.

**Why no stored number is raised.** Every build deployed today serves a compartment that this build refuses, without the
blobs behind the frame, and removes the log at its first use. No stored number can tell it otherwise: a raise is a commit,
and a commit overwrites the frames that the refusal keeps. So the copy of the data directory comes ahead of a word of any
build.

## Two choices inside the rule

**The walk holds three sums.** Scope item 1 of the ticket orders two. The third is the form of issue 577 at its newest
head, which the lead's reading for this ticket names. Behind two neighbouring frames that each lost their stored sum the
third sum alone is the writer's, and a sole later put chains from it.

**A header without the engine's magic is no log to walk.** The engine's recovery ignores a log whose first word is
neither value of the magic: it copies no salts from it, so the index holds zeros, and the block's pass empties the log. By
the landed rule a header of 32 zero bytes is whole, and its salts are the index's zeros. No frame of a finished commit
holds such salts, so a walk there could refuse nothing, and over a log that is one hole up to the frame bound it would
read 144 GB. The block passes that log as landed, and a first use still empties it: the last row but one of the first
table below. The refusal of a first block that is not the present filling's is a ticket of its own across the three
stores. The condition reads the header alone. Behind the engine's own header the walk reads each frame, a hole's too.

## Two changes of the set-up that the lead granted

The order of the set-up's check stands in
`588-the-cursor-is-judged-against-the-spool-s-last-position-ahead.md`. The lead granted two changes there.

- **A failed lookup refuses the start.** Where the read of the cursor of `intake` or of its scope fails, `judge_with`
  refuses the word with the reason `stores` ahead of the spool's open, and the spool's log keeps its bytes. A registration
  that is missing or malformed keeps its landed check behind the opens. The lead granted this pull request 165 changed
  production lines for this fix on 28 December 2026, in place of the stop of 150.
- **The comparison of the cursor has one text.** The helper `check_cursor` of `crates/tod/src/serve/setup.rs` holds the
  comparison, the line and the refusal, and `judge_with` and `registered_in` both call it. The lead granted the line of
  `crates/tod/src/serve/wire.rs` that this takes.

## The limits

The counts are of logs laid outside the repository over a store's own puts and batches, on a fresh log and on one that
started anew. The first count is of the rig of issue 588, and the second is of this build, over at most ten logs of five
shapes: a row leaves out a shape that has too few frames for it, and the pairs of puts of more than ten frames.

| The log | The answer | The rig | This build |
|---|---|---|---|
| a page byte or a stored-sum byte in a frame of the last put | opens without that put | 14 of 14 | 78 of 78 |
| the last frame of the put ahead of the last, its mark field alone zero | opens without the last 2 puts | read, not laid | 10 of 10 |
| that frame's header zero to its byte 8, 16 or 24 | opens without the last 2 puts | not laid | 30 of 30 |
| 512 bytes lost from that frame's byte 8 or 16 on | opens without the last 2 puts | not laid | 20 of 20 |
| a failing frame ahead of the mark of each of the last 2, and of the last 3, puts | opens without them all | read, not laid | 10 of 10 each |
| a lost block of 512 bytes across the edge ahead of the last put | opens without the last 2 puts | not laid | 9 of 9 |
| a lost block of 4,096 bytes across the edge ahead of the last put | opens without each put that it touches and the whole put behind it: the last 2 in 56, the last 3 or more in 19 | not laid | 75 of 75 |
| a stored-sum byte in each of the last 3 frames of the put ahead of the last | opens without the last 2 puts | not laid | 7 of 7 |
| the log's first 32, 512 or 4,096 bytes zero | opens with every blob of the log gone, as the landed step does | 2 of 2 | 30 of 30 |
| an earlier filling's first 512 or 4,096 bytes back on a log that started anew, cut at its live end | opens with every blob of the filling gone, as the landed step does | not laid | 10 of 10 |

In each row of this table the first use answers as beside a sound log, and no line tells the loss. Two more rows are
refused, and no answered put is lost in them:

| The log | The rig | This build |
|---|---|---|
| in the last put, a frame ahead of its last whose first 8 or 16 bytes are those of an earlier filling's commit frame | read, not laid | refused, 30 of 30 |
| in the last put, a frame ahead of its last with a mark set | read, not laid | refused, 29 of 29 |

- **Tails of a kill.** Each subset of the last put's frames, every other frame as it stood, opens with each blob of the
  moment ahead: 0 of 514 refused on the rig, 0 of 464 on this build. A log cut at a byte is a shorter log, 506 of 506.
- **A lost block of the last put.** The two counts above are of whole frames and of shorter files. Of 172 images of one
  put of 70,000 bytes on a log that started anew, each with one block of 512 or 4,096 bytes as it stood ahead of the put,
  171 open on this build and 1 is refused. That one holds the first row of the second table: the block's end cuts a
  frame's header behind an earlier commit's mark. These are laid images and no reading of a device.
- **Puts that no sync followed.** Of the subsets of the last two puts' frames the walk refuses 42 of 536 on the rig and 200
  of 2,336 on this build. A store of `NoSync` leaves such tails at a power cut, and it runs no block. A store of `Full` is
  refused there where another writer or a changed marker left them.
- A power cut inside a put on a log that started anew can leave the first row of the second table, whose frame holds the
  earlier filling's first 8 or 16 bytes and the rest new. The same refusal needs no earlier filling: a commit whose sync
  failed leaves a marked frame under the log's own salts. Both are read, not laid by a power cut.
- The mirror is refused too, beside a second handle on the compartment's file. A handle that ends ahead of its index write,
  or whose sync failed, can leave a run of frames under the log's own salts that ends in a mark. A power cut inside a
  shorter put of another handle over that run can leave the put's last frame with its own first 8 or 16 header bytes, its
  mark among them, ahead of the stale stored sum. The frame fails and holds a mark, and the stale frames behind it chain to
  theirs. No answered put is lost. The service opens each compartment once and empties the log at its first use. Read, not
  laid.
- **An earlier filling's first block takes more than the log's blobs.** Its first 4,096 bytes hold seven frames of 536
  bytes. Where the earlier filling's first put stands whole in them, the engine admits that put, the newer frames fail by
  their salts, and the pass copies the old pages over the compartment's file and cuts the file to that put's page count.
  Laid here, 59 of 60 blobs that an earlier checkpoint had copied were gone too, in 5 of 5 logs. The landed step answers
  each of the five alike. With the first 512 bytes alone none of the 60 was gone, 5 of 5. The refusal is the later
  ticket's on the log's first block.
- An earlier filling's first block on a log that keeps that filling behind its live end is refused, 10 of 10, since the
  earlier filling's marks chain.
- **A header with the magic and an invalid page size.** Where such a header stands above numbered frames and its checksum
  matches, this change passes the log: the engine's recovery admits none of the frames, the first lookup answers that no
  blob stands, and the first use empties the log. Read on a log of two committed blobs with a page size of 256. Issue 598
  takes the log's first block.
- A refusal is no proof of a lost put. Frames that someone forged to the log's salts are refused. A connection that a
  caller opened with `psow=0` pads a commit with marked frames. Both are read, not laid.
- A wrong read by the engine's recovery alone, the block's read right, passes: read, not laid.
- **Inside a running service** a refused compartment other than the root's quarantines the store's handle. The loop ends on
  the landed fault line, which names the step text and neither the log nor the act, at each restart: read, not run.
- **What it costs.** The walk of 1,000 frames of 536 bytes took 0.09 ms. The walk of 500,000 frames (268 MB, about the length at
  which a put empties the log) took 45 ms where they chain and 48 ms under other salts. The figures are medians of nine in a
  release build on one aarch64 host with the log cached. No measure of the workspace runs a first use beside a log that holds bytes.
- The spool's walk, a compartment of `NoSync`, the spool's log behind each refusal, a stored mark and a repair are no part
  of this rule.

## The landed sentences

Each sentence is quoted whole from its entry, with its lines at commit `b33dc966758e`. What holds now is for the blob store
alone.

### Entry 348

- Lines 212 to 214: "Every put that the device holds whole, with every frame ahead of it, stands in that prefix: a put
  whose own sync passed, unless an earlier put's failed sync left frames ahead of it off the device." It stands, and this
  entry says the other side: a put that the device holds whole behind a frame that fails stands in no such prefix, and the
  first use refuses the log in place of dropping that put, outside "The limits".
- Line 51: "Where every comparison held, the block runs the pass and the sync of the log, as on the base." Now: that holds
  where the walk refuses nothing as well.
- Lines 57 to 61: "Every other answer is the base's: a failed read, write or sync of the log quarantines at `sync the
  compartment's log` with the system's code; a busy `BEGIN IMMEDIATE`, and an engine error of class busy of the page size
  or of the `ROLLBACK`, is the step's busy answer, `empty the compartment's log failed: busy error, code 5`, with the
  handle usable, the first use still owed and no byte written, and the connection's cached pages released; any other
  engine error of those statements quarantines at `empty the compartment's log`." Now: the walk's refusal is one answer
  more.
- Lines 64 to 68: "A `get` or `get_within` on a handle whose fault carries one of the block's three step texts, `empty the
  compartment's log`, `sync the compartment's log` and `compare the log with the engine's index`, answers that quarantine
  for a compartment whose block has not passed on the handle, an unopened one among them, ahead of any open, block or
  statement, as a put does: `Unavailable` with the detail `the handle is quarantined by its first fault:` and the fault."
  Now: the block has four step texts, and the fourth is `find no whole commit behind a frame that fails`.
- Lines 185 to 188: "A frame checked against the log's own chain beside the comparison (limit 2), a new error variant in
  place of a new step text, and a block that runs again at each `get` behind a refusal: that block would read and write
  back the admitted log under the write lock each time, and one that then passed would give the close setting back on a
  handle whose puts stay refused." Now: each frame behind the count is checked against the log's own chain, and no admitted
  frame is. The other two stay untaken.
- Lines 208 to 210: "A refused call has copied no frame: the compartment's file keeps its bytes, no checkpoint ran, the
  pieces that the step wrote back hold the bytes it read with no sync behind them, and the handle's close leaves both files
  as they are." It stands, and a call that the walk refuses has written back no piece.
- Line 231: "A healthy log pays the checksum, and a first `get` pays the step." Now: each also pays the walk of the frames
  behind the count.
- Line 260, in the row of dropped frames beside a second connection: "Where such a peer copied frames ahead of the drop, a
  refusal leaves the log in place, and the next first connection's recovery can admit a prefix shorter than the frames the
  peer copied, whose next pass then copies that prefix over pages the peer had written; at a copied count equal to the
  admitted count the comparison guards no copy." Now: where a later commit's mark stands behind the frame that ended the
  prefix, the next first use is refused and that pass does not run.
- Lines 273 to 276: "Behind a stop inside the pass that leaves the log to a recovery that rebuilds the index from it, that
  recovery admits the frames ahead of such a frame alone (`67919` to `67921`, `67944` to `67948`), and a later frame's page
  stands only where the pass copied it into the file ahead of the stop; a pass that ends with the log truncated leaves no
  log to recover." Now: the next first use over that log is refused where a later commit's mark stands behind such a frame.
- Lines 298 to 299: "Frames that a batch spilled stay in the log behind a refused or an ended batch, and under a later
  commit they are what the device holds: the first-use step refuses over them and copies nothing." It stands. Behind the
  live end such frames hold no mark, so the walk refuses nothing on them alone.
- Lines 309 to 311: "A first `get` beside N admitted frames reads and writes back 32 + N x (page size + 24) bytes under the
  write lock, syncs the log, runs the truncating pass and syncs it again; the service's start pays it at its first read of
  a compartment." Now: it also reads the whole frames behind those N, once, and writes none of them.
- Line 386, on the limit "A page dropped ahead of the write" of entry 294: "The step refuses that log, syncs nothing and
  runs no pass, and a later handle recovers what the device holds." Now: where the device lacks a frame and holds a later
  commit whole behind it, the later handle's first use is refused by this rule.
- Line 393, on lines 14 to 15 of `38-the-quarantine-and-its-results.md`: "Where the fault's step is one of the block's
  three, a `get` of a compartment whose block has not passed on the handle answers the quarantine and opens nothing." Now:
  one of the block's four.

### Entry 455, ended

- Lines 150 to 153: "The lead ruled on 21 December 2026, behind the outside seat's rows, that the walk stays a measured
  form outside the repository and this state a stated limit, since the fault is one of a single read, the walk refuses one
  sound store beside a live holder that this rule opens, and the walk holds only with the order of the next point." Now: a
  walk of another rule stands in the blob store's block, at each count. It refuses at a later commit's mark behind a failing
  frame alone. The sound store beside a live holder still opens, since the walk reads no frame at a count of 0 where the log
  header's salts are not the index's. The blob store raises no form level, so the order of the next point does not arise.
  The state itself, a wrong read by the engine's recovery alone, passes this walk and stays a limit.

### Entry 455, widened

- Lines 17 to 19: "One private function of each crate, `whole_header`, says whether a header is whole, by the crate's own
  `checksum`, and the step calls it at two places." Now: the blob store's `compare` calls it at one place, for each count.
- Lines 25 to 27: "A log of fewer than 32 bytes passes with no read. Of a longer log the step reads 32 bytes at offset 0 by
  one `read_exact_at`: a header that is not whole answers the refusal, and a whole header passes." Now: a whole header that
  holds the index's salts and the engine's magic passes where the walk of the frames behind it refuses nothing.
- Line 28: "A failed read of the length or of the header, an early end among them, answers the system's error." Now: so
  does a failed read of a frame behind the count.
- Lines 41 to 42: "Counted from the code, the cost is a checksum of 24 bytes and, at a count of 0, a read of the log's
  length and, of a log of 32 bytes or more, a read of its 32 bytes." Now: the cost also holds a read of the whole frames
  behind the count, in pieces of at most 1 MiB. Their number follows the file's length, and a log that started anew keeps
  its earlier filling there. A frame costs one checksum where the three held sums are equal, as behind a chained frame and
  from the fourth frame of an earlier filling on, and at most three elsewhere. The read ends with the piece that holds the
  mark that refuses.
- Lines 87 to 88: "A first use beside a whole header, or beside a log of fewer than 32 bytes at a count of 0, answers as it
  did." Now: a first use beside a whole header is refused where a later commit's mark stands behind a failing frame.
- Lines 88 to 89: "No public item, port, error value or step text changes." Now: the blob store has one step text and one
  detail text more, and no public item more.
- Lines 93 to 94: "At a refusal at a count of 0 the operator removes no log by hand, since the store wrote nothing and the
  log holds its frames." It stands. The advice behind it, to start the service again, is for the refusal of a header: at
  this rule's refusal the operator copies the data directory and runs no word.
- Line 140: "the pages of the log beyond its header under a wrong read: the volume's own block check; no row." Now: a wrong
  read behind the count that the engine's recovery and the block both meet is refused where a later commit's mark stands
  behind it. Every other wrong read stays with the volume.
- Lines 153 to 158: "The limit holds for a wrong read of the header or of a frame: where a read hands the engine wrong bytes
  for one frame at a start, the engine's admitted count moves only at a commit frame, so it admits the commits that end
  ahead of that frame; the step's comparison of that prefix with the index passes, or, at a count of 0 for a frame of the
  first commit, the step finds the header whole; and the pass empties the log with that frame's commit and every later
  commit in it that the main file does not hold." Now: that holds where the block's own read of the frame is right. Where
  the block reads the wrong bytes too, the walk meets the failing frame, refuses at a later commit's mark and runs no pass.
- Lines 200 to 202: "What holds now is one rule: at a count of 0 the step reads the log's length and, of a log of 32 bytes
  or more, its header, requires it whole and writes nothing; at a count above 0 it writes the header back only where it is
  whole; no step writes the stored checksum." Now: the block also walks the frames behind the count, and at a count above 0
  it writes the header back only where the walk refuses nothing.
- Lines 225 to 227, on line 37 of entry 348: "Now: at an admitted count of 0 it reads the log's length and, of a log of 32
  bytes or more, its header, refuses a header that is not whole, and writes none of the log." Now: under a header that holds
  the index's salts and the engine's magic it also reads the log's whole frames from the first one, and refuses at a later
  commit's mark behind a failing frame. It writes none of the log.
- Lines 228 to 230, on lines 105 to 107 of entry 348: "Now: at a count of 0 the comparison reads the log's length and, of a
  log of 32 bytes or more, its header, which it requires whole." Now: the walk stands between that check and the pass.
- Lines 231 to 234, on line 256 of entry 348: "Now: closed: the step reads the log's length and header, requires the header
  whole and writes none of the log, and the engine admits none of its frames." It stands: the index holds other salts, so the
  walk reads no frame.
- Lines 235 to 237, on line 257 of entry 348: "Now: closed: no step runs where the log holds no byte, and the step at a
  count of 0 reads the log's length and, of a log of 32 bytes or more, its header." Now: it also reads the whole frames
  behind that header, where the salts are the index's.
- Lines 238 to 242, on lines 294 to 295 of entry 348: "Now: at that header's count of 0 the step reads the log's length and
  requires a whole header of a log of 32 bytes or more." Now: where that file holds the log header's salts, the block also
  walks the log's frames from the first one. Frames that all chain hold no failing frame, so it passes them.
- Lines 271 to 274, on lines 40 to 42 of entry 348: "Now: where they are equal and the header is whole it writes the header
  back and starts the running checksum; where the header is not whole it refuses and writes nothing." Now: it writes the
  header back where the walk refuses nothing as well.
