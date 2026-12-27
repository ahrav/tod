# An open of the record store refuses a log with later commits behind a failing frame
Area: SQLite record store

An open of the record store refuses a log in which a later commit stands behind a frame that fails, and the log and
the main file keep their bytes. This entry widens the first-use step of
`347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md` and
`455-the-first-use-step-requires-a-whole-log-header-at-each-count.md` for the record store alone. It ends one sentence
of entry 455 and widens others of both, each quoted whole under "The landed sentences". Every other line of the two
entries stands, and no sentence of entries 482 and 493 changes: `read_pair` keeps its rules and its order. The spool's
and the blob store's steps stay as landed.

The code is `inspect` and `later_commit` of `crates/tod-store-sqlite/src/lib.rs`. `compare` calls `inspect` ahead of its
first write of the log.

## The rule

The count is the admitted frame count of the engine's index header. A mark is a frame's size field, its bytes 4 to 7,
above 0; the engine writes it in a commit's last frame alone. The live end is the last frame of the log's present
filling.

1. Under the step's `BEGIN IMMEDIATE`, behind the checks of the index header, of the log's length and of the log's
   header, and ahead of the step's first write of the log, the step reads the log's whole frames from the count to the
   file's end, in pieces of whole frames of at most 1 MiB. It reads none where the log header's salts are not the
   index's: at a count of 0 the step then passes as landed, and above 0 it refuses as landed.
2. A frame chains where its salts are the index's, its page number is above 0 and its stored sum, its bytes 16 to 23,
   equals the sum continued over its first 8 bytes and its page, in the log header's byte order. The sum starts as the
   index header's sum of the last admitted frame, and at a count of 0 as the log header's own sum.
3. A frame that does not chain is a failing frame. Up to the first one the walk judges nothing. Behind a failing frame
   the walk holds two sums, the frame's stored sum and the sum computed over it, and the next frame chains from
   either. A chained frame leaves its stored sum as both.
4. Where the failing frame holds no mark, the first chained mark behind it is its own commit's. Every other chained
   mark is a later commit's, and the first of them refuses the open. Each further failing frame starts anew, by its
   own mark.
5. A failed read of a frame answers the system's error at "sync the store's log", as the step's other failed reads of
   the log do.

The refusal is `OpenError::CommitsBehindFailingFrame`, which holds the log's path. Its text, with the path for
`<log>`:

> `<log>: whole commits stand in this log behind a frame that fails; copy the data directory aside with the service stopped and run no word on this root`

At the refusal the step has written and synced nothing and runs no pass. `open`, `open_as_found` and `from_connection`
answer it alike, so a start and each word of an operator on a stopped root do.

**A pending layout step at the present form level.** `validate` calls `inspect` alone under a write lock of its own,
ahead of `migrate`, and writes and syncs nothing. A layout step is a commit, and its frames would overwrite the frames
that a refusal keeps. Each refusal of `inspect` then comes ahead of the step. Of the present steps this road takes a
store of layout 1 at form level 3, which no landed build wrote, and a later layout step would take it too.

**What the variant tells a caller.** `log` is the store file's path with `-wal` behind it: the canonical path from
`open` and `open_as_found`, and the engine's own name for the main file from `from_connection`. The refusal reports a
pattern of marks and proves no lost commit. It promises the bytes of the log and of the main file. The engine's
recovery rebuilds the index at the connection's first read. `settle` runs no cleanup of an empty log behind this
refusal, as behind "compare the log with the engine's index".

## What answers as landed

- a log with no failing frame behind the count;
- a failing frame with nothing chained behind it, or with its own commit's mark alone;
- frames under other salts behind the live end, an earlier filling among them;
- a log header that is not whole, a cut log, and other salts in the header at a count above 0: the landed refusals,
  each with no frame walked and nothing written. By the rule of entry 455 a header of 32 zero bytes is whole, since
  the checksum of zeros is zero: that log opens, as "The limits" says;
- a count of 0 beside an index under other salts.

## Two choices inside the rule

**The header is judged first.** Where the log's header is not whole, or at a count above 0 holds other salts, and a
later commit also stands behind a failing frame, the step answers "compare the log with the engine's index". The walk
takes the byte order and the salts from that header, so its verdict rests on a whole one.

**The sum computed over a second failing frame continues the first one's stored sum.** Behind two neighbouring failing
frames there are two sums to continue. A frame whose page or mark changed keeps the stored sum from which its writer
went on, so the walk continues that one. Where both frames lost their stored sums, the next frame fails too and starts
the walk anew from its own, so a sole later commit is not told. "The limits" holds the counts.

## Why

The engine reads its log up to the last commit ahead of the first frame that fails. The first-use step compared that
prefix with the index that the same recovery wrote, so it passed, and its pass copied the prefix and truncated the
log. Every commit behind the failing frame left the served store at the first word on the root, and no line said so.

