# The spool's open refuses a log with an answered append behind a failing frame
Area: Intake spool

An open of the spool that runs the first-use step refuses a log in which an append that the spool had answered stands
behind a frame that fails, where the walk below tells that append; "The limits" lists the logs in which it does not. The
log and `spool.db` keep their bytes. This entry widens the step of
`349-the-first-open-compares-the-log-with-the-engine-s-index.md` and
`455-the-first-use-step-requires-a-whole-log-header-at-each-count.md` for the spool alone. "The landed sentences"
quotes each sentence that it ends or widens; every other line of those entries stands. The record store's step takes a
rule of its own (issue 577), and the blob store's step stays as landed.

The code is `rewrite`, `compare`, `walk` and `told` of `crates/tod-intake-spool/src/lib.rs`.

## The rule

The count is the admitted frame count of the engine's index header. A mark is a frame's bytes 4 to 7 above 0; the engine
writes it in a commit's last frame alone. The positions' page is the root page of the table `source` where it is a leaf.
A frame's told count is the sum, over the rows of a frame of that page, of `last` less the spool's base: the appends up
to that frame's commit, its own among them. The admitted count of appends is the same sum read through the step's
connection.

1. **The walk.** Under the step's `BEGIN IMMEDIATE`, behind the landed checks of the index header, the log's length and
   the log's header, and ahead of the step's first write of the log, the step reads the log's whole frames from the count
   to the file's end, in pieces of whole frames of at most 1 MiB. It passes the pieces of a hole of the file with no read,
   by "The walk passes a hole of the log". Where a piece decides the refusal of point 7, the walk
   ends with that piece. It reads none where the log header's salts are not the index's: at a count of 0 the step then
   passes as landed, and above 0 it refuses as landed.
2. **A chained frame.** A frame chains where its salts are the index's, its page number is above 0 and its stored sum,
   its bytes 16 to 23, equals the sum continued over its first 8 bytes and its page. The sum starts as the index header's
   sum of the last admitted frame, and at a count of 0 as the log header's own.
3. **A failing frame** is one that does not chain. Behind it a frame chains from its stored sum or from a sum computed
   over it. The computed sums continue the first two sums that the walk held ahead of the failing frame, so two
   neighbouring frames that lost their stored sums still tell what stands behind them.
4. **Whose mark it is.** Where the failing frame holds no mark, the first chained mark behind it is its own commit's.
   Every other chained mark behind a failing frame is a later commit's. Each further failing frame tells its own commit
   anew, by its own mark field.
5. **The told count.** Once, behind the landed checks and under the same transaction, the step reads through its
   connection the root page of `source`, the spool's base and the admitted count of appends; `rewrite` hands `compare` that
   read as a closure. At each chained frame of that root page from the count on, the walk takes the frame's told count and
   keeps *told more*: the greatest told count less the admitted one, never under 0.
6. **What tells nothing:** a failing frame; a page whose first byte is not 10; a page in which a first column's serial
   type is under 12, a second column's is not 1 to 6, or either serial type extends past the declared record header;
   a page in which a cell's stated payload passes what the page holds of it, a length
   takes more than 3 bytes, or a pointer, a header or a field ends past the page; and a page whose sum passes 64 bits. No
   such page fails the step.
7. **The refusal's condition.** The walk refuses the open at a mark behind a failing frame, the failing frame's own mark
   field among them, where told more is above 1. Where it met a failing frame and told more is above 1, it returns the
   refusal ahead of each further piece's read, and at its end for the last piece. A piece of zeros counts as a failing
   frame here. The walk goes on where it met no failing frame, and behind a piece of zeros where told more is at most 1.
   It also keeps one state of the last mark behind the latest failing frame: whether told more was above 0 there, and
   whether the marked frame chained. A mark is judged by that state first and sets it then. Where told more
   was above 0, the open is refused at a later commit's chained mark. Where the marked frame chained too, the open is
   refused at the next frame that chains, with a mark or without one. A failing frame's own mark leads to the first of
   these two refusals alone, so a stale mark in a torn header refuses at a later mark and at no frame ahead of it. A
   failing frame clears the state ahead of the judgment of its own mark, and a piece of zeros clears it too. Told more
   stays behind both. The state is carried across the edges of pieces.

A failed read of a frame answers the system's error at "sync the spool's log", as the step's other failed reads of the
log do. That holds for the piece that would decide a refusal and for each piece ahead of it. A piece behind the deciding
one is not read, so the refusal stands ahead of a failed read there.

A failed read of the three values that ends the step's transaction, as an I/O error does, answers the engine's code at
"empty the spool's log": the step no longer holds the write lock, and it writes nothing without it.

