# Recovery's item is timed term by term, and the code holds no cut that the gate can read
Area: Measures

This entry replaces the list under "The terms of recovery that remain, each `owed` but the last, with their sizes from
the specification's term table" in `225-the-compiled-in-engine-is-built-to-call-fdatasync.md`: RT1, RT2, RT4, RT5 and
RT6 stand here with sizes read at `1fd68c28`. Every other line of that entry stands. The limit, the stair and the rule
for close are those of `224-recovery-s-derived-limit-is-384-synced-commits.md` and
`224-a-derived-limit-stands-beside-each-hardware-measure-close-is.md`. This entry changes no code: no change that was
tried saves what the measure gate's band asks.

## How it was read

The span is the driver's: 6 pages of due tasks, and for each of 384 items one claim, one `wake_context` and one parking
step. Every time below was read on 2 January 2027 on a quiet host of the hardware class at `1fd68c28`. The whole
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
| A claim's commit | RT2, RT4, RT5, RT6 | 29.6 (28.7 to 30.4) | 907.8 (902.7 to 910.7) | 389 | 1,101 | 4,536,280 | 9 | 0 |
| A context's reads | RT5 | 22.3 (22.2 to 22.5) | 0 | 0 | 0 | 0 | 7 | 5 |
| A context's checks | RT5 | 3.4 (3.3 to 3.4) | 0.1 | 0 | 0 | 0 | 0 | 0 |
| A step's reads | RT5 | 15.6 (15.5 to 15.7) | 0 | 0 | 0 | 0 | 6 | 2 |
| A step's checks | RT5 | 4.1 (3.9 to 4.2) | 0.1 | 0 | 0 | 0 | 0 | 0 |
| A step's commit | RT2, RT5, RT6 | 63.3 (59.4 to 65.9) | 1,272.9 (1,269.1 to 1,276.5) | 384 | 4,302 | 17,724,240 | 11 | 1 |
| A checkpoint | RT4 | 2.8 (2.4 to 3.1) | 40.8 (39.5 to 41.7) | 10 | 0 | 974,848 | 0.04 | 0 |
| The driver | none | 1.6 (1.6 to 1.7) | 0 | 0 | 0 | 0 | 1/384 | 0 |

Syncs, frames and bytes are those of the span, and statements and rows those of an item. A 0 under "Waiting" is a
reading of -0.2 to 0.0. A commit's row holds the looks under the write lock. The claims' 389 syncs are 384 commits and
the header of a log that restarts behind each of 5 checkpoints; those five wait 9.4 of the row's 907.8, by three of the
runs that mark each call, and belong to RT4. A checkpoint's bytes are 238 pages of the main file.

The times of the table and its counts come from different runs. The first run that marks each call gives both on one
timeline, by file, at 2,450.2 an item. There a claim's commit waits 914.08, of it 914.02 in the log's 389 syncs, and a
step's 1,294.08, of it 1,294.02 in the log's 384. A checkpoint waits 42.55: 29.40 in 5 syncs of the main file, 13.14
where that file's length is set, and 0.00 in 5 syncs of the log.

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
  1.79 ms of an item, 76 percent of it, and a factor of 2.7 over the provisioned rate. Unbroken runs of 2,000 syncs on a
  second host of the class read 0.871 ms at the median, and 0.870 to 0.881 with the same block again, with half a block
  or with a pause of up to 1 ms between two syncs. The wait is one call of the engine on one block, so no change of the
  workspace's code is known that removes it.
- **The split between RT6 and RT2 rests on question Q1 of the specification, which stays open.** Its rungs read one
  4 KiB write at 0.334 and 0.355 ms on the bench's volume and at 0.860 on a spare one, and it put RT6 at a factor of
  1.035 from the first, which keeps its word `infeasible` for its day. Two waits of today stand 1.13 ms above two of
  0.334 ms. No run explains that difference, and it reads `owed` until Q1 is answered. Longer writes read alike on both
  days, at the median: 16 KiB at 0.962 ms then and 0.990 now, 64 KiB at 1.373 and 1.331 (direct writes then, overwrites
  with `fdatasync` now). A claim's commit touches 3 blocks or more and a step's 11 or more, so the gap of one block need
  not show in their waits. It moves their split: with 0.334 ms for one block the same waits would give RT6 0.67 ms and
  RT2 1.50.