**Why a tail holds no later mark.** Under `synchronous=FULL` the engine syncs each commit's frames at the commit's
end, ahead of the next commit's first write, and writes the mark in the commit's last frame alone. So behind a frame
that a kill or a power cut left failing stand frames of the one commit in flight and no later commit's mark, outside the
two torn headers that "The limits" names. A log
that starts anew takes a new first salt, so an earlier filling never chains.

**Why the open side reads as stale frames.** Two commits whose syncs failed leave two runs behind the live end, each
with the log's salts and each ending in its own mark. "Why a broken checksum silences `tail`" of entry 482 gives the
reason for one such run, and its case A14 lays two. The engine never counted them. The first frame of each run fails,
since it continues a frame that a later commit overwrote, and the run's mark is its own. A torn header that keeps the
overwritten frame's stored sum is the exception that "The limits" names. A damaged log can hold the
same shape: where each of the last commits holds a failing frame ahead of its mark, or where the last frame of the
commit ahead of the last lost its mark, no mark tells an answered commit from a stale run. The step opens both. A rule
that refused that shape would refuse a sound store at every start.

**Why no stored number is raised.** Every build that opens a store at this form level and lacks this rule serves a
root that this rule refuses, without the commits behind the failing frame, and empties the log at its first word. A
stored number cannot say so to such a build: a raise is a commit, and a commit on such a root overwrites the frames
that the refusal keeps. So on a suspected root the copy of the data directory comes ahead of a word of any build.

## The limits

The counts are of logs laid outside the repository over a store's own commits, on a fresh log and on one that started
anew. The first count is of the rig of issue 577, and the second is of this build.

| The log | The answer | The rig | This build |
|---|---|---|---|
| a page byte in a frame of the last commit | opens without that commit | 14 of 14 | 71 of 71 |
| a stored-sum byte in a frame of the last commit | opens without that commit | not laid | 71 of 71 |
| a lost block across the edge ahead of the last commit | opens without the last 2 commits | 30 of 30, each ahead of a last commit of one frame | 84 of 84 |
| in the last commit, a frame ahead of its last whose first 8 or 16 bytes are those of an earlier filling's commit frame | refused, with no later commit behind | 37 of 37, 24 of them over a made header | 42 of 42 |
| in the last commit, a frame ahead of its last with a mark set | refused, with no later commit behind | 4 of 4 | 50 of 50 |
| in the last commit, a frame ahead of its last with ones to its header's byte 8 or 16 | refused, with no later commit behind | 8 of 8 | 100 of 100 |
| the last frame of the commit ahead of the last, its mark field alone zero | opens without the last 2 commits | 6 of 6 | 21 of 21 |
| that frame under a lost block to its byte 8 or 16 | opens without the last 2 or 3 commits | 20 of 20 | 24 and 18 of 42 |
| that frame's whole header lost under a block | opens without the last 2 or 3 commits | 20 of 20 | 24 and 18 of 42 |
| that frame under a block lost from its byte 8 or 16 on | opens without the last 2 commits | not laid | 42 of 42 |
| a stored-sum byte in that frame and in the frame ahead of it | opens without the last 2 or 3 commits | not laid | 12 and 9 of 21 |
| a failing frame ahead of the mark of each of the last 2 commits | opens without both | read, not laid | 9 of 9 |
| a failing frame ahead of the mark of each of the last 3 commits | opens without all three | read, not laid | 3 of 3 |
| a log cut at a byte | opens with each commit whole ahead of the cut | 10 of 10 | 252 of 252 |
| the log's first 32 or 4,096 bytes zero | opens without every commit of the log, as the landed step does | not laid | 42 of 42 |
| the log's first block lost on a log that started anew, so that the earlier filling's whole header stands, and the log cut at the live end | opens with each update of the present filling gone, as the landed step does | not laid | 8 of 8 |
| that log with the earlier filling still behind the live end | refused, since the earlier filling's marks chain | not laid | 8 of 8 |

Over the three rows of a lost mark the rig opened 24 of 46 logs with 2 answered commits gone, the last one whole among
them, and 22 with 3 gone, where the block starts in the commit ahead of that frame's.

- A power cut inside a commit on a log that started anew can leave the fourth row's frame, whose first 8 or 16 bytes
  are the earlier filling's and whose rest is new. The open then refuses a store that lost no answered commit. With
  the commit's last frame off the device the same log opens, 42 of 42 of this build.
- The same refusal needs no earlier filling: a commit whose sync failed leaves a marked frame under the log's own
  salts, and a power cut inside a longer commit over it can keep that frame's first 8 or 16 bytes. Read, not laid.
