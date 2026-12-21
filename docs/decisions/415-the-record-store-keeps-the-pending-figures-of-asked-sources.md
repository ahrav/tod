# The record store keeps the pending figures of asked sources
Area: SQLite record store

`RecordStore::pending_event_summary` of the SQLite record store counted every pending event of its source at each
call, by one read of `record_pending_source`. A running service asks for it at each turn of its loop for the
health figures, on each seeking pass, at each alert round and three times for each `tod status`, so behind a
backlog the summary took a share of each task that grew with the pending events. A measurement outside this
repository, on one host and one volume with a release build, events of 160 bytes and one source, on a default
branch without #364, read the summary's share of one task at 6.36 to 6.40 ms with 15,711 pending events, 36.68 to
36.87 ms with 84,851 and 67.82 to 68.28 ms with 155,863, and 0.038 to 0.043 ms at each depth with a kept count.

## The figures and the summary

Each handle (`Inner` of one `SqliteStore`) keeps the figures. For each source that a summary asked for it holds a
`Counted`: a `BTreeMap<u64, u64>` from a pending event's `created_at` in milliseconds to the count of that source's
pending events at it, in unsigned order, the order of the case `the_summary_takes_the_least_unsigned_time`, with
the total of those counts beside it. One stamp serves the handle: the engine's `PRAGMA data_version` as the
handle read it ahead of its last full count. A source that no summary asked for holds no map, and a source asked
for with no pending event holds an empty one. A full count is one read of `record_pending_source` that takes
`pending_since` of each pending row of the source (`PENDING_TIMES`, which stands in the place of `SUMMARY` among
the handle's kept texts); the count sorts the times and builds the map by `collect` from the sorted runs of equal
times, which fills each leaf of the tree.

A summary takes four steps:

1. It settles and takes the idle connection as before, so a handle that closed its connection answers
   `Unavailable` whatever it kept.
2. It reads the data version: one statement that reads no row of a table, compiled at each use as
   `408-the-three-stores-keep-their-statements-compiled.md` rules for a pragma.
3. Where it holds a map of the source and the value equals the stamp, it answers the map's total and its first
   key.
4. Otherwise it drops every source's map where the value differs from the stamp, counts in full, keeps the map it
   counted and keeps the value of step 2 as the stamp.

The order of steps 2 and 4 is the rule. The read of the data version starts a read of its own, which counts a
change by another connection. With the count first, a commit of another connection between the count and that
read would stand behind a stamp that already holds it, and no later read would differ. With the data version
first, such a commit shows at the next summary, which counts once more. The data version moves where another
connection changed the database file and stays where the handle's own commit did, so the handle moves its maps
by its own commits. The stamp is compared for equality alone, and one stamp serves every source because a
differing read drops every map. No function of the handle but the summary reads the data version. A time that is
null or no integer is damage, answered as before: `Unavailable`, with the read's damage fault; an engine error is
a read error as before.

## What a commit does to the figures

`put_row` reports what it learned of each put, `judge` and `apply` hand the reports of their transaction up, and
`commit` applies them where `apply` answered `Ok`, ahead of the checkpoint pass `copy`. The figures change behind
a commit's answer alone. A change for a source that holds no map is nothing, and so is a handling at a time that
the map lacks: a peer inserted that event since the last count, the data version moved with its commit, and the
next summary counts in full.

| The put | What the handle knows of the row | The figures |
|---|---|---|
| an insert under `Expect::Absent` that adds a row | the record it wrote | a pending event adds one at its time; every other record nothing |
| the kept update changes a row, the record is no event | the row held no pair and holds none | nothing |
| the kept update changes a row, the record is a pending event | the row held this event's pair | nothing |
| the kept update changes a row, the record is a handled event | the row held the pair of this event as pending | one fewer at its time; a time whose count reaches 0 leaves the map |
| the full update changes a row | not what the row held | every map is dropped, and the next summary of each source counts in full |

A refused commit and a rollback discard the transaction's reports, since a put that changed a row can stand in a
transaction that a later put or guard refuses. Every exit behind which the outcome is unknown, and every exit
behind which the rows are in and the caller reads `Unavailable`, quarantines the handle, and `quarantine` drops
the maps. A handle that `synced` quarantines at its making has answered no summary and holds no map. A
quarantined handle's next summary counts in full and keeps what it counted; it commits nothing further. The drop
stands inside the call that learned of the outcome, and the next summary is the count, so no summary answers
between an unknown outcome and the next full count.

## The kept update's two conditions

`UPDATE_KEPT` keeps its `SET` list, and its `WHERE` gains `pending_source IS :was_source AND pending_since IS
:was_since`. For an event, pending or handled, the two values are the bytes of its delivery's source and the
signed form of its `created_at`; for a record of every other kind both are null. The two names stand in the kept
update alone: a put's parameter list is bound to each of its statements, and the binding refuses a name that a
statement lacks, so the two values travel in a list of the kept update's own. Where the statement changes a row,
the row held the pair that the record names, which is what the table above rests on. Where it changes no row and
the version holds, the put takes the full update, as it does for another delivery. No statement is added to a
commit, and a put under a version runs the statements of #388 in their order.

This narrows four passages of `388-a-put-under-a-version-keeps-the-delivery-index-entry.md`, whose bytes stand:

- "` AND delivery IS :delivery` behind the `WHERE` clause": the kept update's text gains ` AND pending_source IS
  :was_source AND pending_since IS :was_since` behind that condition.
- "Where `version_of` reads version `n`, the row holds another delivery, and `UPDATE` runs and writes every
  column.": this also holds for a row that holds another pending pair than the record names.
- "Every put under a version that the kernel makes meets a row of its own delivery, so it lands by the first
  statement alone, or conflicts or answers damage behind the first two.": this holds for a put whose row holds
  the pair that the record names.
- The two rows of that entry's table for a row "with the put's delivery" and "with another delivery": the first
  reads as a row at version `n` with the put's delivery and the pending pair the record names, and the second
  also covers a row at version `n` with the put's delivery and another pending pair, which takes the three
  statements `UPDATE_KEPT`, `version_of` and `UPDATE`.

An event that is already `Handled` and is put again takes the three statements and costs the next summary a full
count, and so do an event put back to `Pending` and a pending event put with another `created_at`; the port's
suite and the adapter's cases make such puts. The kernel's puts of an event change no event's `created_at` or
delivery and put no `Handled` event back to `Pending`. Three of them read no status ahead of their put and so can
meet a row that is already `Handled`: `bind_event`, the handled ids of a step, and a settlement's completion where
the wait is open and the event unbound. Over the concurrent load's 300 arrivals, the case
`the_traced_load_counts_its_source_once` reads the pending index's times once; its trace, counted on the builder's
host, held 1,510 runs of the kept update and no run of the full update, so no put of the load missed the kept
update and changed its row. Where a later measurement shows one of the three puts in the ordinary course, the
kernel's verb is the place to leave the put out.

## The landed entries this replaces

This decision replaces sentences of four landed entries, which describe the removed `SUMMARY` statement or the
rows on which `UPDATE` runs. Their bytes stand, and each sentence is quoted word for word:

- `37-index-columns-from-index-entries.md`: "The summary therefore reads `min(CASE WHEN pending_since >= 0 THEN
  pending_since END)` and `min(pending_since)` in its one statement and takes the first where it is set, which is
  the least time compared as an unsigned value." and "The summary is the one statement that orders or bounds by
  `pending_since`, and a unit test reads it at the boundary: times of 0, `i64::MAX`, 2^63 and `u64::MAX`." In
  their place: a full count reads `pending_since` of each pending row by `PENDING_TIMES`, the handle keeps each
  value as a `u64` in the source's map, whose first key is the least time, and the column keeps its signed stored
  form; the unit test reads the summary at the same four times.
- `37-what-a-read-returns.md`: "A read is one statement, so it reads one committed state and returns no partial
  result" and "The summary counts the index columns alone and decodes no body; its statement adds `HAVING
  count(*) = count(CASE WHEN typeof(pending_since) = 'integer' THEN 1 END)`, so a time of another storage class
  beside valid ones leaves no row, which is damage." In their place: a summary reads the data version and then, at
  a full count, runs the one statement `PENDING_TIMES`, whose text holds no `HAVING` and whose read answers damage
  at the first row with a `pending_since` of another storage class; a summary that answers from a map reads the
  data version and no row of the index.
- `364-the-record-store-s-third-layout-step-puts-pending-events-in.md`: "then `pending_since`, so
  `pending_event_summary` keeps its statement and still reads the index alone." In its place: the full count's
  statement is `PENDING_TIMES`, which reads `record_pending_source` alone.
- `388-a-put-under-a-version-keeps-the-delivery-index-entry.md`: "a put that changes the delivery still runs
  `UPDATE` and meets it." and "the third statement stands where the delivery changes, which no production put
  does." In their place: `UPDATE`, the third statement, also runs where the row holds another pending pair than
  the record names, which the three puts of the kernel named above can meet on a `Handled` row.

## Limits

- A full count stores one `u64` per pending event before grouping equal times. On a 32-bit target, 268,435,456
  events need 2 GiB for that list alone, more than a single Rust allocation can hold. The SQL aggregate it
  replaces could return that count. Available address space or memory can limit a full count sooner.
- The unchanged put outcomes assume the delivery index holds its entries. If an already handled event's index
  entry is missing, putting it again with the same delivery used to leave the missing entry untouched. The
  pending-pair mismatch now selects the full update, which detects the damage and faults at `Phase::Put`.
- The check that each pending row's time is an integer runs at a full count alone. Between two full counts the
  handle answers from what its own commits wrote.
- Each asked source holds a map, at the bytes an entry of the rows below. The count of sources is the callers':
  the kernel asks for the sources of its worker and of the stored cursors, and the first deployment holds one, so
  no bound on the maps is added.
- A put by the full update, a quarantine, another connection's commit and another connection's checkpoint that
  truncates the log each cost one full count.
- Between two summaries a handle's maps change with its own commits alone. Where another connection handles events
  that this handle inserted, their times stay in this handle's maps until its next summary reads a new data version
  and clears them, or a full update or a quarantine on this handle clears them first. The standing size in the rows
  below is the size behind a full count, and the maps between two summaries also hold the handle's own inserts.

## Weighed and left

- The count alone, with the oldest time read from the first entry of the index: behind #364 the index stands in
  key order, so that read takes every pending entry of the source.
- The count and the least time, with a read whenever the least event leaves: a service that works oldest first
  reads at nearly every task.
- An index on the time by a layout step: one more index entry at every event's commit, and the two byte measures
  read worse.
- A read of the row's stored pair inside the put: a statement in a commit, which the landed case of #388 in
  `tests/put_statements.rs` counts as unexpected.
- A second kept update for a row with no pair: a statement more in each put that misses for its version.
- The figures in the store's own rows: a write in each commit that moves a count, which is a statement added to
  a commit, and a read of them at each summary still.

## The measured rows

The builder read each row on the aarch64 host with release builds, one run at a time.

The row of a backlog was read with `crates/tod/tests/operator_pace.rs` of the branch
`tod/tod-1/outside/use-operator-walk/bet-18`, laid over this decision's code at `d8771ece` in a scratch tree and
committed nowhere. Its tree holds #363 and #364, so the take-in's page stands in key order, which the outside
measurement's tree did not hold, and it holds no #418. A root built by `TOD_PACE_DEPTHS=155863` with the case
`a_root_is_built_to_each_depth_bound_and_kept` took 155,863 posts and held 153,101 pending events, each bound.
Over a copy of it, `TOD_PACE_ROOT=<the kept root> TOD_PACE_REPLAY=200 TOD_PACE_WINDOW=300` with the case
`a_kept_root_replays_and_serves_at_its_depth` read the summary's share of one task at 0.009 ms over 4.01 calls a
task; the replay ended 72.2 tasks a second over 200 tasks (13.86 ms a task), and the service ended 80.2 a second
over its window of 300 tasks. One count of the source's pending rows by a statement on a connection of the case
took 17.6 ms at 152,901 pending events, the cost that each summary paid before this decision.

The hour was read on the same tree with `TOD_PACE_RATE=95 TOD_PACE_EACH=1 TOD_PACE_SECONDS=3600
TOD_PACE_DRAIN_S=60 TOD_PACE_STATUS_MS=10000 TOD_PACE_STATUS_LIMIT_S=60` and the case
`a_feed_by_the_clock_reads_level_or_behind_and_the_service_comes_level_once_it_stops` (one run). The listener took
342,000 posts in 3,600 s with no refusal, the service ended 342,000 tasks, and the rows held 342,000 events, each
handled, with no key as two events. The pending count rose from about 130 in the first minute to about 515 by the
18th and held between 508 and 520 to the hour's end, the oldest pending age read 5,483 ms at most, and the
service came level 3,098 ms behind the feed's end; the case read the feed as level. The outside measurement's hour
ran with #418's claim behind each chunk beside the kept count and read 918 ms at most; this tree holds no #418.

The memory of a map was read by a scratch program outside the repository, over a store of one source whose
pending events each hold a distinct time, built by commits of 64 events; a new handle's first summary is the
full count.

| Distinct times | The map's standing size | The peak across the full count | First summary | Second summary |
|---|---|---|---|---|
| 155,863 | 2,835,444 bytes, 18.2 an entry | 6,610,944 bytes, 42.4 a distinct time | 16.3 ms | 0.016 ms |
| 1,048,576 | 19,066,644 bytes, 18.2 an entry | 45,166,592 bytes, 43.1 a distinct time | 106.2 ms | 0.024 ms |

The standing size is the heap bytes live behind the first summary less those ahead of it, read by a counting
allocator. The peak is the growth of the process's resident set across the first summary: `VmHWM` behind it,
reset ahead of it through `clear_refs`, less `VmRSS` ahead of it. The heap's own peak across the count read
9,126,264 bytes (58.6 a distinct time) and 44,231,832 bytes (42.2), where at 155,863 the list of times and the
collected pairs grow by doubling past the count. Events that share a time share an entry. The handle's own
commits insert one time at a time, mostly at the map's upper end, which leaves a leaf there at 6 of 11 entries;
the program read no such map, and the estimate there stands at about 35 bytes an entry. The first deployment's
memory line takes the peak.
