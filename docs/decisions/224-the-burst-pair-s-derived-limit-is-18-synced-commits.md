# The burst pair's derived limit is 18 synced commits
Area: Measures

This entry applies "A derived limit stands beside each hardware measure; close is within 10 percent, and a term
reads owed or infeasible" (`224-a-derived-limit-stands-beside-each-hardware-measure-close-is.md`) to the burst
pair, `burst_intake` and `oldest_pending_age`, from the section "Subject 1: the burst pair" of the
specification #213. A rung is a row of that specification's ladder table and B1 to B8 are its terms of this
subject; this entry holds neither table. The derived limit below is the rule entry's derived limit and no measured
limit of the build plan's sealed segments. The burst pair reads `owed`.

## What bounds it

The resource that bounds the burst pair is the volume's provisioned operations and throughput: 3,000 operations a
second and 131,072,000 bytes a second (125 MiB/s), on a host of the hardware class.

## The span and its counts

Both measures read one run of the burst driver. Its span holds nine `intake` calls over 8 sources: 2,560
deliveries, of which 1,920 are stored as events and 640 are repeats. The workload and the nine calls are those of
`crates/tod/src/burst.rs`: `burst::Workload::new` at seed 0, then one call for source 0 with `max` 30 and one call
for each of the eight sources with `max` at `usize::MAX`. A chunk takes at most `COMMIT_BOUND` deliveries, 30
(`crates/tod-core/src/ports/intake.rs`), and the chunk's step in `crates/tod-kernel/src/intake/mod.rs` puts the
payload of each new delivery in the blob store, commits the chunk's new events with the cursor, and acknowledges.
So the span holds 96 chunks: 88 that take deliveries and 8 empty ones that end the eight unbounded calls, each one
record commit. `burst_intake` is 1,920 over the span. `oldest_pending_age` is what the bench reads: the store's
time after the last `intake` less the least `oldest_pending_at` of the eight sources' answers, in whole
milliseconds. The specification's sentence for it, "the span less its first 40 syncs", describes the traced span
at `ee1c63a` and `140dd3a`.

From the code and a system-call trace at `ee1c63a`, and the same at `140dd3a`, the span makes 1,920 blob puts, 96
record commits and 88 acknowledgements that write, each one synced transaction: 2,104 synced commits. It makes
2,184 `fsync` calls: those 2,104, 24 for 8 checkpoints and 56 for the first use of the four compartment files. It
writes 29,090,312 bytes, including 1,046,464 bytes of payloads and record bodies across the 96 chunks:

733,504 + 305,280 + 7,680 = 1,046,464

The first figure is the payload bytes, the second the event bodies' bytes and the third the cursor bodies' bytes.
The payload bytes are those of the workload that the burst driver builds at seed 0, and the bodies' bytes are those
of the records' stored form, each as counted at `140dd3a`; no file holds them as constants. Tickets #190 and #206
have since landed on the default branch. Each lengthens every stored event, #206 by 7 bytes, so at the default
branch the event bodies hold more bytes than this entry counts, and each figure of this entry that rests on them
differs. The count of synced commits stays.

## The limit and the stair

**The necessary count, 18 synced commits,** is admitted by the build plan's statements alone: a call's payloads and
events are durable before its acknowledgement ("A source cursor advances only after durable intake"), and no
sentence counts syncs or sets a chunk's size. That leaves one payload sync and one record sync for each of the nine
calls. Stepping down to it changes the record store port's durability sentence and three published sentences on one
commit and one acknowledgement a chunk, and no ruling admits that change.

**The stair beside the limit is 184 synced commits.** The build plan's "Every trigger is stored before it is
acknowledged" asks nothing of the acknowledgement's own durability, and #53 has "an acknowledgement lost to a kill
is made again", so the spool's acknowledgement may commit with no sync of its own; that step is ruled as ruling 5
of the specification #213, given there with seven conditions, and its ticket follows PR2 of the specification. The
stair above it, 272, is admitted by the published durable points of #53, word for word, "(3) It puts the payload
of each new delivery id in the blob store, synced. (4) It commits the chunk's new events with the cursor": a batch
put gives a chunk's new payloads one blob transaction and one sync, which PR2 of the specification builds. The
span's 2,104 synced commits are admitted by every port as it stands.