- The mirror is refused too. A commit whose sync failed can leave a run of frames under the log's own salts, not an
  earlier filling under other salts, that is longer than the next commit and ends in a mark. A power cut inside that
  shorter commit can leave its last frame with its own first 8 or 16 header bytes, its mark among them, ahead of the
  stale stored sum, where the header crosses a block's edge at its byte 8 or 16. The frame fails and holds a mark. Where
  the stale frames behind it chain from its stored sum to their own mark, the open refuses. No answered commit is lost.
  Read, not laid.
- A log whose header is all zero holds no chained frame in the two logs of that row. The engine admits nothing and its
  index holds zero salts, which equal the header's, so the walk reads each whole frame. Each fails by its salts, or, as
  the first frame of a log whose first 4,096 bytes are zero, by its page number of 0. So no mark chains behind a failing
  frame. The first-use step emptied such a log ahead of this entry too. A refusal of that header is a rule of its own,
  put to the lead with the draft.
- An earlier filling's header is whole, and the engine takes its index's salts from it. Each frame of the present
  filling then reads as a frame under other salts, and none chains. The two rows lay it over earlier fillings of commits
  of one frame and of large notes. Where the first frame of the earlier filling still sums, the engine can admit it, and
  the pass then copies its page into the main file: read, not laid. A rule that tells the fillings apart is a rule of
  its own, put to the lead with round 1 of the review.
- A refusal is no proof of a lost commit. Frames behind the live end that someone forged to the log's salts are
  refused. A connection that a caller opened with `psow=0` pads a commit with marked frames. Both are read, not laid.
- A wrong read by the engine's recovery alone, the step's read right, passes: the walk finds no later commit's mark
  behind a failing frame. The limit of entry 455 stands for that state. Read, not laid.
- What an operator does with a refused root beyond the copy, a stored mark and a repair are no part of this rule.

## The landed sentences

Each sentence is quoted whole from its entry, with its lines at commit `062425cc389a`. What holds now is for the
record store alone; for the spool and the blob store each sentence stands as it is.

### Entry 347

- Line 206: "Every commit that the device holds whole, with every frame ahead of it, stands in that prefix." It
  stands, and this entry says the other side: a commit that the device holds whole behind a frame that fails stands in
  no such prefix, and the open refuses the log in place of dropping that commit, outside "The limits".
- Line 416, in the row on limit 8 of the `293` entry: "The step refuses that log: it syncs nothing and runs no pass,
  and a later start recovers what the device holds." Now: where the device lacks a frame of a commit whose sync failed
  and holds later commits whole behind it, the later start is refused by this rule.
- Lines 580 to 583: "A refused call that passes the index, length and salts checks does the passing call's read,
  checksum and write-back of the admitted range under the write lock, with no sync and no pass, so its cost stays
  under a passing call's; a refusal ahead of the salts check writes nothing, and a retry over an unchanged log and
  index does the same work over the same pages." Now: a call that the walk refuses passes those three checks too, and
  it reads frames behind the count alone and writes nothing.

### Entry 36

- `36-create-apart-from-open-the-check-order-one-reason-for-a-dama.md`, line 28: "No variant holds a path or the
  engine's message text." Now: one variant, `CommitsBehindFailingFrame`, holds the log's path, and its `Display` and
  `Debug` text print it, since an operator has to keep that file ahead of another open. C7 of issue 19 is narrowed for
  this one value and for the lines that print it. Every other variant holds no path, and no variant holds the engine's
  message text.

### Entry 429

- Lines 92 to 94, and again at lines 183 to 185: "A cause can hold the path of a main file under the root that the
  operator gave, the words of an error kind, and an adapter's own words: a variant's name with its numbers, a sentence,
  or a step with its class and code." Now: the record store's words for this refusal also hold the path of its log.
- Lines 185 to 186: "The port error's text of `pause` and `resume` holds the adapter's own words and no path, payload
  byte or engine message." It stands: this refusal is the open's, ahead of each call of the port.

### Entry 455, ended

- Lines 150 to 153: "The lead ruled on 21 December 2026, behind the outside seat's rows, that the walk stays a
  measured form outside the repository and this state a stated limit, since the fault is one of a single read, the
  walk refuses one sound store beside a live holder that this rule opens, and the walk holds only with the order of
  the next point." Now: a walk of another rule stands in the record store's step, at each count. It refuses only at a
  later commit's mark behind a failing frame. The sound store beside a live holder still opens, since the walk reads
  no frame where the log header's salts are not the index's. The step runs ahead of a raise's commit since #528. The
  state itself, a wrong read by the engine's recovery alone, passes this walk and stays a limit.

### Entry 455, widened

- Lines 21 to 22: "At a count above 0, behind the salts' comparison and ahead of the step's first write of the log,
  the step refuses a header that is not whole." Now: `compare` refuses it ahead of the salts' comparison and of the
  walk, with the same answer.
