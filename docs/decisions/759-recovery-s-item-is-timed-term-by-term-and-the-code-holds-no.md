# Recovery's item is timed term by term, and the code holds no cut that the gate can read
Area: Measures

This entry replaces the list under "The terms of recovery that remain, each `owed` but the last, with their sizes from
the specification's term table" in `225-the-compiled-in-engine-is-built-to-call-fdatasync.md`: RT1, RT2, RT4, RT5 and
RT6 stand here with sizes read at `1fd68c28`. Every other line of that entry stands. The limit, the stair and the rule
for close are those of `224-recovery-s-derived-limit-is-384-synced-commits.md` and
`224-a-derived-limit-stands-beside-each-hardware-measure-close-is.md`. This entry changes no code: no change that was
tried passes the measure gate's band, so the ledger at the head is the ledger at the base.

## How it was read

The span is the driver's: 6 pages of due tasks, and for each of 384 items one claim, one `wake_context` and one parking
step. Every time below was read on 2 January 2027 on one quiet host of the hardware class at `1fd68c28`. The whole
comes from the plain bench, built as the gate builds it. The parts come from a scratch build of the same tree, in runs
that alternate with the plain ones. It marks each entry to and exit from a phase and each sync on one monotonic clock,
gives each moment to the innermost phase, and reads the thread's processor time at the same marks; the rest of the wall
time is waiting. A figure is the sum over the drain divided by 384: the median of ten runs, with the least and the
greatest. The counts come from ten more runs that also mark each system call, each statement and each decoded row, and
every run that was compared reads the same counts.

## The ledger of an item, in microseconds

| Phase | Term | On the processor | Waiting | Syncs | Frames | Bytes written | Statements | Rows |
|---|---|---|---|---|---|---|---|---|
| The page of due tasks | RT5 | 1.0 (1.0 to 1.1) | 0 | 0 | 0 | 0 | 0.05 | 1 |
| A claim's reads | RT5 | 7.4 (7.4 to 7.5) | 0 | 0 | 0 | 0 | 3 | 1 |
| A claim's checks | RT5 | 1.9 (1.9 to 2.0) | 0.1 | 0 | 0 | 0 | 0 | 0 |
| A claim's commit | RT2, RT5, RT6 | 29.6 (28.7 to 30.4) | 907.8 (902.7 to 910.7) | 389 | 1,101 | 4,536,280 | 9 | 0 |
| A context's reads | RT5 | 22.3 (22.2 to 22.5) | 0 | 0 | 0 | 0 | 7 | 5 |
| A context's checks | RT5 | 3.4 (3.3 to 3.4) | 0.1 | 0 | 0 | 0 | 0 | 0 |
| A step's reads | RT5 | 15.6 (15.5 to 15.7) | 0 | 0 | 0 | 0 | 6 | 2 |
| A step's checks | RT5 | 4.1 (3.9 to 4.2) | 0.1 | 0 | 0 | 0 | 0 | 0 |
| A step's commit | RT2, RT5, RT6 | 63.3 (59.4 to 65.9) | 1,272.9 (1,269.1 to 1,276.5) | 384 | 4,302 | 17,724,240 | 11 | 1 |
| A checkpoint | RT4 | 2.8 (2.4 to 3.1) | 40.8 (39.5 to 41.7) | 10 | 0 | 974,848 | 0.04 | 0 |
| The driver | none | 1.6 (1.6 to 1.7) | 0 | 0 | 0 | 0 | 0 | 0 |

Syncs, frames and bytes are those of the span, and statements and rows those of an item. A commit's row holds the looks
under the write lock, and its wait is that of its sync, which owns the writes ahead of it. The claims' 389 syncs are 384
commits and the header of a log that restarts behind each of 5 checkpoints. A checkpoint's bytes are 238 pages of the
main file. Each moment has a phase, so no row stands without a name.

The rows sum to 2,374.7 (2,365.4 to 2,383.0). The plain bench reads 2,344.7 microseconds an item, 426.50 items a second
(421.26 to 427.61, ten runs), so the sum stands 1.3 percent above the whole, which holds the cost of the marks.

## The terms

- **RT1, one sync a claim, is worth 0.886 ms of an item's 2.346 ms.** It stands beside the ledger and is no row of it. A
  scratch build ran the same drain with the syncs of the 384 steps alone: the same writes in the same order, 1,345
  `fdatasync` calls in a whole run where all syncs make 1,729. Over 20 paired blocks an item takes 0.886 ms less at the
  median (0.851 to 0.894), and the drain reads 684.39 items a second (668.97 to 687.87) where all syncs read 426.21
  (424.92 to 428.93). The figure is an estimate: it holds the longer wait of each step's sync, which then owns the
  claim's frames too, and no write that another rule for the fencing token may add. The term reads `owed` and waits on
  that token, given under `ask:c24-fencing-token-restart`.