A failed read of the three values that leaves the transaction open refuses the open behind the comparison. The step walks
and compares the log, writes none of it back and syncs nothing. Each refusal of the comparison answers first. Where the
comparison passes, the open answers the engine's code of that read at "empty the spool's log" and runs no checkpoint, so
both files keep their bytes. The step empties no log behind a failed read of the three values. A frame of the positions'
page that was read and does not decode is no failed read: it tells nothing, by point 6, and the open then answers by the
other frames.

A piece of zeros is judged by one comparison and no checksum. Each frame in it has page number 0 and no mark, and behind
three such frames every sum that the walk holds is 0, so the answer is that of the frames read one by one.

## The walk passes a hole of the log

Three cases of the package lay a sparse log at the engine's frame bound, 268,402,654 frames, and open it. The walk read
that hole of about 281 GB piece by piece. In the gate of the tree joined with the default branch each case stood near 10
minutes, against under 0.4 seconds on the default branch, by the lead's reading of 29 December 2026.

- **The rule.** Behind a piece that reads as zeros, `walk` asks the file system for the next offset at or behind the
  piece's end that holds data, by a seek of the kind `SEEK_DATA`. It goes on at the last piece boundary at or below that
  offset. Where the file system answers that no data stands to the file's end, the walk ends as it does behind a last
  piece of zeros. The piece boundaries stay those of point 1, so each piece that holds data is read at the offset and
  with the length it had.
- **The invariant.** A range that the walk passes reads as zeros, since a hole reads as zeros. The walk's state behind
  one piece of zeros and behind any count of them is one value: the one sum of 0 and 0, a failing frame met, no state of
  a last mark, and told more as it stood. So the answer is that of the walk that reads every piece.
- **The way back.** Where the seek fails for another reason, as on a file system that gives no such answer, the walk
  reads the next piece as it did, and asks again behind the next piece of zeros. No failed seek fails the open, and none
  moves a judgment.
- **The descriptor's position.** The seek moves the position of the descriptor that `empty_log` opens for the step. No
  later call reads that position: the step's reads and writes name their offsets, and the rest are the length and the
  sync. The seek in `room` counts from the file's end, on the descriptor that `held_log` opens.
- **The dependency.** The crate `rustix`, version 1.1, joins the spool's crate with its default features off and the
  features `fs` and `std`. Its reason: `rustix::fs::seek` asks for data by a safe call, so the crate keeps
  `#![forbid(unsafe_code)]`. The feature `std` is needed, since without it the crate's own `AsFd` has no form for
  `std::fs::File`. By `cargo tree` it adds two crates to the spool's build on Linux, `rustix` and `linux-raw-sys`; the
  lock file also gains `errno`, which other targets build. `cargo deny check` passes with it: no advisory, and each of the
  three offers Apache-2.0 or MIT.
- **The earlier word.** On 28 December 2026 the lead spoke against a skip by the map of holes, for the first-block test of
  issue 598, since it needs a dependency or an `unsafe` block. For the walk the measurement above replaces that word. The
  first-block test follows by a change of its own.

## The refusal

`OpenError::CommitsBehindFailingFrame` has no field. Its text:

> `whole commits stand in the spool's log behind a frame that fails; copy the data directory aside with the service stopped and run no word on this root`

The step has then written and synced nothing and runs no checkpoint. `open` and `open_sole` answer alike. Both can return
this error before the next commit ends: two appends beyond the admitted count show that the first append's sync completed
even when only part of the second append is present, and so does a frame of the next commit that chains directly behind an
append's chained mark. The refusal
holds no path: C7 of issue 19 and rule 5 of `67-the-spool-takes-six-file-rules.md` stand for it. `tod status` and a start
print the spool's directory ahead of the text, as they do for each refusal of the spool's open, at status 1 with the
reason `spool`. `tod pause`, `tod resume` and `tod cancel` open no spool and end as landed.

## The rustdoc that says less than the rule

The comment check of the builders refused three wordings of the doc line of `CommitsBehindFailingFrame` in
`crates/tod-intake-spool/src/error.rs`, and three each of a doc of `walk`, of `Source` and of the "Errors" part of
`IntakeSpool::open`. By the lead's ruling each keeps its base wording or none, and a ticket of the documents takes them.
Until then these sentences stand in their place, for `open` and `open_sole` alike:

- The variant's line names a failing frame ahead of a later commit's end. The rule is point 7: two appends told beyond
  the admitted ones refuse the open behind a failing frame with no later commit's end. One refuses it at a later
  commit's mark where an ended commit had told it, and at a later commit's first frame where that frame chains behind
  the chained mark of the commit that told it. A later commit that tells no such append refuses nothing by itself.
