# Each part of the burst's span has a name and a size, and no tried cut is kept
Area: Measures

Ticket 758 follows the burst pair up, by R10 of the specification #213. It attributes the span of `burst_intake` and
`oldest_pending_age` at `09fe431d6` and tries the largest parts that the workspace's code could take away. No cut is kept,
so no line of code changes and the pair reads `owed` as before. Terms B1 to B8, the three bounds and the rule for close are
those of #213 and of `224-the-burst-pair-s-derived-limit-is-18-synced-commits.md`.

This entry replaces, with readings taken behind the batch of payloads, the compiled statements and the unsynced
acknowledgement:

- in `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`, the Size column of the table under "The burst pair's
  readings and the terms that remain" for B2, B3, B5, B6 and B7, whose times were read at `ee1c63a`;
- in `420-the-spool-s-acknowledgement-commits-with-no-sync-of-its-own.md`, "Every other term reads as the table of entry 226
  has it", for the same terms. Its table of sync calls stands: the tip makes the same 246 in the span, by file and by call.

Entry 226 removed B1 and entry 420 removed B4. No gain is claimed for either here.

## How it was read

Every time below comes from a quiet bench host of #213's hardware class. **The whole** is the span of the gate's own binary
with no instrument, 11 runs: 491.5 ms at the median (490.2 to 492.3). **The parts** come from 11 runs of a program outside
the repository, in turns with the whole. It calls `burst::drive` over the same adapters on the same volume. One monotonic
clock marks each port call, each `COMMIT`, each checkpoint and each system call by its file, and the thread's processor time
is read at each phase's edge. Each moment belongs to the innermost phase alone, and the wait of a sync owns the writes ahead
of it. The parts sum to 500.2 ms, 1.8 percent over the whole, and hold the instrument's own calls. Where the processor's clock
counted its own call past the wall, the wall stands.

## The ledger

| Phase | Count | Wall, ms (least to greatest) | Processor | Waiting | Term |
|---|---|---|---|---|---|
| First use of a compartment's file | 4 files, 48 sync calls | 51.2 (50.6 to 51.3) | 5.0 | 46.1 | B6 |
| Payload batch: statements | 88 batches, 7,592 probes and writes | 11.1 (11.0 to 11.1) | 11.1 | 0 | B7 |
| Payload batch: frames and sync | 88 commits, 4,072 frames, 92 log syncs, each grows its log | 196.1 (195.3 to 196.9) | 9.4 | 186.7 | B2, B3, B5, B8 |
| Record commit: statements | 96 commits, 1,920 inserts | 11.5 (11.4 to 11.8) | 11.5 | 0 | B7 |
| Record commit: frames and sync | 96 commits, 1,558 frames, 97 log syncs, 62 grow the log | 194.0 (192.5 to 195.0) | 7.1 | 187.0 | B2, B3, B5, B8 |
| Checkpoint: record store | 1 | 5.6 (5.5 to 5.7) | 0.7 | 5.0 | B6 |
| Checkpoint: spool | 1 | 9.1 (8.7 to 9.8) | 0.6 | 8.5 | B6 |
| Acknowledgement: statements | 96 calls, 88 that write | 3.9 (3.8 to 3.9) | 3.9 | 0 | B7 |
| Acknowledgement: frames with no sync | 88 commits | 3.5 (3.4 to 3.5) | 2.8 | 0.7 | B7 |
| Spool: read | 96 | 2.7 (2.6 to 2.7) | 2.7 | 0 | B7 |
| Blob store: read of a repeat's payload | 302 | 2.5 (2.5 to 2.6) | 2.5 | 0 | B7 |
| Record store: lookup by delivery | 2,222 | 5.0 (4.9 to 5.0) | 5.0 | 0 | B7 |
| Record store: cursor and clock | 289 | 1.0 (1.0 to 1.0) | 1.0 | 0 | B7 |
| Outside the stores: kernel, driver, instrument | | 3.1 (3.1 to 3.2) | 2.2 | 1.0 | B7 |
| No name | | 0 | | | |

In each chunk that stores events the payloads' sync stands ahead of the record's, and the acknowledgement's commit, which
makes no sync, behind it. The span runs 15,248 statements, 7.9 for each stored event, and compiles 1,910.

## The price of a wait, and the terms

Pairs of writes on the same volume in the same hour, 240 of each, mean in ms. A commit here is the bytes of a payload batch
(23.7 kB) or of a record commit (66 kB), written frame by frame and then synced.

| Write, then sync | Payload batch | Record commit |
|---|---|---|
| One block of 4 KiB written over | 0.91 | 0.93 |
| The commit's blocks written over: the step is B3 | 1.12 | 1.47 |
| The commit's blocks where the file grows: the step is B2 | 2.16 | 2.58 |
| The same log where it grows by 1 MiB of zeros at a time, their writing counted | 1.24 | 1.67 |