- Lines 22 to 24: "In the record store that place is `rewrite_prefix`, which answers `Ok(None)` as it does for other
  salts, and `compare` turns that into the refusal; in the spool and the blob store it is `compare`." Now: in the
  record store `compare` judges the header too, ahead of the walk, and `rewrite_prefix` judges it again ahead of its
  first write.
- Lines 26 to 27: "Of a longer log the step reads 32 bytes at offset 0 by one `read_exact_at`: a header that is not
  whole answers the refusal, and a whole header passes." Now: a whole header whose salts are the index's passes where
  the walk of the frames behind it finds no later commit's mark behind a failing frame.
- Lines 41 to 42: "Counted from the code, the cost is a checksum of 24 bytes and, at a count of 0, a read of the log's
  length and, of a log of 32 bytes or more, a read of its 32 bytes." Now: the cost also holds, at a count above 0, one
  more read of the header and its checksum. Where the log header's salts are the index's, it also holds a read of the
  whole frames behind the count, in pieces of at most 1 MiB. Their number follows the file's length, and a log that
  started anew keeps its earlier filling there. The read ends behind the piece that holds the mark that refuses, or at
  the last whole frame where none refuses. A chained frame costs one checksum or two, a failing frame under the log's
  salts with a page number above 0 two, and a frame with page number 0 or under other salts one.
- Lines 87 to 88: "A first use beside a whole header, or beside a log of fewer than 32 bytes at a count of 0, answers
  as it did." Now: a first use beside a whole header is refused where the walk finds a later commit's mark behind a
  failing frame.
- Line 140: "the pages of the log beyond its header under a wrong read: the volume's own block check; no row."
  Now: the walk checks the frames behind the count by their own sums, so a wrong read that the engine's recovery and
  the step both meet is refused where a later commit's mark stands behind it. Every other wrong read stays with the
  volume.
- Lines 153 to 158: "The limit holds for a wrong read of the header or of a frame: where a read hands the engine wrong
  bytes for one frame at a start, the engine's admitted count moves only at a commit frame, so it admits the commits
  that end ahead of that frame; the step's comparison of that prefix with the index passes, or, at a count of 0 for a
  frame of the first commit, the step finds the header whole; and the pass empties the log with that frame's commit
  and every later commit in it that the main file does not hold." Now: that holds where the step's own read of the
  frame is right. Where the step reads the wrong bytes too, from the page cache or from the device, the walk meets the
  failing frame and refuses at a later commit's mark, and no pass runs.
- Lines 200 to 202: "What holds now is one rule: at a count of 0 the step reads the log's length and, of a log of 32
  bytes or more, its header, requires it whole and writes nothing; at a count above 0 it writes the header back only
  where it is whole; no step writes the stored checksum." Now: at each count, where the log header's salts are the
  index's, the step also walks the frames behind the count. At a count above 0 it writes the header back only where the
  header is whole, its salts are the index's and the walk refuses nothing. Under other salts the step reads no frame:
  a count of 0 passes, and a count above 0 is refused as landed.
- Lines 208 to 209, on line 34 of entry 347: "Now: where the admitted count is 0, the step reads the log's length and,
  of a log of 32 bytes or more, its header; it refuses a header that is not whole, and writes none of the log." Now:
  it also reads the log's frames where the header's salts are the index's, and refuses at a later commit's mark behind
  a failing frame.
- Lines 211 to 213, on lines 95 to 97 of entry 347: "Now: at a count of 0 the comparison reads the log's length and,
  of a log of 32 bytes or more, its header, which it requires whole; then the step goes on to its pass, which copies
  no frame." Now: where the log header's salts are the index's, the walk stands between the header's check and
  the pass.
- Lines 215 to 217, on lines 123 to 124 of entry 347: "Now: at that file's count of 0 the comparison reads the log's
  length and requires a whole header of a log of 32 bytes or more." Now: where that file holds the log header's salts,
  the comparison also walks the log's frames.
- Lines 219 to 221, on line 293 of entry 347: "Now: closed: the step reads the log's length and header, requires the
  header whole and writes none of the log; a log that keeps its old whole header passes, and the engine admits none of
  its frames." It stands: the index holds other salts, so the walk reads no frame.
- Lines 223 to 224, on lines 376 to 377 of entry 347: "Now: under an older header with a count of 0 the step reads the
  log's length and header and requires the header whole." Now: where the older header holds the log's salts, the walk
  also reads the log's frames from the first one. Frames that all chain hold no failing frame, so it passes them.
- Lines 268 to 270, on lines 37 to 39 of entry 347: "Now: where they are equal and the header is whole it writes the
  header back and starts the running checksum over the header's first 24 bytes; where they differ or the header is not
  whole it refuses and writes nothing." Now: it writes the header back where the walk refuses nothing as well.