- **RT2, many pages for few bytes, is 0.38 ms of an item at today's wait of one block:** the two commits' waits without
  the five header syncs, less two such waits, 907.8 + 1,272.9 - 9.4 - 2 x 896.6 = 378.1 microseconds. Over the 768
  commits of a run the wait grows by about 45 microseconds for each frame of 4 KiB. An item writes 57,970 bytes to the
  log in 14.07 frames, 2.87 in its claim and 11.20 in its step. The least claim writes 2 frames and the least step 10.
  Each of the last three items of a run writes these pages of the main file. Its claim writes page 13 of
  `record_claimable_from` and 96 of `record`. Its step writes 3 of `record_pending_source`, 11 of
  `record_pending_event_task`, 13 of `record_claimable_from`, 41, 73 and 96 of `record`, 100 of `record_wait_task`, 138
  of `record_open_wait_task`, 140 of `sqlite_autoindex_record_1` and 153 of `record_open_wait_deadline`. Each holds one
  row or one index entry that the commit changes, so no put there writes an unchanged index entry, and the part of the
  term that entry 225 gave to such a put is empty. Of the 333 frames of claims and 462 of steps above the least counts,
  one is the `meta` page, which the first claim alone writes. The cause of the others is unread. The term reads `owed`
  and waits on the page size of new record stores (Q15).
- **RT4, checkpoints inside the span, is 0.05 ms of an item:** the checkpoint's row and the five header syncs, 2.8 +
  40.8 + 9.4 = 53.0 microseconds. Ruling 7 of the specification keeps it, and it reads `owed`.
- **RT5, the processor's share, is 0.15 ms of an item:** the processor's time of every row but the checkpoint's and the
  driver's, 153.0 - 2.8 - 1.6 = 148.6 microseconds, with 36 statements and 10 decoded rows. Each handle keeps its data
  statements since ticket #408. It reads `owed` with the candidates below, and no ticket takes it.

## The candidates of RT5, tried and not kept

Seven candidates ran in one scratch build, each behind a switch of its own and then all at once, in nine rounds on the
same host. A round ran each switch and none. A saving is the time an item with none less that with the switch, in
microseconds: the median of the nine paired rounds, with the least and the greatest.

| Candidate | The count of an item that moved | Saving on the processor | Saving of wall time |
|---|---|---|---|
| The clock mark's raise, left out where the `meta` row that the same transaction has read holds the mark | statements, 36.1 to 34.1 | 1.0 (-1.7 to 2.4) | -1.4 (-14.4 to 7.9) |
| The count of the log's frames behind a commit, by a kept statement | its compiles, 2 to 0 | -1.4 (-2.4 to 1.2) | 0.3 (-12.2 to 19.4) |
| `BEGIN IMMEDIATE` and `COMMIT`, by kept statements | their compiles, 4 to 0 | 1.1 (-3.7 to 2.5) | 0.8 (-17.4 to 17.9) |
| The values of a put, bound by place and not by name | look-ups of a name, 84 to 0 | 1.6 (-1.7 to 3.3) | 1.8 (-9.2 to 22.9) |
| One read transaction for a verb's reads ahead of its look, and one for the look | lock calls, 44.2 to 22.2; statements, 36.1 to 46.1 | 1.9 (1.6 to 4.9) | 4.5 (-15.0 to 15.0) |
| The statement of an indexed read, from a fixed text and not built at each call | texts built, 3 to 0 | 0.3 (-2.4 to 2.5) | 1.3 (-16.5 to 23.7) |
| The look behind a context, by the rows' versions with no body read | decoded rows, 10.0 to 8.0 | 0.9 (-5.6 to 3.6) | -0.2 (-8.3 to 20.2) |
| All seven at once | statements, 36.1 to 44.1; lock calls, 44.2 to 22.2; decoded rows, 10.0 to 8.0 | 6.7 (6.5 to 7.9) | 9.9 (-9.2 to 17.1) |

The gate's band of 2.0 percent is on the rate, so it asks a saving of 46.0 microseconds of an item. The greatest wall
saving of a switch in any round is 23.7. The compiles, the look-ups and the texts are counted in the code; the other
counts were read. The print of all seven reads 48.1 statements, since the scratch build counts a kept `BEGIN IMMEDIATE`
or `COMMIT` twice, 4 an item. Each row that a verb decodes a second time is a look of its own: a context reads its task
and its scope again to find a move behind its first read, a step's fence reads the task under the write lock, and a step
looks for a completion ahead of its commit and behind it. RT1 and RT4 were not changed, and RT2 offered no candidate.

## The distance

The derived limit of 3,000 items a second stands 7.03 times above the reading of 426.50, and the stair of 1,500, one
sync for a claim and one for a step, 3.52 times. Recovery reads `owed`. Close would be 2,700 or more. Without the
claim's sync the drain would still stand 4.38 times under the limit.

## The limits of this evidence

The times are one day's on one host and one volume of the hardware class, RT6's second host apart. The mean of a
one-block write comes from a program of its own behind the runs, in one file, so the split of a wait between RT2 and
RT6 holds the spread of both readings. A line fitted over the 768 commits puts a commit of one frame at 0.82 ms, which
would give RT2 0.53 ms and RT6 1.64. Whether the wait follows the place of a file on the volume is unread. The numbers
and owners of the pages come from a run on another host with the same counts, the owners read behind the drain. No
service run stands here, since no change was kept. A store on a moving clock writes its `meta` page too, in each commit
that raises the mark; the bench does so once.
