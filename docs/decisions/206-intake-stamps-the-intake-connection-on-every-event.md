# Intake stamps the intake connection on every event
Area: Kernel verbs

This entry decides what `delivered_by` holds on an event a verb creates, and how the footprint's fixed mix follows
it. It completes "The fixed event mix, version 1" (`40-the-fixed-event-mix-version-1.md`), whose list of an event's
record values gains one value, as that entry asks of a changed value. It replaces the readings of `bytes_per_event`
and `hot_bytes` that "An event of the fixed mix holds delivered_by" (`190-an-event-of-the-fixed-mix-holds-delivered-by.md`)
records, 3817.472 bytes an event and 381,747,200 bytes, with its sentence that the budget of 4,096 bytes an event
keeps 278.528 bytes of room; and in that entry's sentence on what an event of the mix holds, it replaces the value,
`DeliveredBy::Unrecorded` as `Event::new` stamps it, with the connection `intake`, which encodes in 8 bytes where
`Unrecorded` took 1. The field still stands directly behind `schema_version`, and the mix's events are still written
at stored-form level 2. The readings below follow the form of "bytes_per_event and hot_bytes are measured; the budget
table holds four rows" (`40-bytes-per-event-and-hot-bytes-are-measured-the-budget-table.md`). Every other sentence of
the three entries stands.

## The rule

- **F6.** `intake` writes `DeliveredBy::Connection` with the id `intake` in `delivered_by` of every event it creates.
  The id comes from one constant of the kernel crate, `tod_kernel::INTAKE_CONNECTION` (the text `intake`), through
  one function, `tod_kernel::intake_connection()`, which answers it as a `ConnectionId`. Both are public re-exports of
  the crate. The value names a connection and is no reference: on this change's base no stored `Connection` record
  stands under the id, and an absent record is no damage.
- **The stamp comes before the room check.** Where `take_chunk` builds a chunk's new events, it sets each event's
  `delivered_by` before `admissible` judges whether the event's body fits `MAX_BODY_LEN` with a task bound, so that
  judgment counts the stamp's bytes. The rustdoc of `Kernel::intake` and the doc line of `INTAKE_CONNECTION` name
  this entry, and the sentence that the room check counts the stamp stands in this entry alone: the builders'
  comment check refused each of five wordings of it in the rustdoc of `Kernel::intake`. The fast path of
  `admissible` takes an event of up to `ALWAYS_FITS` subjects without encoding it, on a margin of 256 bytes for the
  fixed fields; the stamp takes 8 of those bytes, `02 06` and the six bytes of `intake`, and the largest such event
  with every optional field still encodes inside the bound, so `ALWAYS_FITS` keeps its value. The unit case
  `intake::tests::largest_fast_path_event_fits_with_all_optional_fields` builds that event with the stamp. A second
  unit case, `intake::tests::an_event_one_margin_past_the_fast_path_passes_the_body`, builds the same event with 16
  subjects more, the 256 bytes of the margin, and reads that it passes the bound: the mutation stage's run left
  alive two mutants of the constant that cut the fast path to 0 and to 220 subjects, and each fails that case.
- **W14.** A verb that puts an event it read stores the value it read, so an event that a fixture or an earlier
  build stored with `DeliveredBy::Unrecorded` keeps it. The four binders (`bind`, `register_wait`, a step's new wait
  and `settle_wait`) already put the event they read with named fields changed, and this change leaves each as it
  stands. No verb creates an event that holds `Internal` or `Unrecorded`; `Internal` has no writer until a verb
  stores an event that no source's read delivered.
- **R10.** The footprint's builder of a mix event's record sets the same value through `intake_connection()`, one
  assignment behind `Event::new`. The mix's event list keeps version 1 and every digest the mix's cases pin, while
  each event's record gains one value: `delivered_by` holds the connection `intake`.

The package `tod` depends on the kernel and the kernel never on it, so the kernel holds the text. The package's
admitted intake connection, which the stored `Connection` records of #192 bring, takes its id from the same constant
in one line where those records have landed; the base of this change holds none, and the later of this change and
#192 adds that line. Recording the connection as a field of the source's cursor or of an arrival, or deriving it from the source's
id, would each need this constant as its rule for a source that names none.

## What a caller sees

- Every event `intake` creates is 7 bytes longer than before: `delivered_by` encodes in 8 bytes where
  `DeliveredBy::Unrecorded` encoded in 1.
- The largest arrival `intake` admits is 7 bytes smaller, since the room check counts the stamp. An arrival in that
  band of 7 bytes that waits in a source across the change, and whose delivery key has no stored event of its
  source, is refused as too large. A redelivery of a stored event still counts as a duplicate: intake judges the
  size of the first arrival of a key in a read, and only where the key's lookup finds no stored event. As "A
  refused arrival is a stored failure and its prefix is taken in"
  (`173-a-refused-arrival-is-a-stored-failure-and-its-prefix-is-take.md`) states, a refused arrival first in a read
  stores a `Refused` failure on its source's cursor, the source reads `Unreadable` in `intake_health` until the
  newer of the cursor's good check and the stored failure is older than `stale_after_ms`, and `Stale` after that
  with the refusal still stored, and the source's arrivals behind it wait. So such an arrival stops its source.
  Only an arrival of more than `ALWAYS_FITS` subjects, 65,484, takes the encoded check and can fall in the band.
  The spool's `append` refuses an arrival of more than `MAX_SUBJECTS`, 65,280, so no spool arrival reaches the
  band; a source of more subjects, such as the in-memory intake, does.

## The readings

| Tree | An event of the mix holds | `bytes_per_event` | `hot_bytes` |
|---|---|---|---|
| this change's base, `b25e76c4` | `Unrecorded` | 3817.472 | 381,747,200 |
| this change's head | the connection `intake` | 3828.57216 | 382,857,216 |

Each reading is `cargo bench -p tod --bench bytes_per_event` and `--bench hot_bytes`, run twice on each tree on the
aarch64 build host, in `CARGO_TARGET_TMPDIR` on a local XFS filesystem with 4,096-byte blocks; both runs of a tree
gave the same figures. The step is plus 1,110,016 hot bytes, 271 filesystem blocks of 4,096 bytes, plus 11.10016
bytes an event, plus 0.291 percent. It equals the step the specification of the causal path expects for this
change, plus 1,110,016 hot bytes and plus 11.10016 bytes an event on a local XFS filesystem with 4,096-byte blocks,
and the head reads that specification's own figures, 3828.57216 and 382,857,216. The mix writes events and cursors
and no trace entry, so only the stamp moves the reading. The blob store takes the same puts of the same payloads on
both trees, so the step lies in the record store, which holds 100,000 event bodies of 7 bytes more, 700,000 bytes,
in 271 more blocks; the readings are totals of allocated blocks, and how those bytes fill the record store's pages
was not traced. The budget of 4,096 bytes an event keeps 267.42784 bytes of room.