- The "Errors" part gives each failure outside its five named variants to `Failed`. `CommitsBehindFailingFrame` is a sixth
  variant. Its engine errors at "empty the spool's log" lack the read of the three values, which answers there at once
  where it ended the transaction, and behind a comparison that passes where it left the transaction open.
- The refusal's text says that whole commits stand behind the frame. Issue 587 fixes that text. The open also gives it
  where a part of the next append alone stands behind the damaged one, or a part of the next acknowledgement.
- `Source` has no doc, and that of `walk` says which pieces it skips. Points 1 to 7 say what the walk answers and which
  three values `Source` reads.

## What answers as landed

- a log with no failing frame behind the count;
- a failing frame with nothing chained behind it, or with its own commit's mark alone, where the frames tell at most one
  append beyond the admitted ones;
- later commits that tell no append beyond the admitted prefix: acknowledgements, which the take-in makes again. The
  frames of an append that never ended, in "The limits", are the exception;
- one append told by the last whole commit alone, where no frame chains directly behind that commit's chained mark. "The
  limits" lists the logs in which a damaged frame hides that mark, that count or the frame behind it;
- each landed refusal of a check ahead of the walk. The comparison of the running checksum stands behind the walk, so a
  log that both refuse now answers this refusal.

## Why

The engine reads its log up to the last commit ahead of the first frame that fails. The first-use step compared that
prefix with the index that the same recovery wrote, so it passed, and its checkpoint emptied the log. Each append behind
the failing frame left the served spool at the first word on the root. No line said so, the source held its answer, and
no event was made.

**The ground.** Every append commits at `synchronous=FULL`. The engine syncs its frames at its end, ahead of the next
commit's first write, and that sync covers every frame of the file. An advancing acknowledgement of a handle of the sole
mode that has synced a commit commits at `NORMAL` (entry 420), where the engine syncs no commit. So a power cut can
leave any part of the acknowledgements behind the last append and, inside the next append's sync, that append whole
behind a missing acknowledgement. It leaves no whole commit behind an append that it did not hold whole. The record
store's rule refuses at the first later mark, and here that would refuse those tails. The told count tells the two apart
in each log but those of "The limits": an acknowledgement tells no append beyond the admitted ones, and one append that
nothing follows may be the one in flight. The engine writes a commit's first frame only behind the sync of the append
ahead of it. So a frame that chains directly behind an append's chained mark shows that this append's sync had ended. Two
appends beyond the admitted ones are never both in flight: the first one's
sync ended ahead of the second one's first write, so the first was answered or its answer was due.

**The deployed builds.** Every build deployed today serves a root that this build refuses where the spool alone holds the
appends behind the frame, refuses it by the cursor's line where they were taken in, and empties the log at its first
word. So the copy of the data directory comes ahead of a word of any build. No stored number is raised: a raise is a
commit, which overwrites the frames that the refusal keeps.

## The limits

The counts are of logs laid over a spool's own commits, on a fresh log and on one that started anew behind an earlier
filling. The first count is of the rig of issue 587, which stands outside the repository. The second is of this build. A
changed frame of this build has one page byte or one stored-sum byte changed.

