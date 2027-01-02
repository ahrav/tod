# Recovery's item is timed term by term, and the table lands alone: no cut that was tried reached the gate's band
Area: Measures

This entry replaces the list under "The terms of recovery that remain, each `owed` but the last, with their sizes from
the specification's term table" in `225-the-compiled-in-engine-is-built-to-call-fdatasync.md`: RT1, RT2, RT4, RT5 and
RT6 stand here with sizes read at `1fd68c28`. Every other line of that entry stands. The limit, the stair and the rule
for close are those of `224-recovery-s-derived-limit-is-384-synced-commits.md` and
`224-a-derived-limit-stands-beside-each-hardware-measure-close-is.md`. This entry changes no code. Seven changes were
tried in a scratch build, none of them saved there what the measure gate's band asks, and none was taken to the gate.

## How it was read

The span is the driver's: 6 pages of due tasks, and for each of 384 items one claim, one `wake_context` and one parking
step. Every time below was read on 2 January 2027 on a quiet host of the hardware class at `1fd68c28`. The whole comes
from the plain bench, built as the gate builds it. The parts come from a scratch build of the same tree, in runs that
alternate with the plain ones. It marks each entry to and exit from a phase and each sync on one monotonic clock, gives
each moment to the innermost phase, and reads the thread's processor time at the same marks; the rest of the wall time
is waiting. Ten runs mark the phases and the syncs alone, and ten more also each system call, statement and decoded row.
A figure is the sum over the drain divided by 384: the median of the ten runs, with the least and the greatest.

## The ledger of an item, in microseconds

| Phase | Term | Phases marked: processor | Phases marked: waiting | Calls marked: processor | Calls marked: waiting | Syncs of the span | Frames of the span | Bytes written in the span | Statements an item | Rows an item |
|---|---|---|---|---|---|---|---|---|---|---|
| The page of due tasks | RT5 | 1.0 (1.0 to 1.1) | 0 | 1.1 (1.1 to 1.2) | 0 | 0 | 0 | 0 | 0.05 | 1 |
| A claim's reads | RT5 | 7.4 (7.4 to 7.5) | 0 | 11.4 (11.4 to 11.8) | 0 | 0 | 0 | 0 | 3 | 1 |
| A claim's checks | RT5 | 1.9 (1.9 to 2.0) | 0.1 | 1.9 (1.9 to 2.0) | 0 | 0 | 0 | 0 | 0 | 0 |
| A claim's commit | RT2, RT4, RT5, RT6 | 29.6 (28.7 to 30.4) | 907.8 (902.7 to 910.7) | 36.8 (36.3 to 39.5) | 907.1 (903.5 to 937.2) | 389 | 1,101 | 4,536,280 | 9 | 0 |
| A context's reads | RT5 | 22.3 (22.2 to 22.5) | 0 | 33.2 (32.9 to 34.2) | 0 | 0 | 0 | 0 | 7 | 5 |
| A context's checks | RT5 | 3.4 (3.3 to 3.4) | 0.1 | 3.4 (3.3 to 3.5) | 0.1 | 0 | 0 | 0 | 0 | 0 |
| A step's reads | RT5 | 15.6 (15.5 to 15.7) | 0 | 25.0 (24.8 to 25.5) | 0 | 0 | 0 | 0 | 6 | 2 |
| A step's checks | RT5 | 4.1 (3.9 to 4.2) | 0.1 | 4.0 (3.9 to 4.3) | 0 | 0 | 0 | 0 | 0 | 0 |
| A step's commit | RT2, RT5, RT6 | 63.3 (59.4 to 65.9) | 1,272.9 (1,269.1 to 1,276.5) | 80.7 (78.9 to 86.7) | 1,275.3 (1,273.4 to 1,294.1) | 384 | 4,302 | 17,724,240 | 11 | 1 |
| A checkpoint | RT4 | 2.8 (2.4 to 3.1) | 40.8 (39.5 to 41.7) | 3.4 (3.2 to 4.3) | 41.1 (40.7 to 42.6) | 10 | 0 | 974,848 | 0.04 | 0 |
| The driver | none | 1.6 (1.6 to 1.7) | 0 | 1.6 (1.6 to 1.8) | 0 | 0 | 0 | 0 | 1/384 | 0 |

The counts are those of the runs with the calls marked; two of the ten printed them and agree. One run with the phases
marked printed its syncs, the same 389, 384 and 10. A 0 under waiting is a reading of -0.2 to 0.0. A commit's row holds
the looks under the write lock. The claims' 389 syncs are 384 commits and the header of a log that restarts behind each
of 5 checkpoints. A frame is a page of 4,096 bytes with a header of 24, and a restarted log has one of 32, so the
claims' bytes are 1,101 x 4,120 + 5 x 32. A checkpoint's bytes are 238 pages of the main file.

