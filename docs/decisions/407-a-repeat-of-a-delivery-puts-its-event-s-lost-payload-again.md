# A repeat of a delivery puts its event's lost payload again
Area: Kernel verbs

Ticket 407, an addition under packages 3, 4 and 6 of the specification (#52), written after their units landed,
behind tickets 384 and 385. Before it the take-in counted an arrival whose event already stood as a duplicate and
made no blob call for it, so where the blob store had lost that event's payload the take-in dropped the one other
copy of its bytes, committed the cursor and acknowledged. The guard of ticket 384 leaves such an event `Pending`.
This entry adds a second road back for a lost payload beside a restore of the root: a repeat of the delivery that
brings the same bytes. It amends three places of `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md` and
one of `384-an-event-s-payload-is-read-in-full-before-the-event-moves-to.md`, quoted below; both entries keep
their bytes.

## The rule

`take_chunk` in `crates/tod-kernel/src/intake/mod.rs` looks each distinct delivery key of its read up once with
`witness`. `witness` hands back the event and its store version from the row that `event_by_delivery` answers,
through `unpack`, which answers `Unavailable` for a row of another kind. For each found event the step makes one
call more, `get_within(event.compartment, &event.payload_hash, 0)`: a read of presence in the event's compartment
on the row the lookup read, ahead of the chunk's `put_batch`, for an event of any status. No second read of the
event is made, and the key and the version that the commit checks are those of the same row.

- `Longer` or `Within`: the payload is present, and the arrival stays a duplicate with no blob write.
- `Absent`: where `cursor.compartment == event.compartment`, the step tests the arrivals of that key in the read
  in their order, and the bytes of the first whose `ContentHash::of(arrival.payload())` equals
  `event.payload_hash` join the list of the chunk's one `put_batch` call, once, behind the payloads of the
  arrivals with no event, so hash `i` still goes to pending arrival `i`. `payload_lost_here` makes the read,
  tests the compartment and hashes the arrivals of the key, and answers the bytes that `take_chunk` appends; it
  hashes an arrival only behind an `Absent` read and an equal compartment, so the read, the compartment and the
  hash are tested in that order and a sound repeat pays no hash of up to 1 MiB.
- `Err`: the chunk fails with `Unavailable`, as every failed blob call of the chunk does: no commit is
  attempted, nothing is acknowledged, and the deliveries stay in the source.

The batch is made where the joined list holds a payload, so a chunk of repeats alone can make one `put_batch`
call, and an answer with another count of hashes than the joined list fails the chunk with `Unavailable`. The
take-in makes no single `put`. A repeat with other bytes under the same key puts nothing, and the event keeps its
`payload_hash` and its payload stays lost. A repeat whose event stands in another compartment than the cursor's
puts nothing: the batch names the cursor's compartment alone, and the kernel stores each event in its cursor's
compartment, so such an event stands only where the cursor's row was written again with another compartment or
another writer stored the event. The put is the port's own repeat-safe put of bytes whose hash the event already
names; it adds no record and changes none, and a payload it stores is referenced from the moment it stands.

A key that stands more than once in one read is looked up once and so read once, and each of its arrivals is
tested against the event's hash until one matches: a repeat of the same bytes behind a repeat of other bytes in
the same read puts the payload, and the payload is put once. Each lost key of a read brings its own payload into
the one batch, and the bytes of one key's payload under another found key bring nothing; the case
`each_lost_payload_of_one_read_comes_back_from_an_arrival_of_its_own_key_alone` holds both. A plan that runs again reads
again, at most `ATTEMPTS` times in one chunk; a plan behind a commit conflict reads a payload that the first plan put
as present and batches the new payloads alone, as the case
`a_plan_that_runs_again_behind_a_put_reads_the_payload_present_and_batches_the_new_payload_alone` holds. A plan
narrowed behind a refused arrival does the same for a payload that the plan ahead of it put, as the case
`a_plan_narrowed_behind_a_put_reads_the_payload_present_and_batches_its_new_payload_alone` holds, and the case
`the_last_arrival_of_a_full_chunk_of_one_key_brings_the_lost_payload_back` holds the test of a key's arrivals
through the last of `COMMIT_BOUND` in one read. The event's row, its id, its status, its binding to a task and the
cursor's commit are as before, and `IntakeOutcome` counts the repeat in `duplicates`. `Kernel::intake`,
`intake_into`, `intake_chunk`, `store_failure` and the refusal of an arrival too large keep their bytes. The guard
of ticket 384, `payload_stands`, keeps its bytes: this read is a read of presence, so a payload whose row stands
with other bytes, or with damage that the lookup does not meet, reads present here and no repeat puts it.

The put stands while no writer removes a payload on purpose. The ticket that brings the first writer that
removes a blob row names this sentence, so that a repeat brings back no payload that was removed on purpose; the
entry of ticket 226 leaves "a recheck that writes a missing row again" to that writer.

What callers see: `Kernel::intake` and the worker's take-in make one bounded read of the blob store for each
distinct delivery key of a chunk whose event stands; a chunk's `put_batch` call can hold the payload of a repeat,
and a chunk of repeats alone can make one; a read of presence that fails ends the chunk with `Unavailable`, so a
chunk of repeats alone, which passed while the blob store answered no call, fails there. No record gains a field,
no port's sentence or signature changes, and no verb's signature changes.

## The courses weighed

- `get_within` with a bound of 0, on the row the lookup holds. Weighed against a full `get`, which copies up to
  1 MiB for each sound repeat; against the guard of ticket 384, which adds a hash to that; and against a second
  read of the event, which makes a repeat cost one counted call more than the rig charges an arrival. The read
  copies no payload where a store has its own `get_within`, as the file adapter and the in-memory store have; the
  trait's default body reads in full, and the rig's wrapper keeps that body.
- The read first, then the compartment, then the hash. The hash is the one test whose cost grows with the
  payload. A test of the compartment ahead of the read would save one read for a repeat that the kernel's own
  writes never make, at the price of a second count of calls for a repeat.
- A failed read fails the chunk. The take-in cannot tell that the payload stands, so it does not move the cursor
  past the one other copy. Weighed against leaving such a repeat a duplicate, which keeps a chunk of repeats
  alone passing over a blob store that answers no call and drops the repeat's bytes in that state.
- One batch, the lost payloads behind the pending ones. Weighed against a batch of their own, a second blob
  write of the chunk.
- Every arrival of a found key tested against the event's hash. The form of this ticket ahead of round 1 of its
  review tested the key's first arrival in the read alone, so a repeat of the same bytes behind one of other
  bytes in the same read put nothing; round 1 found it, and the case
  `an_arrival_of_the_same_bytes_behind_one_of_other_bytes_in_one_read_puts_the_lost_payload_once` holds the
  later arrival. The key is still looked up and read once, and an arrival is hashed only behind the read's
  `Absent` answer and an equal compartment. Behind those two, each arrival of the key is hashed in the read's order
  until one matches, where the form ahead of round 1 hashed one; each plan still hashes at most one payload for
  each arrival of its read.
- No test of the event's status. A repeat of a handled event whose payload is gone puts it again as well: the
  bytes are what the event's hash names, and a test would add a line that no criterion observes.
- The class and the formal reach. Class `kernel`, unenrolled. The project's artifact map
  (`verification/artifact-maps.json`) selects no path of this ticket: the Kani harnesses stand in
  `crates/tod-core/src/proofs.rs` with subjects in the core, and the Quint model (`quint/tod_kernel.qnt`) holds
  no action of the take-in, so the formal stage does not run.

## The cases that moved

Three landed cases move, each in a commit of its own, each red once under the change with its old expectation,
each keeping every other assertion, and each new expectation an exact equality.

| Case | Old expectation | New expectation |
|---|---|---|
| `a_chunk_stores_its_pending_payloads_by_one_batch_ahead_of_its_commit` (`crates/tod-kernel/tests/intake_batch.rs`), behind the chunk of the repeats `a` and `c` | the list of blob calls holds 1 call: "a chunk of repeats alone makes no blob call" | the list behind the first batch equals the bounded reads of `a`'s hash and of `c`'s, each in the cursor's compartment with bound 0 |
| the same case, behind the chunks of `d` and of `a`, `e`, `f` | the list behind the first batch equals the batch of `d` and the batch of `e` and `f` | it equals the two reads above, the batch of `d`, one read of `a`'s hash, and the batch of `e` and `f` |
| `engine::tests::waves::eight_deliveries_of_one_planned_key_finish_inside_the_bound_with_its_intake_term` (`crates/tod-sim/src/engine/tests/waves.rs`) | the slots' calls `[57, 32, 0]`, `liveness_calls` 89 | `[64, 32, 0]`, 96: the pump's eight calls for the first delivery and eight for each of the seven repeats |
| `engine::tests::waves::a_delivery_past_the_bound_with_its_intake_term_fails_with_liveness_bound`, its passing leg | 5 stray deliveries, `PLANNED + INTAKE - 2` | 3 strays, `PLANNED + INTAKE - 6` |
| the same case, its failing leg | 6 strays | 4 strays; each of its assertions keeps its bytes |

The rig's engine counts each fallible port call of a slot, and its blob wrapper passes the read of presence on as
one `get`, so a pump of batch one pays 8 counted calls for a repeat where it paid 7, the 8 that the rig's bound
charges an arrival. No other landed case of the kernel's suites, the rig or the package `tod` changes its verdict,
the four seed-pinned candidates that ticket 407 names among them (`a_lost_registration_reply_still_counts_the_durable_wait`
and `the_fault_phase_hands_the_plan_the_rest_s_end_of_a_task_at_the_restart_bound` of the rig's engine tests,
`an_intake_in_flight_clears_a_nested_pump_s_failure_ahead_of_any_probe` of `scenarios::burst`, and
`i1_crashes_before_ack_and_recovers_at_seed_1761` of `crates/tod-sim/tests/intake.rs`), and no line of
`sim/seeds.txt` moves. At `0fc987fc` each plant ran in a scratch worktree of the head, over a seed file of the
lines that name it. K02 fails 44 of its 44 lines with I11.W5. K03 fails line 68 with I11.W6; lines 34 and 42 also
name K03, pass under it as at ticket 384's head, and fail under K02. The writer fails line 4 with I11.W7, and its
case fails at 46 of the seeds 0 to 63. The further look without its fence fails line 10115 with I6.c and I6.d;
line 1351 passes under it, and its case passes at each of the seeds 0 to 1,023. No line moves, and the unplanted
head passes each of the 48 lines.

The figures of the two `waves` cases also stand in `28-a-run-that-plans-a-task-adds-its-intake-cost-to-the-liveness.md`,
`205-the-verbs-write-a-task-s-first-trace-entry-and-an-outcome-s.md`, `215-claim-refuses-under-the-store-s-pause.md`
and the paragraph of figures of `384-an-event-s-payload-is-read-in-full-before-the-event-moves-to.md`. Those entries
keep their bytes, and at this ticket's head the figures read as the table above has them: the slots of the first
case make `[64, 32, 0]` calls, 96 in the liveness phase; the second case's passing leg takes 3 strays at
`PLANNED + INTAKE - 6`, 120 calls, and its failing leg 4 strays, which reach the bound of 126.

The seed run reaches the present payload alone: the rig injects no loss of a blob and fails a blob read only by a
crash of its slot, so no lap of a registered seed reads `Absent` on a live slot or meets a failed read after which
the slot commits. The cases of `intake_batch.rs` reach the put again and the failed read. On the kernel's ports,
with the store's two clock readings and the acknowledgement counted, a chunk of one repeat that commits on its
first plan makes 8 calls where the payload reads present and 9 where it reads absent in the cursor's compartment
and the repeat's bytes match, so `put_batch` runs (ticket 407, Scope item 1). Both figures are those of one
delivery in one plan that commits.

## The cost

The read adds one bounded read of the blob store to each repeat that a chunk looks up. The ticket's figures are
those of the measurement branch, in scratch trees at `97f853ec` with the read laid over them, both stores on disk
through the SQLite adapters:

| A chunk of 30 repeats | On `97f853ec` | With the read |
|---|---|---|
| Blob calls | 0 | 30 bounded reads |
| Record calls | 34 | 34 |
| Time, warm | 2.28 to 2.32 ms | 2.48 to 2.51 ms; the measurement states the read at 150 to 171 microseconds more |
| The first such chunk behind a drop of the blob files' cached pages | | 0.8 ms more at payloads of 1 byte, 19 to 20 ms more at 16,000 bytes |

The builder's figures at `b7207645`, the form ahead of round 1 of the review, come from one run on the aarch64
host in a scratch copy of that branch whole
with this ticket's `intake/mod.rs` laid over it, its harness gaining a row of absent payloads and a count of
`put_batch`. Each warm figure is the median of eight chunks, and each cold figure the first chunk behind the drop.
Beside them stands the same harness on the same host with the base's `intake/mod.rs`.

| A chunk of 30 repeats, at `b7207645` | Payloads present | Payloads absent |
|---|---|---|
| Blob calls | 30 `get_within`, no `put_batch` | 30 `get_within` and 1 `put_batch` of 30 payloads |
| Record calls | 34 | 34 |
| Time, warm, 1 byte | 2.44 ms, the reads 150 microseconds (base 2.32 ms) | 4.75 ms, the blob calls 2.47 ms |
| Time, warm, 16,000 bytes | 2.73 ms, the reads 155 microseconds (base 2.56 ms) | 14.6 ms, the blob calls 11.3 ms |
| The first chunk behind the drop, 1 byte | 4.76 ms (base 4.43 ms), 0.33 ms more | |
| The first chunk behind the drop, 16,000 bytes | 7.74 ms (base 4.75 ms), 3.0 ms more | |

The harness counts the calls of the blob and record ports. By the code the chunk's take-in port makes one read
and one acknowledgement, and the chunk draws no id, at both ends.

A read of presence at a bound of 0 over the file adapter behind a drop of the cached pages reads pages of the
blob tree alone. The first read of a chunk brings in 4 pages of the compartment's file of 512-byte pages, the root
and a leaf of the hash's index and the root and a leaf of the table, at payloads of 1 byte and of 16,000 bytes;
each later read brings in 1 or 2 leaf pages. The pages are counted by the positioned reads the process makes,
with each page's type read from the file. No read brings in a page of a payload's overflow chain. At 1 byte the
file holds 10 pages, and the first read's 8,192 bytes from the disk hold every one of them. At 16,000 bytes the
file holds 967 pages, 930 of them overflow pages, so the leaves stand in 4 KiB blocks of their own, and the first
chunk's 30 reads take 135,168 bytes from the disk. The cold figure at 16,000 bytes is the price of those leaf
pages' disk reads, 3.0 ms over the chunk's 30 reads on this host; the measurement branch read 19 to 20 ms on its host.

Each of these figures comes from one run. The compartment's file held the chunk's 30 payloads, where the hash's
index and the table are each a root over leaves; a file of more payloads has a deeper tree, so its cold reads bring
in more pages, a count no run here measured. Each warm figure is the median of eight chunks and each cold figure
one chunk, the first behind the drop, so the page counts and the 3.0 ms are those of that chunk and no price of a
read. The figures were taken at `b7207645`, the form ahead of round 1 of the review, and were not taken again.
On the measured chunks, which hold each of their 30 keys once, the forms of rounds 1 and 2 make no port call more
and pay one hash for each lost key, as `b7207645` did. For each lost key they compare keys from the start of
the chunk through its matching arrival: 465 key comparisons for 30 distinct lost keys that all match.
Beyond them, each arrival of a lost key is hashed in the read's order until one matches, so a lost key that stands
`k` times in one read with other bytes pays up to `k` hashes where `b7207645` paid one, in each plan that runs
again, and a later match can add a `put_batch` call to a chunk with no new payload. No figure here covers a key
that stands more than once in a read or isolates the cost of comparing keys.

The same release harness at `0f420349` ran with the intake source from `96019fd0` and then from `6ccb8df7`.
Each column gives two process runs in milliseconds: the median of eight chunks for warm rows and the first
chunk after a cache drop for cold rows. Each chunk held 30 distinct repeat keys.

| Payload bytes | Cache and state | Base, two runs | Reviewed head, two runs |
|---:|---|---:|---:|
| 1 | warm, present | 2.323 / 2.322 | 2.463 / 2.503 |
| 1 | warm, absent | 2.304 / 2.282 | 4.819 / 4.818 |
| 1 | cold, present | 4.492 / 4.449 | 5.120 / 5.267 |
| 16,000 | warm, present | 2.550 / 2.565 | 2.699 / 2.725 |
| 16,000 | warm, absent | 2.505 / 2.542 | 14.595 / 14.683 |
| 16,000 | cold, present | 4.854 / 4.757 | 20.795 / 21.696 |

Both builds made 34 record calls per chunk. The base made no blob calls and left missing payloads absent.
The reviewed head made 30 bounded reads and no full reads; it added one batch of 30 payloads when all were
absent. Each chunk used one source read and one acknowledgement, by inspection. These local times describe
the entire chunk, including the key comparisons, and do not establish a verdict for the six campaign measures.

`crates/tod-kernel/src/intake/mod.rs` feeds `burst_intake` and `oldest_pending_age` through the feed
`crates/*intake*/**` of the builders' measures file; no other file of this ticket matches a feed. On the
measurement branch the burst pair read `same` under both clock forms of the drivers, with the burst's 640
duplicates in them. That reading places the read's cost inside the measure gate's band of the burst's span, and
the chunk figures above state that cost. The bench host's reading of the six measures joins the pull request's
description at the lane's stand step, ahead of its ready mark.

## What this entry amends

In `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`, three places:

- Lines 132 to 133:

  "Where the list is empty it makes no blob call."

  After this ticket the step reads the presence of each found event's payload, and the list of the batch also
  holds the payload of each repeat that brings a lost payload back under the rule above.
- Lines 215 to 216:

  "under that wiring intake now makes one `put_batch` call for a plan with pending payloads and no blob call for a plan with none"

  A plan with no pending payload now makes one bounded read for each repeat, and one `put_batch` call where a
  repeat brings a lost payload back.
- Lines 332 to 334:

  "the burst holds no chunk of repeats alone; the kernel's case `a_chunk_stores_its_pending_payloads_by_one_batch_ahead_of_its_commit` shows that such a chunk makes no blob call."

  The case now shows that such a chunk makes one bounded read for each repeat and no write.

In `384-an-event-s-payload-is-read-in-full-before-the-event-moves-to.md`, its limit:

  "Nothing brings a payload back but the root restored as one unit; a repeat of a delivery puts nothing, and the three sentences of `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md` on a chunk with no pending payload (its lines 132 to 133, 215 to 216 and 333 to 334) stand."

After this ticket a repeat of the delivery that brings the same bytes, of an event in the cursor's compartment,
puts a lost payload again, and those three sentences read as amended above.

## Limits

- A repeat mends a payload whose row is gone. A row that stands with other bytes, or with damage that the lookup
  does not meet, reads present and waits for a restore. The file adapter fails the read where its lookup meets
  the damage or where a row of 0 bytes stands under another hash, and that repeat then fails its chunk at each
  call and the source holds there.
- Over the file adapter a read of presence that meets the engine's corruption error quarantines the blob handle,
  for an event of any status: from then each put of that handle, in every compartment, answers `Unavailable`,
  the service's loop reads the handle's fault and ends with status 1, behind an attempt to write `unhealthy` with
  the reason `stores`, and a service started again reaches the repeat again while the source holds it and meets
  the error again while the damage stands, until a restore of the root. A refused read, or a read error of another
  class, fails that chunk alone and leaves the handle usable.
- A repeat with other bytes, or of an event in another compartment than the cursor's, mends nothing.
- Blobs are shared by content hash within a compartment. Even if the source never repeats a delivery, a new
  delivery under a different key can restore its event's payload by storing the same bytes in that compartment.
- A failed read of presence holds a chunk of repeats in the source where the base took it, and holds with it
  the chunk's new arrivals and a refused arrival read in the same chunk, since the read stands ahead of the
  batch and of the judge of an arrival too large.
- A failed or miscounted batch that holds a lost payload fails the chunk with `Unavailable` and holds the chunk's
  new arrivals in the source with it. The case
  `a_failed_or_miscounted_batch_of_a_lost_payload_fails_the_call_and_commits_no_record` (`intake_batch.rs`) holds
  it for a chunk of the repeat alone, and the landed case
  `a_failed_or_miscounted_first_batch_fails_the_call_and_commits_no_record` for a batch of new payloads.
  `a_short_mixed_batch_keeps_both_deliveries_in_the_source` checks a batch of one new and one lost payload:
  returning only the new payload's hash leaves the cursor and acknowledgement unchanged.
- Each plan of a chunk reads again.
- A lost key whose read holds more than one arrival of it with other bytes pays one hash for each of those
  arrivals, of up to 1 MiB each, in each plan of a chunk.
- Behind a drop of the cached pages each read of a payload whose pages are out of the cache pays the cold figure.
- Nothing tells a caller that a repeat put a payload again.