| The log | The answer | The rig | This build |
|---|---|---|---|
| a byte in the last commit's frames, an append | opens without that append | 14 of 14 | 38 of 38 |
| a byte in the frames of the last whole commit, an append, with a part of the next append behind it that holds its frame of the positions' page and not its last frame | refused | not laid | 27 of 27 |
| the same with frames of the next append behind it that end ahead of that frame, the byte in a frame other than the last and that of the positions' page | refused | not laid | 2 of 2 |
| the same tail, the byte in the last frame or in that of the positions' page | opens without the append, which was answered | not laid | 4 of 4 |
| the same append with no whole frame behind it | opens without the append; no read tells it from one in flight | not laid | 6 of 6 |
| the same with a part of an acknowledgement behind it that holds no last frame, the byte in a frame other than the last and that of the positions' page | refused | not laid | 4 of 4 |
| the same tail, the byte in the last frame or in that of the positions' page | opens without the append, which was answered | not laid | 8 of 8 |
| a byte in one frame of an acknowledgement, each frame in turn, a whole append behind it, and such a part of a further acknowledgement | refused | not laid | 12 of 12 |
| a byte in one frame of an append and one in a frame of the one acknowledgement that follows it: the append's last frame or that of the positions' page with each frame of the acknowledgement, or the append's other frame with the acknowledgement's first | opens without the append, which was answered | not laid | 14 of 14 |
| the append's other frame with a later frame of that acknowledgement | refused | not laid | 4 of 4 |
| a byte in one frame of an acknowledgement and one in the first frame of the next one, with a whole append between them | opens without the append, which was answered | not laid | 6 of 6 |
| the same with a later frame of the next acknowledgement | refused | not laid | 12 of 12 |
| the last frame of an append that exactly one acknowledgement follows, its mark field alone zero | opens without the append, which was answered | not laid | 2 of 2 |
| a failing frame in an acknowledgement, with acknowledgements alone between it and the log's last commit, an append | opens without that append | 12 of 12 | 48 of 48 |
| a byte in the frame of the positions' page of an append that exactly one acknowledgement follows | opens without that append | 4 of 4 | 4 of 4 |
| the same frame with three acknowledgements behind it | refused | 4 of 4 | 4 of 4 |
| the last frame of the append ahead of the last, its mark field alone zero | refused | read, not laid | 2 of 2 |
| the last frame of the append two ahead of the last, its mark field alone zero | refused | read, not laid | 2 of 2 |
| a byte in the frame of the positions' page of each of the last 3 appends | opens without all three | read, not laid | 2 of 2 |
| a byte in the last frame or in the frame ahead of it, or the mark field zero, in each of the last 3 appends | refused | read, not laid | 6 of 6 |
| a lost block of 4,096 bytes across the edge between the last two commits, both appends | opens without both | not laid | 296 of 296 |
| the same block between an append and a last acknowledgement | opens without that append. The same holds where the device holds that last acknowledgement whole: with the last frame of the append lost whole, the acknowledgement's first frame does not chain, its mark is its own commit's, and the open passes without that append; with a page byte changed in that last frame the open is refused | not laid | 26 of 26 |
| a changed frame in the log's first commit, a checkpoint having copied every commit but the last one, an append, into `spool.db` | opens without the last append | not laid | 12 of 12 |
| the same frame, a kill inside that checkpoint having left the positions' page copied and the deliveries not | opens, and the deliveries read as damage | not laid | 12 of 12 |
| a changed frame in the log's first commit, and the type or the row count damaged in the positions' page of `spool.db` | refused, by the engine's code at "empty the spool's log" | not laid | 4 of 4 |
| the log's first 4,096 bytes zero | opens without every commit of the log, as the landed step does | read, not laid | 2 of 2 |
| a log cut inside a frame | opens with each commit whole ahead of the cut | read, not laid | 18 of 18 |
| a failing frame among acknowledgements that no append follows | opens with every answered append, the acknowledgements from that frame on gone | 50 of 50 | 36 of 36 |
| in an append in flight, a frame behind its frame of the positions' page whose first 8 or 16 bytes are those of an earlier filling's commit frame | refused, with every answered append ahead of the frame | read, not laid | 4 of 4 |
| the unmarked frames of an append that never ended, in place of the first of three acknowledgements that were written over them | refused, with every answered append ahead of the frame | not laid | 2 of 2 |
| the same with one acknowledgement kept behind the lost one and the next append whole inside its sync | refused, with every answered append ahead of the frame | not laid | 2 of 2 |
| the first of those frames alone, in place of an acknowledgement's first frame, and the next append whole inside its sync | refused, with every answered append ahead of the frame | not laid | 2 of 2 |
| the unmarked frames in place of a whole acknowledgement, one acknowledgement kept behind it, and the first frame alone of the next commit | refused, with every answered append ahead of the frame | not laid | 4 of 4 |
| the first of those frames alone, in place of an acknowledgement's first frame, and the first frame alone of the next commit | refused, with every answered append ahead of the frame | not laid | 4 of 4 |
| the unmarked frames in place of a whole acknowledgement, one acknowledgement kept behind it and nothing more | opens with every answered append | not laid | 2 of 2 |
| the unmarked frames in place of a whole acknowledgement, and the next append whole inside its sync | opens with every answered append | not laid | 2 of 2 |

- The row of a failing frame in an acknowledgement ahead of a last append is a log that no read tells from a power cut
  inside that append's sync. The rig opened 1,054 of 1,054
  such tails, and this build 1,052 of 1,052: each subset of three acknowledgements, each of their frames lost whole or
  in its first 8 bytes, and 1,000 drawn parts of the frames behind the last answered append.
- Where the record store took in the append that an open left out, the cursor's check of entry 369 refuses the root.
- The rig laid 3,262 tails of a power cut among acknowledgements, and this build 1,052. Each opened with every answered
  append. No tail of a kill or of a power cut that the rig laid was refused, 0 of 3,844. Of 1,000 drawn sets of whole
  frames lost from three acknowledgements and an append of several frames in flight, this build refused none.