The rows sum to 2,374.7 (2,365.4 to 2,383.0) with the phases marked and to 2,427.8 (2,422.9 to 2,469.2) with the calls
marked. The plain bench reads 2,344.7 microseconds an item, 426.50 items a second (421.26 to 427.61, ten runs), so the
sums stand 1.3 and 3.5 percent above the whole, the cost of the marks. The first run with the calls marked, at 2,450.2
an item, gives each wait by call and file. All but 0.06 of each commit's wait is in the log's syncs. A checkpoint waits
42.55: 29.40 in 5 syncs of the main file, 13.14 where that file's length is set, and 0.00 in 5 syncs of the log.

## The terms

- **RT1, one sync a claim, is worth 0.886 ms of an item's 2.346 ms.** It stands beside the ledger and is no row of it.
  RT6 and RT2 hold the wait of the claim's sync too, so RT1 overlaps them and is added to neither. A scratch build
  leaves out the syncs of the span's 384 claims, by a switch that its code sets on those claims alone: a whole run then
  makes 1,345 `fdatasync` calls, where the same build with every commit synced makes 1,729. No trace here splits the
  span's syncs by phase or compares the order of the writes. Over 20 paired blocks an item takes 0.886 ms less at the
  median (0.851 to 0.894), and the drain reads 684.39 items a second (668.97 to 687.87) where every commit synced reads
  426.21 (424.92 to 428.93). The figure is an estimate: it holds the longer wait of each step's sync, which then owns
  the claim's frames too, and no write that another rule for the fencing token may add. The term reads `owed` and waits
  on that token, given under `ask:c24-fencing-token-restart`.
- **The two commits of an item wait 2.18 ms together, and that is read.** Three runs with the calls marked printed their
  syncs grouped by frames. The 768 commits of such a run wait 2,175.6 microseconds of an item in their syncs (2,172.7 to
  2,198.7), without its own five header syncs, which wait 9.4 to 9.5 and belong to RT4. What RT6 and RT2 each hold of
  that is an estimate: one block's wait was read behind the runs by a program of its own, and not inside a commit.
- **RT6, one durable write at a time, is 1.79 ms by that estimate, 1.13 ms of it above the stair.** One overwritten 4
  KiB block with its `fdatasync` waits 0.897 ms at the mean on the same volume (median 0.907, 192 syncs between writes
  of other sizes), which is 1,115 a second. Two such waits are 76 percent of an item and 2.7 times the 0.667 ms of two
  writes at the provisioned 3,000 a second, which the stair allows. Unbroken runs of 2,000 syncs on a second host of the
  class read 0.871 ms at the median, and 0.870 to 0.881 with the same block again, with half a block or with a pause of
  up to 1 ms between two syncs; they are of that host's volume and enter no sum here. The wait is one call of the engine
  on one block, so no change of the workspace's code is known that removes it.
- **Why one block waits so long is question Q1 of the specification, which stays open.** Rung 3 of its ladder read the
  same operation at 0.334 ms, rung 2 a direct write on the bench's volume at 0.355 and rung 1 one on a spare volume at
  0.860, each at the median. RT6's factor there, 1.035, is 3,000 over rung 3's rate of 2,898 a second, and it keeps its
  word `infeasible` for its day. From median to median two waits are 1.15 ms longer now. No run explains that, and the
  1.13 ms above the stair read `owed` until Q1 is answered. Writes of 16 and 64 KiB read near on both days, 0.962 and
  1.373 ms then and 0.990 and 1.331 now, but by two methods, direct writes then (rung 2) and overwrites with `fdatasync`
  now, so they do not show that small writes alone slowed. With 0.334 ms put in for one block, which tries the split and
  is no reading, RT6 would be 0.67 ms, what the stair allows, and RT2 1.51.
- **RT2, many pages for few bytes, is 0.38 ms of an item by the same estimate:** the commits' wait of each of the three
  runs less two waits of one block, 382.4 microseconds (379.5 to 405.5). Over claims and steps together a commit waits
  about 45 microseconds longer for each frame more; that line mixes two kinds of commit, so it gives no saving of a
  frame left out. An item writes 57,970 bytes to the log in 14.07 frames, 2.87 in its claim and 11.20 in its step. The
  least claim writes 2 frames and the least step 10. Each of a run's last three items logs a frame for each of these
  pages, which only a checkpoint writes to the main file. Its claim logs page 13 of `record_claimable_from` and 96 of
  `record`. Its step logs 3 of `record_pending_source`, 11 of `record_pending_event_task`, 13 of
  `record_claimable_from`, 41, 73 and 96 of `record`, 100 of `record_wait_task`, 138 of `record_open_wait_task`, 140 of
  `sqlite_autoindex_record_1` and 153 of `record_open_wait_deadline`. Each holds one row or one index entry that the
  commit changes. By the code no put of the span writes an unchanged index entry: the one that stays, an event's
  `delivery`, is left out of the put's statement. So the part of the term that entry 225 gave to such a put is empty. Of
  the 333 frames of claims and 462 of steps above the least counts, one is the `meta` page, which the first claim alone
  writes. The cause of the others is unread. The term reads `owed` and waits on the page size of new record stores
  (Q15).