## The three bounds

- **Physical lower bound:** in the 18-write model the payloads and events account for 1,038,784 bytes, plus the
  nine final cursor bodies, one per call. A call can commit its final cursor with its events before acknowledging;
  the other 87 cursor versions in the trace need no durable write. This entry's numbers give the total with all 96
  traced cursor bodies, 1,046,464 bytes, and no total with the nine alone, whose encoded size was not counted
  apart: that total stands above 1,038,784 bytes and under 1,046,464. For age, exclude the first call's payload
  write. Even the full traced body count takes only 0.42 ms at the host's 2,500 MB/s ceiling to network volumes.
- **Derived limit:** specification #213 uses the traced 7,680 cursor bytes in its provisioned-rate calculation.
  Its figures of 240,484 events/s and 0.008 s are conditional on that byte count; the published total does not
  give the encoded size of the nine final cursors separately. By this entry's own model of 18 commits the
  necessary bytes hold the nine final cursors alone, so by the rule's definition the rate's limit stands higher
  than the stated one, and the age's lower, each by under one percent, and a reading within a factor of two of the
  stated limit is judged against a limit recomputed from the encoded size of those nine cursors. The 18 operations
  at 3,000 a second take 6.0 ms.
  At 131,072,000 bytes a second, 1,046,464 bytes take 7.98 ms, so throughput binds:
  1,920 x 131,072,000 / 1,046,464 = 240,484.
  In that calculation the age covers 17 operations and 1,036,358 bytes after subtracting the first call's 26
  payloads (10,106 bytes). The modeled 7.91 ms rounds to 0.008 s. The store's clock counts whole milliseconds and
  the bench subtracts two of its readings: the same interval can read 7 or 8 ms. At rung 5 the in-memory path takes
  less than the volume time. The model assumes each call reads its deliveries before its first record commit and
  all four compartment files are durable before the span. The same
  arithmetic gives 1,920 x 3,000 / 184 = 31,304 events/s at the stair of 184, where the 184 operations bind, and
  21,176 events/s at 272.
- **Best measured implementation:** among measured forms with the blob store, the record store and the spool on
  disk, the fastest was the form at 272 synced commits that syncs each written blob log once before the chunk's
  record commit: a reading of 2,105 events/s and 0.890 s, as "The readings" below gives it. It is evidence of the
  size of term B1 and no design.

## The readings

Each reading stood on a host of the hardware class.

- The bench: `burst_intake` 533.91 events/s and `oldest_pending_age` 3.529 s, the median of five runs at seed 0 at
  `ee1c63a`.
- Rung 6, the kernel's verb over the adapters on disk in the bench's wiring: 533.3 events/s (3.600 s for the span),
  a reading of the ladder's program at `ee1c63a`, the median of three passes.
- The measured form at 272 synced commits: 2,105 events/s and 0.890 s, a reading of the ladder's program at
  `ee1c63a`, the median of three passes.

## The distance

Using the specification's byte count, 240,484 / 533.91 = 450 for `burst_intake`, and 3.529 / 0.008 = 441 for
`oldest_pending_age`. Close would be 216,436 events/s or more and 0.0088 s or less. The age's figure is 1.1 times
the rounded 0.008 s; from the modeled 7.91 ms before rounding it is 8.70 ms. The bench prints the age in whole
milliseconds, so under either figure a printed age of 0.008 s or less reads close.
Against the derived limit both measures read `owed`; the stair of 184 judges
no word. The distance opens at the rungs of terms B1 and B2, rungs 6 and 3: one synced transaction a payload, and a
sync that grows a log file.
