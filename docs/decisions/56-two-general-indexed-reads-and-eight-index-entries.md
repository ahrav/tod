# Two general indexed reads and eight index entries
Area: Tasks, ledger and gate

The record store answers the lookups of the task, ledger and gate verbs with two general reads, and no kernel verb
scans a record kind on a serving path. `RecordStore` gains two required methods with no default body, after the
four landed reads: `records_with(entry, after, limit)` returns, in key order, the records of `entry.kind()` whose
`index_entries` hold `entry` and whose key is past `after`; `records_due(index, through, after, limit)` returns the
records of `index.kind()` whose time under the index is at or before `through`, ordered by the pair of that time
and the key, past the pair `after`. The caller passes `through`, the kernel's reading of `RecordStore::now`, and
an adapter reads no clock inside the read, so the suite tests the boundary. A `records_with` cursor of another kind
follows `Key`'s order: an earlier kind starts at the first match and a later kind returns nothing. A `records_due`
cursor is the pair of the last record's `time_of` and its key, and the key's kind breaks ties only at the cursor's
time: after a key of an earlier kind the page starts at the first row at that time, and after a key of a later
kind it starts at the first row of the next time. `records_with` answers
all twelve entries, and for a time entry it returns the records at exactly that time. A record whose time moves
during a walk of `records_due` may be returned twice or not at all; a stopped handle answers both reads as a live
one does.

`IndexEntry` keeps its four variants first and gains eight, and `index_entries` stays the one definition for both
adapters: `OperationTask` (every operation, by its task), `OwnerLinkTo` (a link whose origin is `Owner`, by its
`to`), `ResultOf` (a `Verified` or `Disputed` claim, by its subject), `ChildOf` (a task with a parent),
`PendingEventTask` (a `Pending` event bound to a task), `WaitTask` (every wait, by its task), `ClaimableFrom` (a
`Pending` or `Running` task, at its `created_at` with no stored expiry, else one millisecond past the expiry, and
none at the largest expiry) and `OpenWaitDeadline` (an `Open` wait, at its deadline). `DueIndex` names the two
time-ordered entries, with `kind()` and `time_of(&Record)`, which reads the time out of `index_entries`. Both
enums stay exhaustive, so an adapter that misses a variant fails to build. The second suite function keeps its
parameters and runs the new rules through one rule function it calls, with one builder for the six equality
entries over the landed paged-read rules and a fixture of its own for the two time-ordered entries.

The SQLite adapter gains its second layout step: eight nullable columns, a time as 8 big-endian bytes so byte
order is time order, each with a partial index, written at every put. `open` refuses a store that stands below
layout 2 and holds a record, with the named reason `PopulatedOlderLayout`, before any statement that writes; an
empty older store moves, and a test-only later step still moves a populated store. No store is deployed, and a
read that silently misses the rows of an older store is the failure the refusal excludes. The kernel's six scans
take indexed reads: the dedupe of `intake` reads `event_by_delivery` for each arrival beside its in-batch set,
`intake_health` reads `pending_event_summary`, the matching of a completion to a wait is one helper over
`pending_events_by_correlation`, the park's witness and `cancel_task` read `open_waits_of_task`, and a finish
reads the task's operations through `records_with` over `OperationTask`. `scan` stays on the port for tests and
tools.

On the bundled engine the SQLite reads take three shapes the query plans showed. The two time columns take
partial indexes on `(column, key)`, so `(column, key) > (?, ?)` seeks to the cursor with no sort of a time group;
the six equality columns take single-column partial indexes. `records_with` compares the
cursor's kind as `?kind <= entry kind AND key > ?key`, binding a zero-length key for a cursor of an earlier kind,
since the row-value form `(kind, key) > (?, ?)` walks the entry's rows from the start on every page. `records_due`
maps a cursor of another kind in Rust: an earlier kind starts at the cursor's time with a zero-length key, a later
kind one millisecond past it, and a later kind at the largest time returns an empty page with no statement. The
landed entry of a source's pending events is answered by `records_with` through the landed index on
`(pending_source, pending_since)`, so each page sorts that source's pending events; the verbs read that entry
through `pending_event_summary` alone. A `records_due` cursor of a later kind at the largest time answers an empty page after the
handle's checks, so a closed handle answers `Unavailable` as every other read does.