- **RT4, checkpoints inside the span, is 0.06 ms of an item:** in the first run with the calls marked its checkpoints
  take 3.19 on the processor and wait 42.55, and its five header syncs wait 9.39: 55.1 microseconds. Ruling 7 of the
  specification keeps it, and it reads `owed`.
- **RT5, the processor's share, is 0.15 ms of an item:** with the phases marked, the processor's time of every row but
  the checkpoint's and the driver's, 153.0 - 2.8 - 1.6 = 148.6 microseconds, with 36 statements and 10 decoded rows. The
  drain's handles keep their data statements since ticket #408; a read or a commit that quarantines a handle of the
  record store clears them. The term reads `owed` with the candidates below, and no ticket takes it.

## The candidates of RT5, tried and not kept

Seven candidates ran in one scratch build, each behind a switch of its own and then all at once, in nine rounds on the
same host. A round ran each switch and none, each round one switch further on. A saving is the time an item with none
less that with the switch, in microseconds: the median of the nine paired rounds, with the least and the greatest.

| Candidate | The count of an item that moved | Saving on the processor | Saving of wall time |
|---|---|---|---|
| The clock mark's raise, left out where the `meta` row that the same transaction has read holds the mark | statements, 36.1 to 34.1 | 1.0 (-1.7 to 2.4) | -1.4 (-14.4 to 7.9) |
| The count of the log's frames behind a commit, by a kept statement | its prepares, 2 to 0; the engine compiles this pragma again at each use of the kept statement | -1.4 (-2.4 to 1.2) | 0.3 (-12.2 to 19.4) |
| `BEGIN IMMEDIATE` and `COMMIT`, by kept statements | their compiles, 4 to 0 | 1.1 (-3.7 to 2.5) | 0.8 (-17.4 to 17.9) |
| The values of a put, bound by place and not by name | look-ups of a name, 84 to 0 | 1.6 (-1.7 to 3.3) | 1.8 (-9.2 to 22.9) |
| One read transaction for a verb's reads ahead of its look, and one for the look | lock calls, 44.2 to 22.2; statements, 36.1 to 46.1 | 1.9 (1.6 to 4.9) | 4.5 (-15.0 to 15.0) |
| The statement of an indexed read, from a fixed text and not built at each call | texts built, 3 to 0 | 0.3 (-2.4 to 2.5) | 1.3 (-16.5 to 23.7) |
| The look behind a context, by the rows' versions with no body read | decoded rows, 10.0 to 8.0 | 0.9 (-5.6 to 3.6) | -0.2 (-8.3 to 20.2) |
| All seven at once | statements, 36.1 to 44.1; lock calls, 44.2 to 22.2; decoded rows, 10.0 to 8.0 | 6.7 (6.5 to 7.9) | 9.9 (-9.2 to 17.1) |

The gate's band of 2.0 percent is on the rate, so it asks a saving of 46.0 microseconds of an item. The greatest wall
saving of one switch in any of these nine rounds is 23.7, a reading of the scratch build and no bound on what the gate
would read. The compiles, the prepares, the look-ups and the texts are counted in the code; the other counts were read.
The print of all seven reads 48.1 statements, since the build counts a kept `BEGIN IMMEDIATE` or `COMMIT` twice. Each
row that a verb decodes a second time is a look of its own: a context reads its task and its scope again to find a move
behind its first read, a step's fence reads the task under the write lock, and a step looks for a completion ahead of
its commit and behind it. RT1 and RT4 were not changed, and RT2 offered no candidate.

## The distance

The derived limit of 3,000 items a second stands 7.03 times above the reading of 426.50, and the stair of 1,500, one
sync for a claim and one for a step, 3.52 times. Recovery reads `owed`. Close would be 2,700 or more. Without the
claim's sync the drain would still stand 4.38 times under the limit.

## The limits of this evidence

The times are one day's on one host and one volume of the hardware class, RT6's second host apart. They are of
`1fd68c28`. At `c204cda0d` the timed path calls another function to compare the fence and passes a settlement one more
argument, with the same statements, writes and syncs by the code, and nothing was timed again. Whether a wait follows
the place of a file on the volume is unread. The numbers and owners of the pages and the `fdatasync` calls of a whole
run come from another host with the same counts of the span, the owners read behind the drain. No service run stands
here, since no change was kept. A store on a moving clock writes its `meta` page too, in each commit that raises the
mark; the bench does so once.