- The row of a torn header is #577's limit: a failing frame is read by its own header. On a log that started anew this
  build refused 72 of 500 logs in which drawn frames of three acknowledgements and of such an append kept the first 8
  bytes of the earlier filling, and none of 500 on a fresh log. Each lost no answered append. One lost block of 512 bytes
  is enough where it ends inside a frame's header, as it does at frames 41 and 62, counted from 0, and at each 64th
  behind them. Of three such logs, laid over one long append in flight, this build refused the two in which the earlier
  filling's bytes hold a mark and opened the third.
- **An append that never ended.** An append that fails inside its commit leaves its frames in the log with no mark, and
  its frame of the positions' page tells one append more. Another open handle can acknowledge over those frames with no
  sync. A power cut that loses the first such acknowledgement, or its first frame alone, shows the old frames in its
  place. The open is then refused where two marks stand behind that frame with no failing frame between them, the first
  failing frame's own mark among them, whatever commits they end: two acknowledgements, one acknowledgement and the next
  append whole inside its sync, or the rest of the torn acknowledgement and that append. It is also refused where one
  chained mark stands behind that frame with a failing frame between them, and a frame chains directly behind the mark.
  That adds two forms with a torn next commit whose first frame is whole: one acknowledgement kept behind the lost one,
  and the rest of an acknowledgement that lost its first frame alone. Laid outside the repository on 2,336 logs, each
  loss of whole frames over such an append's frames with one to three commits behind it, the walk refused 304, 176 of
  them by this second condition alone. The spool holds every answered
  append in each of these logs. So a tail of acknowledgements with the next append in flight can be refused where the log
  holds such an old frame. The logs are laid from the engine's own frames, and no device laid one. The walk has no sign of
  whose append such a frame tells. The lead ruled on 28 December 2026, on the form with three acknowledgements, that
  this refusal of a spool that holds every answered append stays a stated limit on the closed side, since no answered
  append is lost and the refusal leaves the log and the spool's file as it found them, and it is a named point of the
  lead's question to the decision panel on the form as built.
- **One append told, with no later mark.** A tail that tells one append beyond the admitted ones behind a failing frame,
  with no later commit's mark, opens where no frame chains directly behind that append's chained mark. The append can
  then be the one in flight, and no read tells it from one. Where such a frame chains, the engine wrote it behind the
  append's sync, so the append was answered, and the open is refused.
- **The append's last frame, or its frame of the positions' page, is the damaged one.** With a part of the next commit
  behind it that tells no second append, the open leaves that answered append out. A damaged last frame has no chained
  mark, and a damaged frame of the positions' page tells nothing. So the rule does not catch every torn later commit.
  Nor does it where the next commit's first frame is damaged too. The rows of a part of the next append, of a part of an
  acknowledgement and of the pairs of frames show it.
- **Two appends told as one.** The rule does not refuse each loss of two appends: where the later append's frame of the
  positions' page fails too, the frames tell one append at most. The rows of the lost block between the last two commits
  and of the positions' page of each of the last 3 appends show it.
- **What a chain of sums does not prove.** It proves the order in which the engine wrote the frames. It does not prove
  that a sender read an answer: a frame of the positions' page left by an append that was rolled back can supply told
  more at a later acknowledgement's mark, as in the point on an append that never ended.
- **A failed read of the three values that leaves the transaction open.** Damage in the positions' page of `spool.db` can
  cause it where the engine admitted no frame of the log, and the open is then refused by the engine's code. Where every
  frame of the log is sound the engine reads that page from the log, and the open passed 4 of 4.
- **A checkpoint that ran ahead.** Where the log's first commit holds the failing frame, the count is 0 and the engine
  reads `spool.db` alone, so the admitted count of appends is what an earlier checkpoint copied there. A commit that the
  checkpoint had passed then tells nothing more, and a last append alone behind them passes as one in flight. With one
  commit more behind that append the open refused each such log, 48 of 48. By its code the landed step opens all of them.
  Its two rows in the table above are limits of this change, each at 12 of 12 in this build: a checkpoint that had copied
  every commit but the last append, and a kill inside that checkpoint that left the positions' page copied and the
  deliveries not. The lead ruled so on 28 December 2026. The decision panel read the decline of the review round's finding
  on them: one seat passed it, and one asked that both be stated against item 9 of the ticket, as this point and the table
  do. Both states open the same way on the default branch ahead of this change, and the rule built here changes neither. A
  ticket of its own takes both, and its first row is a kill inside a checkpoint that no reader holds back. Outside these
  two states and the other rows and points of this section, the obligation of item 9 holds as the ticket words it: an open
  empties no log that holds an answered append whole behind a frame that fails.