The second layout step changes `record` and runs only on a store that holds no record, since a populated older
store is refused, so its cost stays independent of history; the measurement against the busy timeout that
"Layout steps under `user_version`" asks of the first step that changes `record` moves to the first layout step
that changes `record` on a store whose record table holds rows.

The tests of this entry stand on three further choices. The kernel's base fixture runs its kernel over the
wrapper whose `scan` panics, so every verb case fails a verb that scans, beside the one case that drives the six
verbs of the moved scans. The hooked store of the kernel's test support answers a queued failure on an indexed
read, runs a hook after one, and repeats a first page on request, each with a count of its runs, so a verb case
shows that a failed or repeated read ends its verb with `Unavailable` and no write. The bounded-restart case's
history grows every kind a later entry reads: every fifth history commit also holds an operation, an owner link,
a verified claim, a finished child and a settled wait under a task and a subject of the commit's own, 35 records
in that commit where "The kill harness and the facts it measured" states 30 for each, and the case reads the
child's waits to the entry's end beside its first page of the current task's waits. With those records in every
commit the acceptance binary took 3.95 to 4.04 seconds on the aarch64 host against 3.34 to 3.49 before them
(five and six runs, taken in turn); with every fifth commit it takes 3.53 to 3.58 seconds over six runs, and a
read that walks its kind still costs several hundred engine operations more on the larger store, against the
bound of 64. A suite walk reads its first page before any
other call on the reading handle and sizes its page budget from the store's rows only once it has read four
times the page bound plus one page, so a handle that serves an indexed read from a view that only a `scan`
refreshes fails its rule.

This entry extends four earlier ones: "The record store has four indexed reads", "One table for all kinds, with
index columns", "Layout steps under `user_version`" and "Index columns from `index_entries`". In the first of
them it replaces the sentence that a deferred read waits for the ticket of the verb that needs it: `records_due`
and every new entry but `OperationTask` land here ahead of the verbs that call them, so that the units that
follow build on one port and one layout step; a finish reads `OperationTask` now. It also replaces, in "The
reference kernel's verb bodies", the sentence on `intake`'s one scan for each chunk and the word "scan" in the
`intake_health` bullet: each plan of a chunk makes one `event_by_delivery` read for each distinct arrival key of
the chunk, and health reads `pending_event_summary`. The chunk's commit checks each event those reads found at
the version its read returned, so an event that a peer moves to another delivery id between the reads and the
commit makes the commit a conflict, the chunk is planned again, and no two keys are acknowledged on one event.
The SQLite adapter answers that read by an index seek, and
the in-memory adapter filters the event kind, so a measure of intake names its adapter and still states the
stored event count beside its rate. The health consistency checks and the finish refusal rules stay as
recorded. It extends, in the same entry, the sentence on a row of another record variant: the kernel's two paged
walks, the pager over `records_with` and the matching helper, check that each row's key sorts past the key
before it, within a page and across pages, and a row that does not ends the verb with `Unavailable` before any
commit, so a store that repeats a page cannot hold a verb in its loop. It replaces three
published sentences of the record store's specification: one method and one layout step for each read (two
general methods arrive in one step); the bounded backfill for a later projection (a populated older store is
refused, and a backfill waits for the first deployed store); and "an index holds the working set" (five entries,
`OperationTask`, `OwnerLinkTo`, `ResultOf`, `ChildOf` and `WaitTask`, are bounded by one task's or one finding's
records and by no working set). It was weighed against one method for each lookup, which puts eight methods on a
trait that every adapter and every test store implements, and against a default body over `scan`, which lets an adapter that forgets a
read scan in silence.