Each step times its count, scaled to its phase's wall (by 0.99 and 0.92), gives the first three rows below. Inside the span
the record log's growing syncs read 0.78 ms over its others, so its part of B2 is 49 ms by the span and 63 by the pairs.

| Term | Size at the tip | Word and what it waits on |
|---|---|---|
| B2. A sync that grows its log | 158 ms: 95 in the four compartments' logs, 63 in the record store's | `owed`; the two cuts below, and a load that feels them |
| B3. More than one block a commit | 67 ms: 19 in the payload batches, 48 in the record commits | `owed`; a layout step |
| B5 with B8. One sync a commit at one block's price | 166 ms for 189 syncs, 16 ms of it for the 18 necessary commits | B5 `owed`, ruling 8; B8 `infeasible`, a factor of 1.035 in #213 |
| B6. First use and checkpoints in the span | 66 ms: 51 and 15 | `owed`; ruling 7 keeps both where they are |
| B7. The processor's share outside the commits | 44 ms, 11 of them a batch's statements | `owed`; no single cut of it is known that reaches the gate's band |

Of a record commit's 16.2 frames, 4.6 belong to the index `record_delivery`, 4.3 to the table `record`, 3.0 to
`record_pending_source`, 2.4 to the key's index, 1 to `meta` and 0.9 to the file's first page. Of a batch's 46.3 frames of
512-byte pages, 25.4 belong to the table, 19.9 to the hash's index and 1 to the first page.

**B5's worth, for a ruling.** Ten chunks of the same writes, 30 rounds each, took 46.4 ms with every sync, 26.5 with the
record log's last sync alone and 8.2 with each log's last sync alone, where the logs grow. Written over they took 29.6, 16.6
and 6.0. The quartiles stand within 12 percent of each mean. So the 87 record syncs beyond one for each call are worth
168 ms at the span's own share of growing syncs, 126 if none grew and 193 if each did. The 79 payload syncs beyond one for
each call are worth 161 ms, and 93 if none grew. Both hold the growth that B2 counts.

## The cuts that were tried

Each is a scratch patch on `09fe431d6`. The counts come from its own timeline, and the sizes from the prices above. No line
of code changed, so the ledger of the head is the base's.

| Cut | Its count | Its size in the span | Why it is not kept |
|---|---|---|---|
| B2: a compartment's log grows by 1 MiB of zeros at a time, which the commit's own sync covers | the four logs' growing syncs, 92 to 4 | 84 ms, 17 percent | by the code the bench alone sees it, as said below |
| B2: the record store's log, the same way | its growing syncs, 62 to 3 | 52 ms, 11 percent | the same |
| B7: a batch checks each row once, behind its last write, or behind the write that fails | probes, 5,672 to 3,840 | 1.7 ms, 0.3 percent | under the gate's band of 2.0 percent |

**Landed cases pin what each patch moves,** and ticket 758 moves no pinned case. As written, the first turns 26 of the blob
store's 420 cases red, most of them on where a log ends. The second turns 7 of the record store's 569 red, on where the log
ends and on the index's descriptors, of which it holds one more. The third turns 1 of the 420 red: a batch then writes the
rows behind one whose check fails. Each of the cases passes on the base.

Two parts were left untried. The read of a repeat's payload compiles its text at each of 302 uses, 1.1 ms, by
`408-the-three-stores-keep-their-statements-compiled.md`. B3 asks for a layout step.

**What the service feels.** Each post waits for its own synced append to the spool, and the producer's one handle takes the
appends one at a time. At the price of one block the burst's 2,560 appends take 2.3 s at the least, while the whole span
takes 0.49 s. So the time from the first post to the last event in the record store is the time of the posts, and a cut of
the span has next to nothing of it to take. Ticket 758 keeps no cut that the bench alone sees. A load would feel the two
cuts of B2 where many posts are appended under one sync, or where the take-in lags behind the spool.

**Owed by the bench host:** the three cuts' readings by the gate's own binaries, `oldest_pending_age` at the base, and the
service's burst at the base and under both cuts of B2, behind a start, with the logs in use and behind a long pass of a
compartment's log. That reading can refute the paragraph above, which rests on the code and the prices and leaves out what
the syncs of several logs cost each other on one volume.

## The distance

The base reads 3,906.5 events/s, and the derived limit of 240,484 is 61.6 times that. Ticket 758 gives the age as 0.476 s at
`9c3cd5d3`, 59.5 times its limit of 0.008 s. Close would be 216,436 events/s or more and 0.0088 s or less. The two cuts of
B2 would take the span to about 356 ms, still 45 times the limit, and the stair of 18 would take it to about 162 ms.