- **A failing frame in each commit behind an answered append.** Each further failing frame starts its commit anew, so its
  mark ends no later commit. Where a whole acknowledgement stands behind an append whose frame of the positions' page
  fails, tells that append and ends with a chained mark, and the first frame of the next commit fails, the open passes
  and leaves that answered append out. Where the chained frames tell at most one append beyond the admitted ones, the
  open comes up without every append from the first failing frame's commit on, the answered ones among them: where each
  acknowledgement behind the append holds a failing frame, each further append holds one in its frame of the positions'
  page, and the first frame of a commit is the failing one wherever the commit ahead of it told an append and ended with
  a chained mark. The append can be the damaged commit itself, or stand whole behind a damaged
  acknowledgement. One lost block between the last two commits is enough. The rows with one append and its
  acknowledgements are laid; the general form is read from the walk. The step's checkpoint then empties the log where the
  comparison and the rollback pass.
- One run of a rig of files outside the repository, which loses whole frames on commits of three frames: of 18,222 such
  logs this build opened 8,838 without an answered append (8,610 with a failing frame in each commit behind the first,
  126 with one append told and no later mark, 102 with a whole commit that tells one append ahead of a lost first
  frame), in 848 of them with a commit whole on the device behind the last lost frame; of 5,376 logs that hold every
  answered append it refused 304, each in the form of an append that never ended.
- Where the log's first block reads as zeros, or as another filling's whole header, the spool takes the log as empty, as
  it did; that is a ticket of its own across the stores.
- The frames tell nothing where `source` is no single leaf page, as with more sources than one page holds, or where a
  row does not read. The open then answers as the landed step did. Read, not laid.
- A lost block of 4,096 bytes in the last four appends, beside a mark field of zero in the append ahead of the last, left
  out two appends in 12 of 44 logs, and the open refused the other 32.
- A log cut short is a shorter log, and frames that someone forged to the log's salts are refused. The second is read,
  not laid.
- A range of written zeros is read like any other where no refusal is decided ahead of it, and so is a hole on a file
  system that does not answer the seek for data. At the frame bound that is the log's whole length: 144 GB at a page of
  512 bytes, which took 17 seconds in a debug build of the walk without the seek, and 1.1 TB at the spool's own
  page of 4,096 bytes, not laid. The read runs under the step's write lock and the directory's locks. Another open that
  waits for them gives up after 5 seconds with an error at "hold the live spool", and the read goes on. The spool's writes
  start the log anew near 1,000 frames where no reader holds the checkpoint back.
- A compartment's log, the order of the cursor's check and the spool's open, a sync at an acknowledgement's commit, a
  stored mark and a repair are no part of this rule.

## The landed sentences

Each sentence is quoted whole from its entry, with its lines at commit `b33dc966758e`. What holds now is for the spool
alone; for the record store and the blob store each sentence stands as their own entries leave it.

### Entry 349

- Lines 195 to 196: "Every append that the device holds whole, with every frame ahead of it, stands in that prefix." It
  stands, and this entry says the other side: an append that the device holds whole behind a frame that fails stands in
  no such prefix, and the open refuses the log in place of dropping that append, outside "The limits".
- Lines 196 to 197: "An append whose own sync passed is such an append, unless an earlier append's failed sync left
  frames ahead of it off the device." It stands for a device that keeps what it synced. A frame that a device changed
  behind its sync is the case that this entry adds.
- Lines 8 to 10: "Its function `rewrite` reads the page size with `PRAGMA main.page_size`, runs `BEGIN IMMEDIATE` on the
  kept connection, calls the new function `compare`, and runs `ROLLBACK` on every path behind the `BEGIN IMMEDIATE`."
  Now: where the walk is due, `compare` also calls the closure of `rewrite` that reads the root page of `source`, the base
  and the admitted count of appends, by one statement. Where that read fails and ends the transaction, `compare` returns
  the engine's error ahead of its first write. Where it fails and leaves the transaction open, `compare` writes and syncs
  nothing, and `rewrite` returns that error behind the `ROLLBACK` where `compare` passes.
- Lines 29 to 30: "Where every comparison held, the step runs its truncating checkpoint and syncs the emptied log, as
  entries 278 and 295 have them." Now: that holds where the read of the three values passes and the walk refuses nothing
  as well.