- **RT6, one durable write at a time, is the largest term.** One overwritten 4 KiB block with its `fdatasync` waits
  0.897 ms at the mean on the same volume (median 0.907, 192 syncs between writes of other sizes). Two such waits are
  1.79 ms of an item, 76 percent of it. The specification's rung 3 read 0.334 ms for that write and put the term at a
  factor of 1.035 over the provisioned rate; this volume stands at a factor of 2.7. The wait is one call of the engine
  on one block, so no change of the workspace's code is known that removes it. The factor of 1.035 reads `infeasible`
  as before. Why one such write takes 0.33 ms on one day and 0.9 ms on another is question Q1 of the specification, and
  the bench's reading now moves with it, which is the condition under which that question is taken up.
- **RT2, many pages for few bytes, is 0.38 ms of an item:** what the two commits' waits hold above two waits of one
  block. Over the 768 commits of a run the wait grows by about 45 microseconds for each frame of 4 KiB. An item writes
  57,970 bytes to the log in 14.07 frames, 2.87 in its claim and 11.20 in its step. The least claim writes 2 frames and
  the least step 10, and by the pages' owners behind the last three items each of those holds one row or one index entry
  that the commit changes: in the claim the task and its `claimable_from`; in the step the event, the task, the wait and
  the wait's entry in the key index, the two index entries that the event leaves, the one that the task leaves and the
  three that the wait gains. The rest are pages that split, merge or pass an entry to a neighbour. So no put writes an
  unchanged index entry here, and the part of the term that entry 225 gave to such a put is empty. The term reads
  `owed` and waits on the page size of new record stores (Q15).
- **RT4, checkpoints inside the span, is 0.05 ms of an item:** the checkpoint's row, and 5 header syncs of a restarted
  log, 0.009 ms. Ruling 7 of the specification keeps it, and it reads `owed`.
- **RT5, the processor's share, is 0.15 ms of an item,** 6 percent of it, with 36 statements and 10 decoded rows. Each
  handle keeps its data statements since ticket #408. It reads `owed` with the candidates below, and no ticket takes it.

## The candidates of RT5, tried and not kept

Seven candidates ran in one scratch build, each behind a switch of its own and then all at once. The count of each moved
as its change says. The times wait for a run on a host of the hardware class and are added here when it stands.

| Candidate | What an item makes less of |
|---|---|
| The clock mark's raise, left out where the `meta` row that the same transaction has read holds the mark | 36.1 statements become 34.1 |
| The count of the log's frames behind a commit, by a kept statement | 2 compiles become 0 |
| `BEGIN IMMEDIATE` and `COMMIT`, by kept statements | 4 compiles become 0 |
| The values of a put, bound by place and not by name | 84 look-ups of a name become 0 |
| One read transaction for a verb's reads ahead of its look, and one for the look | 44.2 lock calls become 22.2, and 10 statements that open and end the transactions come in |
| The statement of an indexed read, from a fixed text and not built at each call | 3 texts built become 0 |
| The look behind a context, by the rows' versions with no body read | 10.0 decoded rows become 8.0 |
| All seven at once | each count above, together |

The gate's band of 2.0 percent is 47 microseconds of an item. The reads of a claim, a context and a step together take
45.3 on the processor, so even a build that made none of them would read inside the band. Each row that a verb decodes a
second time is a look of its own: a context reads its task and its scope again to find a move behind its first read, a
step's fence reads the task under the write lock, and a step looks for a completion ahead of its commit and behind it.
RT1 and RT4 were not changed, and RT2 offered no candidate.

## The distance

The derived limit of 3,000 items a second stands 7.03 times above the reading of 426.50, and the stair of 1,500, one
sync for a claim and one for a step, 3.52 times. Recovery reads `owed`. Close would be 2,700 or more. Without the
claim's sync the drain would still stand 4.38 times under the limit.

## The limits of this evidence

The times are one day's on one host and one volume of the hardware class. The mean of a one-block write comes from a
program of its own behind the runs, in one file, so the split of a wait between RT2 and RT6 holds the spread of both
readings. A line fitted over the 768 commits puts a commit of one frame at 0.82 ms, which would give RT2 0.54 ms and
RT6 1.64. Whether the wait follows the place of a file on the volume is unread. The owners of the pages were read
behind the drain. No service run stands here: no change was kept, so nothing was to be judged by one. A store on a
moving clock writes its `meta` page too, in each commit that raises the clock mark, which the bench does once.