- Lines 36 to 39: "A busy `BEGIN IMMEDIATE` answers `Failed` at "empty the spool's log" with code 5, with the spool usable
  and no byte written; an engine error of the page size, of a `BEGIN IMMEDIATE` that is not busy or of the `ROLLBACK`
  answers `Failed` there with the engine's code." Now: so does an engine error of the read of the three values, at once
  where it ended the transaction and otherwise behind a comparison that passes.
- Line 34: "No variant, field or public item is added." Now: `OpenError` has one variant more, with no field.
- Lines 183 to 184: "No frame is checked against the log's chain beside the comparison: no run showed a log that such a
  check would refuse and the comparison pass." Now: the walk checks each frame behind the admitted ones against the
  log's chain, and the logs of "The limits" that it refuses pass the comparison.
- Lines 247 to 255: "The first review added a log whose page of `a`'s first frame differs by one byte behind a whole
  last frame (refused; the later open reads `first` alone), a copied count that a holder's passive checkpoint set equal
  to the admitted count (passed), an index name with a second name and one that is a symbolic link (each refused, then
  the next open runs the step whole), legs of the made index for a header of zeros, an unset initialization byte, a
  header whose own checksum differs, equal copies at a count of 0 whose version word is 3007001 under a checksum over
  that word (refused), a call with no share and a new file at the index's name, and three cases with no stop: the share
  count that the kept connection's open meets, for a first open and for a join; on Linux the entry and the crate's
  descriptor read inside the kept connection's close; and on Linux a second step through the held descriptor beside a
  handle whose lock on the index stays." Now: in the first of those cases the later open is refused by this rule, since
  `b` stands whole behind the changed frame of `a`. That case alone among the landed ones changes.
- Lines 300 to 301: "The step refuses that log: it syncs nothing and runs no checkpoint, and a later open recovers what
  the device holds." Now: where the device lacks a frame and the walk tells an answered append behind it, the later open
  is refused by this rule.
- Lines 335 to 338: "From the checkpoint's first write to `spool.db` to the emptied log's sync, a stop of the process, a
  failed write of `spool.db` or a power loss behind the truncation leaves that log in place, and a later recovery stops at
  that frame; where the checkpoint had written pages of frames behind it, the file can then hold pages that the next
  checkpoint does not bring back to one state." Now: where the walk tells an answered append behind that frame, the later
  open is refused and no next checkpoint runs.

### Entry 420

- Lines 510 to 511: "A power loss before then can remove it whole, the position and the delete together, since they are
  one commit." Now: it can also remove a part of the acknowledgement's frames and leave the next append whole behind
  them. The open passes such a log and serves the earlier acknowledged position without that append, whose sync had not
  ended. Two logs of "The limits" are refused in its place, though the spool holds every answered append in each: a torn
  header over an earlier filling's commit frame, and the frames of an append that never ended under a lost
  acknowledgement.

### Entry 455, ended

- Lines 150 to 153: "The lead ruled on 21 December 2026, behind the outside seat's rows, that the walk stays a measured
  form outside the repository and this state a stated limit, since the fault is one of a single read, the walk refuses
  one sound store beside a live holder that this rule opens, and the walk holds only with the order of the next point."
  Now: a walk of another rule stands in the spool's step, at each count. Outside "The limits" it refuses only where an
  answered append stands behind a failing frame. The sound store beside a live holder still opens, since the walk reads no
  frame where the log header's salts are not the index's. The spool has no form-level raise, so the order of the next
  point does not arise. The state itself is a wrong read by the engine's recovery alone, behind which the log's frames
  chain past the count. This walk passes it where no frame behind them fails or where they tell at most one append more,
  and there it stays a limit. Where they tell two and a frame of an earlier filling stands behind them, the walk refuses.

### Entry 455, widened

- Lines 25 to 27: "A log of fewer than 32 bytes passes with no read. Of a longer log the step reads 32 bytes at offset 0
  by one `read_exact_at`: a header that is not whole answers the refusal, and a whole header passes." Now: a whole header
  whose salts are the index's passes where the read of the three values passes and the walk of the frames behind it
  refuses nothing.
- Line 28: "A failed read of the length or of the header, an early end among them, answers the system's error." Now: so
  does a failed read of a frame behind the count, in each piece up to the one that decides a refusal.
- Lines 41 to 42: "Counted from the code, the cost is a checksum of 24 bytes and, at a count of 0, a read of the log's
  length and, of a log of 32 bytes or more, a read of its 32 bytes." Now: where the log header's salts are the index's,
  the cost also holds one statement that reads the three values and a read of the whole frames behind the count, up to
  the piece that decides a refusal. A frame costs one checksum behind a chained frame, two behind a first failing frame
  and three behind further ones. A piece of
  zeros costs one comparison.
- Lines 51 to 54: "Where the index header passes its checks and holds an `iVersion` of `3_007_000` and an `mxFrame` of 0,
  `compare` returns `Ok(())` for a log shorter than 32 bytes; for a log of at least 32 bytes, it reads the first 32 bytes
  and returns `MISMATCH` where `whole_header` rejects them. At an `mxFrame` above 0, `compare` returns `MISMATCH` before
  `write_all_at` if `whole_header` rejects the log header." Now: at each `mxFrame`, where neither answer is given and the
  salts are equal, `compare` returns `CommitsBehindFailingFrame` before `write_all_at` if `walk` returns `true`.
- Lines 87 to 88: "A first use beside a whole header, or beside a log of fewer than 32 bytes at a count of 0, answers as
  it did." Now: a first use beside a whole header is refused where the walk tells an answered append behind a failing
  frame, and where the read of the three values fails.
- Lines 88 to 89: "No public item, port, error value or step text changes." Now: the spool has one error value more.
- Lines 93 to 94: "At a refusal at a count of 0 the operator removes no log by hand, since the store wrote nothing and the
  log holds its frames." It stands. The advice behind it, to start the service again, is for the refusal of a header: at
  this rule's refusal, at a count of 0 too, the operator copies the data directory and runs no word.
- Line 140: "the pages of the log beyond its header under a wrong read: the volume's own block check; no row." Now: the
  walk checks the frames behind the count by their own sums, so a wrong read that the engine's recovery and the step both
  meet is refused where the walk tells an answered append behind it. A wrong read of an admitted frame by the step alone
  still fails the comparison, and every other wrong read stays with the volume.
- Lines 153 to 158: "The limit holds for a wrong read of the header or of a frame: where a read hands the engine wrong
  bytes for one frame at a start, the engine's admitted count moves only at a commit frame, so it admits the commits that
  end ahead of that frame; the step's comparison of that prefix with the index passes, or, at a count of 0 for a frame of
  the first commit, the step finds the header whole; and the pass empties the log with that frame's commit and every
  later commit in it that the main file does not hold." Now: that holds in "The limits", and where the step's own read of
  the frame is right and the walk refuses nothing. Where the step reads the wrong bytes too, the walk meets the failing
  frame, and no checkpoint runs where it tells an answered append behind it.
- Lines 200 to 202: "What holds now is one rule: at a count of 0 the step reads the log's length and, of a log of 32
  bytes or more, its header, requires it whole and writes nothing; at a count above 0 it writes the header back only
  where it is whole; no step writes the stored checksum." Now: at each count, where the log header's salts are the
  index's, the step also walks the frames behind the count, and at a count above 0 it writes the header back only where
  the read of the three values passes and the walk refuses nothing.
- Lines 244 to 246, on lines 17 to 18 of entry 349: "Now: where that count is 0, it reads the log's length and, of a log
  of 32 bytes or more, its header, refuses a header that is not whole and writes nothing of the log." Now: it also reads
  the log's frames where the header's salts are the index's, and refuses where the walk tells an answered append behind a
  failing frame.
- Lines 247 to 248, on lines 80 to 81 of entry 349: "Now: at a count of 0 the step requires a whole header of a log of
  32 bytes or more, and nothing else of the log." Now: it also requires that the walk tells no answered append behind a
  failing frame.
- Lines 251 to 252, on line 271 of entry 349: "Now: the second of those sentences reads the log's length and header at a
  count of 0, and three landed cases of the spool move by it." Now: that sentence also reads the log's frames where the
  header's salts are the index's, and the later open of the landed case named above moves by it, at a count of 0.
- Lines 253 to 254, on line 288 of entry 349: "Now: where the engine admitted no frame the step reads the log's length
  and, of a log of 32 bytes or more, its header." Now: where the header's salts are the index's it also reads the log's
  whole frames, from the first one.
- Lines 256 to 258, on line 325 of entry 349: "Now: closed: the step reads the log's length and header, requires the
  header whole and writes none of the log, and the engine admits none of its frames." It stands: the index holds other
  salts, so the walk reads no frame.
- Lines 261 to 263, on line 355 of entry 349: "Now: such a stale index file passes the step where the log is shorter than
  32 bytes or its header is whole, and the step reads the log's length and header." Now: where that file holds the log
  header's salts, the step also walks the log's frames from the first one and can refuse.
- Lines 276 to 277, on lines 21 to 22 of entry 349: "Now: where they are equal and the header is whole it writes the
  header back and starts that checksum; where the header is not whole it refuses and writes nothing." Now: it writes the
  header back where the read of the three values passes and the walk refuses nothing as well.
