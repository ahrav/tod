# The record store's third layout step puts pending events in key order
Area: SQLite record store

The record store's layout gains a third step. Steps 1 and 2 keep their text byte for byte, `STEPS` holds three
steps, and `LEAST_POPULATED` stays 2: `open` runs the step on a store of layout 2 whether or not it holds
records, and refuses a store of layout 1 that holds a record, as before. The step is ruled by the decision
panel's rulings of 17 and 18 December 2026: the index of pending events stands in key order, by a third step,
with `LEAST_POPULATED` at 2 (`ask:layout-pending-index-in-key-order`); the port gains the read `pending_of`,
which the SQLite adapter answers by a body of its own (`ask:port-record-store-pending-of`); the step is built in
two forms, S and Ln, and its form is ruled from the measures; and the listing reads no body of an event
(`ask:layout-record-table-form` and `ask:layout-record-table-form-narrow-index`). The form ruled is Ln: the
record table becomes a rowid table whose last column is the body.

## The step, the column, the fill and the listing

The step makes `record_rows` with the columns of `record` as steps 1 and 2 leave them, in their order with
`body` taken out, then `pending_compartment`, then `body` as its last column, with `PRIMARY KEY (kind, key)` and
the checks of step 1, `STRICT` and no `WITHOUT ROWID`; copies every row into it in key order, with
`pending_compartment` null, passing a `kind` or `version` cell that holds no integer, and a `pending_since` cell
that holds neither an integer nor null, as a BLOB, which the `STRICT` table refuses; drops `record`, which drops
its indexes; renames `record_rows` to `record`; and makes
each of the twelve indexes again under its own name with the key's columns behind its own: `(delivery, kind, key)`
and the same for `pending_correlation`, `open_wait_task`, `operation_task`, `owner_link_to`, `result_of`,
`child_of`, `pending_event_task` and `wait_task`; the two time indexes as `(claimable_from, key, kind)` and
`(open_wait_deadline, key, kind)`; and `record_pending_source` as `(pending_source, kind, key, pending_since)`,
each with its landed condition. The step's text stands in `STEP_3` of `crates/tod-store-sqlite/src/layout.rs`.

The column `pending_compartment` holds the 16 bytes of the scope id that bounds a pending event's compartment,
and null in every other row. A put writes it in the statement that writes the row's body, beside
`pending_since`: both come from the event itself where it holds its source entry, and neither from an entry of
`index_entries`, so the compartment is no index entry and the port's list of entries stays as it is. A put that
marks an event `Handled` writes null in the same commit, as it clears `pending_source`.

`record_pending_source` keeps its name, since the adapter's statements name it, and its condition. Its columns
are the listing's order: the source by equality, then the row's kind and key, so a page of a source's pending
events is read in key order from the index and the engine sorts nothing; then `pending_since`, so
`pending_event_summary` keeps its statement and still reads the index alone. The index holds these four columns
alone, and the other eleven indexes hold the key's columns behind their own: a rowid table's index entry holds
the row's number where the keyed table's held the key, so the key's columns in each entry keep each listing by an
entry in key order from its index.

The fill. A row that a store of layout 2 holds has no value in the new column, and the step's SQL cannot take one
from a body. So `layout::apply`, behind the step's text and inside the same write transaction of `migrate`,
ahead of the checks it runs before its `COMMIT`, reads the key, the source and the body of each row of the event
kind whose `pending_source` holds a value, and writes the event's compartment into the new column where the body
decodes to an event whose id is the row's key and whose entries hold the row's source. Every other such row keeps
null, and the step commits: the fill adds no refusal of `open`. The fill reads those rows through
`record_pending_source` in pages of 64 in the index's order, each page behind the last source and key of the page
before it, and writes a page's compartments before it reads the next page, so what it holds in memory is one
page's pairs of 16-byte ids whatever the count of pending events; the engine's own cache and log are another
matter, and the section on the step's cost gives them. Both statements test the kind as `+kind`, so the engine
takes each page's whole order from the index and ends the page at its 64th row, behind a cursor deep in a source's
backlog as at its start; the case `the_fill_s_pages_read_the_index_in_its_order_with_no_sort` pins both plans on
the bundled engine. The fill's update lengthens each pending row by the
compartment's 16 bytes, so the engine writes that row again, its overflow pages with it. The fill is tied to the
third step's text, so the
test seam's step lists keep their meaning, `create` runs it over no row, and a store at layout 3 never meets it
again.

The listing. `SqliteStore` answers `pending_of` by a statement pair of its own, a first page and a continuation
behind an exclusive key, in the form of the adapter's other paged statements. It selects `key`,
`pending_event_task`, `pending_correlation` and `pending_compartment` through `record_pending_source`, for
`pending_source` equal to the source's bytes and the event kind, in key order, with the page's limit, and reads
no body and no version of a listed row. The engine finds the page by the index and reads the task, the
correlation id and the compartment from each listed row; the body is the row's last column. The listing's cells
stand in the row's part on its leaf page while the cells ahead of the body fit that part, which holds at least
489 bytes of the row at 4,096-byte pages; with a long source and delivery key the read can follow the row's first
overflow page, and the cells ahead of the body of a well-formed row fit that page, so no read of the listing
follows a body's later overflow pages. The case `a_page_of_pending_events_reads_no_body` holds the bytes that a
first page of 5 rows and a page behind a cursor read over large bodies within 64 KiB of the bytes they read over
small ones; that allowance is sized for a page of 5 rows and shows that no read follows a body's overflow chain.
Each id is
built from its cell by `Key::from_bytes` of the kind whose key that id is, since the ids' constructors from bytes
are private to the core crate. A row whose key cell holds no id, whose task or correlation cell holds a value that
is no id, or whose compartment cell holds null or no 16 bytes, is damage, where a null task or correlation cell
answers no task or no correlation id: the whole
read fails with `PortErrorKind::Unavailable` and the detail `a stored record is damaged`, no row of the page is
returned, and the handle is quarantined with the read's damage fault, as `records_with` answers a row whose body
does not decode or whose record does not hold the entry it was selected by. So over a store of layout 2 that held
a pending event with a cut body, a page that ends ahead of that row answers its rows by both listings, and a page
that reaches it fails by both with the same error and the same fault. The listing does not judge a row's columns
against its body: it reads the columns, so a row whose columns disagree with its body is answered from the
columns. `records_with` compares two of those columns with the body, the key and the source, and answers a
difference in either as damage; it answers the task, the correlation id and the compartment from the body, so a
difference in those three columns of an otherwise valid row gives each listing its own answer with no fault. A
put writes the columns and the body in one statement, so the
two differ only in a file changed outside the adapter. One corner holds no case: a pending event whose body's
level tag is above this binary's and whose compartment cell is null, which `records_with` answers `Refused` with no
fault and the listing answers as damage with a fault. The fill leaves null where the body does not decode as this
binary's, a newer body among them, and where it decodes to an event whose id differs from the row's key or whose
entries do not hold the row's source; a put of this binary writes this binary's level, and `open` refuses a store
whose `meta` row holds a higher form level, so only a file changed outside the adapter holds such a row. Beside
it, the listing reads no body, so it lists a row whose body stands above this binary's form level and whose
compartment cell holds 16 bytes, where `records_with` answers `Refused`: a handle of this binary that stays open
while a later binary raises the store's form level can meet such a row. A later layout step that changes what
the four listed columns mean accounts for such readers.

What the step does with a table the engine refuses. The step's own statements read every row of `record`: the
copy into the new `STRICT` table reads every row and checks each cell's storage class, and it passes a `kind` or
`version` cell that holds no integer, and a `pending_since` cell that holds neither an integer nor null, as a
BLOB, so numeric text and an integral real in those columns fail the copy as a text body does, where the engine
would otherwise turn them into integers. A cell the engine refuses fails `open` with `Failed` at "run the pending
layout steps"; a page the engine reads as corrupt fails `open` with `Damaged`, which names no step, and an I/O
error on a page fails it with `Failed` at the step with the class `Io`. Each of these fails ahead of the step's
`COMMIT`, and the store stays at layout 2, where the
earlier binary opened it and answered damage at the read. "A store that opened yesterday opens today" holds
behind this step for every store that the engine reads whole, within the limit of the step's log budget and its
pager modes in the section on the step's cost, where the store stays at layout 2 as it stood; only a file changed
outside the adapter holds a refused cell. The case of a cell of another storage class at layout 2 pins it, with a
text body, numeric text and an integral real in `version`, an integral real and numeric text in `kind`, and numeric
text and an integral real in `pending_since`.

## What a caller sees

A store of layout 2 takes the step at its next `open` or `from_connection`, unless the step's log budget passes the
frame guard, where that call answers `OpenError::LogBudget` and the store stays at layout 2, or the store runs
under `secure_delete` at 1 or a nonzero `auto_vacuum`, where the call answers `Failed` at "budget the third step's
log" and the store stays at layout 2. Once the step commits, a binary whose
steps end at layout 2 refuses a fresh open of the store with `OpenError::NewerLayout { found: 3, known: 2 }`:
putting the earlier binary back does not undo the step. A service that goes back to an earlier binary restores
the spool, the record store and the blob store as one unit
(`67-one-host-one-user-the-three-stores-restore-as-one-unit.md`), from copies taken with every connection closed.
A handle of the earlier binary that stays open across the step meets the moved `meta` row and schema at its next
commit, which faults the handle at `Phase::Meta`.

## The sentences this entry amends

Each landed entry keeps its bytes; this entry names each sentence it amends and what stands in its place.

| Landed entry and lines | The sentence | What stands in its place |
|---|---|---|
| `36-layout-steps-under-user-version.md`, lines 9 to 11 | "a step only adds a table, a column or an index; a later projection arrives as an added column, a partial index and a bounded backfill outside `open`." | The third step moves every row into a new rowid table, drops the old table with its indexes, makes the twelve indexes again on the new table and fills a column inside `open`'s write transaction. It loses no row, no column and no record. |
| `56-two-general-indexed-reads-and-eight-index-entries.md`, lines 93 and 94 | "the bounded backfill for a later projection (a populated older store is refused, and a backfill waits for the first deployed store)" | A store of layout 2 that holds records takes the third step in `open`, with its fill; a store of layout 1 that holds a record is refused as before. |
| the same entry, lines 54 to 56 | "the measurement against the busy timeout that "Layout steps under `user_version`" asks of the first step that changes `record` moves to the first layout step that changes `record` on a store whose record table holds rows." | The third step is the first that changes `record` on a store whose table holds rows. The section "What the step costs on a store that stands" gives the figures read so far: the busy timeout was read on an earlier build of the step with no fill, and the whole step's times on the step that lands, at `cedc726f`, with the file in the page cache. |
| `37-index-columns-from-index-entries.md`, lines 4 to 6 | "Every put writes all five index columns, set or null: `delivery`, `pending_source`, `pending_correlation` and `open_wait_task` from `index_entries` of the record, and `pending_since` from the event's `created_at` beside its source entry" | A put also writes `pending_compartment` from the event's compartment beside its source entry; like `pending_since` it comes from the event itself and from no entry. |
| `56-two-general-indexed-reads-and-eight-index-entries.md`, lines 47 to 49 | "The landed entry of a source's pending events is answered by `records_with` through the landed index on `(pending_source, pending_since)`, so each page sorts that source's pending events" | The index stands in key order behind the source with `pending_since` among its columns: a page finds its own rows, and the summary reads the same index. |
| the same entry, lines 41 to 43 | "The two time columns take partial indexes on `(column, key)`, so `(column, key) > (?, ?)` seeks to the cursor with no sort of a time group; the six equality columns take single-column partial indexes." | The two time indexes stand as `(column, key, kind)` and the six equality indexes of the second step as `(column, kind, key)`: a rowid table's index entry holds the row's number where the keyed table's held the key, so each index holds the key's columns behind its own, and each read still seeks its cursor with no sort. |
| `82-a-page-of-new-events-ends-the-scan.md`, lines 13 to 15 | "SQLite's `(pending_source, pending_since)` index requires a sort for key-ordered pages, so their cost grows with the source's pending backlog. A key-ordered index would require a layout change" | The same: the third step is that layout change, and a page costs alike at 70 and 700 pending events. |
| `171-pending-events-reads-the-ids-of-a-source-s-pending-events.md`, lines 35 to 40 | "On the SQLite adapter that read runs through the index on `(pending_source, pending_since)`, so each page of `PageLimit::MAX` rows visits the source's whole pending set in that index and sorts the rows past the page's cursor [...] the index on `(pending_source, pending_since)` stays for `pending_event_summary`." | The same: the read runs through `record_pending_source` in key order, and the summary reads that index. |
| `36-one-table-for-all-kinds-with-index-columns.md`, lines 4 to 5 and 9 to 10 | "keyed by `(kind, key)`, `STRICT` and `WITHOUT ROWID`" and "One table keeps a transaction over records of several kinds one engine transaction over one b-tree" | The table is a rowid table with the primary key `(kind, key)` in its own index, `sqlite_autoindex_record_1`; a transaction over records of several kinds stays one engine transaction over that table and its indexes. |
| `293-the-first-use-step-writes-the-log-again-before-it-copies-a-f.md`, lines 349 to 352 | "a cleanly closed store whose log holds one more commit, 4,152 bytes" and "the log's sync at 4,152 bytes" | At layout 3 that fixture's log holds 8,272 bytes, the header and two frames, since one put writes a page of the table and a page of `sqlite_autoindex_record_1`; the figure is this fixture's reading, and the sync's order stands as the entry states it. |
| `363-the-record-store-port-lists-a-source-s-pending-events.md`, lines 98 and 99 | "The in-memory adapter, the SQLite adapter and the simulator's wrapper answer by the default body" | The SQLite adapter answers `pending_of` by a body of its own, the statement pair of this entry; the port's default body stays as it is, and the in-memory adapter and the simulator's wrapper answer by it. |
| `36-a-refused-store-keeps-its-files-as-they-were.md`, lines 12 and 13, and its successor `36-a-refusal-closes-without-the-checkpoint-from-the-first-check.md`, lines 16 and 17 | "A refused handle or connection then closes without the checkpoint, so the main file keeps its bytes and the log keeps every frame it held." and "A refused handle or connection now closes without the checkpoint, so the main file keeps its bytes and the log keeps every frame it holds" | Both hold for every refusal ahead of the third step's emptying of the log. Where the third step is pending on a store of layout 2 and the gate found bytes in the log, the call checks the step's budget without the log and then empties the log with one truncating checkpoint ahead of the migration; a refusal behind that emptying (the engine's refusal of a cell in the step, a busy write lock, the budget under the write lock) leaves the log's committed frames in the main file, every record and version and layout 2 as the log held them, and the log empty. A refusal of the budget ahead of the emptying keeps both files' bytes. The cases `the_third_step_runs_beside_a_log_that_holds_committed_rows_of_layout_2` and `the_third_step_s_budget_is_read_beside_a_log_that_holds_a_commit` hold both roads. |
| `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md`, lines 53 to 55 and 89 and 90 | "Behind the checks, with every pending layout step and the raise of a lower form level committed, and ahead of the handle's making, the call reads the log's entry by its name again" and "A store that the checks refuse keeps its file's and its log's bytes, as the landed refusals promise." | The step runs behind the checks and, on the road of the row above, once more ahead of the third layout step; a store that the checks refuse keeps its file's and its log's bytes as before, and the row above gives what a refusal behind that first emptying leaves. |
| `190-the-store-s-form-level-is-raised-at-open.md`, lines 73 and 74 and line 80 | "Where that policy gives up under a peer's held write lock, the call fails with that step text and the class `Busy` and writes nothing." and "A `Failed` at "run the pending layout steps" of class `Busy` wrote nothing and is retried as it stands." | Both hold but on the road of the rows above, where the call has emptied the log into the main file ahead of the migration's `BEGIN IMMEDIATE`: a busy answer at "run the pending layout steps" follows that write, and the call is retried as it stands. On that road `from_connection` asks for the write lock under the connection's busy timeout, since the emptying's checkpoint restores the caller's timeout and clears a handler the caller installed with `busy_handler`. |
| `293-the-first-use-step-writes-the-log-again-before-it-copies-a-f.md`, lines 126 and 127 | "The checks and any pending layout step read, and a layout step commits, through the log ahead of the step" | The same, but the third layout step on the road of the rows above reads and commits through a log that the call emptied ahead of it; the step of that entry then copies the third step's frames. |
| `190-the-store-s-form-level-is-raised-at-open.md`, lines 22 and 23 | "A new store's `meta` row holds `(1, 2, 2, 0)`. A read refuses a body whose tag, in its shortest varint, is above its kind's level with `Refused`" | A new store's `meta` row holds `(1, 3, 2, 0)`, layout 3. The `Refused` answer holds for a read that decodes the body; `pending_of` decodes none and lists a row whose body's tag stands above its kind's level, as the case `pending_of_lists_an_event_whose_body_stands_above_its_kind_s_level` holds. |

## What the step costs on a store that stands

No store of the first deployment stands when this step lands, so there the step and its fill meet no row. A later
binary's step will meet stores that stand, and this step is the first that changes `record` under
`LEAST_POPULATED` at 2. The figures:

- The step writes every row into the log and syncs it inside the one write transaction. The outside
  measurement's rowid table, a build with no compartment column and no fill, on a store of 1,075 MB (1,024 events
  of 1 MiB), on one host's root volume: 15.4 s in
  each of three runs with the file out of the page cache, and 9.35 s warm. A second connection that asks for the
  write lock is refused busy at 5.0 s there, and the lock is held 5 s from about 0.4 GB on that build and
  workload; the figure gives no bound for the step that lands, which adds the fill. The log peaks at about the
  store's length, and the file doubles and stays doubled. A start that ends inside the step leaves layout 2; where
  the engine's cache spilled frames ahead of the end, the log holds them, up to about the store's length, and a
  killed step on a store that fits the cache can leave the log empty. An `open` that finds a log that holds bytes
  on a store of layout 2 empties it first with one truncating checkpoint, runs the step again and then,
  before it returns the handle, writes the log's committed frames again under the
  write lock, syncs the log and empties it with one truncating checkpoint: that `open` pays the copy of the log
  into the file, which the outside measurement read at 7.99 s for 1,075 MB, and it can fail busy at "empty the
  store's log" with the step already committed. The write and sync ahead of that checkpoint are unmeasured.
- The log's budget. `open` and `from_connection` refuse a log that holds more than `MAX_FRAMES` frames counted at
  536 bytes behind its 32-byte header, about 143.9 GB. Ahead of the third step's copy, under the write lock,
  `migrate` budgets the step's log as the log's bytes at that moment, a 32-byte header and two frames of the
  store's page size and their 24-byte headers for each page of the store and one more. An empty layout-1 store
  runs step 2 in the same transaction. Its starting page count excludes the eight index roots that step creates
  and the pages that hold the expanded schema. For that layout alone the budget reserves 64 additional frames.
  At 512-byte pages and UTF-8, a ten-page layout-1 store produced 25 frames against 21 without that reserve.
  The reopen case checks the combined migration at all eight SQLite page sizes and all three database encodings.
  If the budget exceeds the guard's limit, `OpenError::LogBudget` gives the step, the estimated bytes and the
  limit. The store keeps its starting layout. At layout 1 the estimate includes the existing log. At layout 2,
  `open` first checks the estimate without the log in the read transaction that found the step pending. If it
  fits, `open` empties the log and checks the budget again under the write lock. This lets a layout-2 store
  reopen after an interrupted migration left uncommitted frames. The factor rests on two runs on one host: a store of
  layout 2 of 2,000 subjects, 73 pages of
  4,096 bytes, whose step left a log of 84 frames, 1.15 frames a page, where the budget counts 147; and a store of
  500 subjects and 200 pending events with bodies longer than a page, on overflow pages, 464 pages, whose step, with
  the fill writing every event's compartment, left 443 frames, 0.95 a page, where the budget counts 929. At
  4,096-byte pages the refusal begins at a store of about 66.6 GiB; at the first run's 1.15 frames a page the
  step's log would pass the guard only from about 115 GiB, so the budget can refuse a store up to about 1.7 times
  smaller than one that would have passed, and other record mixes can read another ratio. A store too large to
  move in one step waits for a later step that moves it in parts. The budget holds for a store under
  `secure_delete` off or `FAST` and `auto_vacuum` at 0, the settings of a store that `create` makes and of
  `open`'s connection: under `secure_delete` at 1 the engine writes each page the step frees, and under
  `auto_vacuum` it moves pages at the step's `COMMIT`, and neither has a bound here. The step refuses a store under
  either setting with `Failed` at "budget the third step's log", class `Other`, ahead of its copy, and the store
  stays at layout 2; a caller that adopts a connection with `secure_delete` at 1 sets it to `FAST` or off for the
  call. The case `the_third_step_is_refused_under_full_secure_delete_and_under_auto_vacuum` holds both refusals
  and the step under `FAST`. The budget, `OpenError::LogBudget` and these refusals stand in `src/lib.rs` and
  `src/error.rs` by the lead's ruling of 19 December 2026 on round 1's finding C18, which opened both files of the
  crate for this change.
- The step's index builds sort through the engine's temporary files once an index's entries pass the sorter's
  share of the cache, about 2 MB at the default cache size. On Unix the engine takes the first usable directory
  of the configured temporary directory, `SQLITE_TMPDIR`, `TMPDIR`, `/var/tmp`, `/usr/tmp`, `/tmp` and the working
  directory; that file system can differ from the store's, and the space is about the largest index's entries,
  such as `record_delivery` with one entry an event. Where no directory
  takes them, `open` fails at "run the pending layout steps" ahead of the step's `COMMIT` and the store stays at
  layout 2; the log can already hold frames that the transaction spilled.
- The fill and the whole step, measured at `cedc726f`, the step and the fill as they land, with the file in the
  page cache, by `open` of a store of layout 2 built by SQL, three runs each, release build, host load 0.59 to
  0.86: 15.0 to 15.3 ms at 1,000 small pending events (a file of 389,120 bytes ahead of the step), 559.3 to
  564.2 ms at 100,000 (32,841,728 bytes) and 2,983 to 2,997 ms over 256 pending events of 1,044,602-byte bodies
  (268,668,928 bytes). The fill reads the index in pages of 64. In the same minutes, on the same stores, the
  build at `e338787e`, whose fill held every pending event's pair ahead of its first write and walked the
  table's events, read 14.0 to 14.2 ms, 554.3 to 556.9 ms and 2,960 to 2,987 ms. The two forms were read
  beside each other on an earlier day at host load 1.9 to 2.1, with that earlier fill: form S, the form left,
  at `42a435f9` read 12.6 to 14.8 ms, 490.8 to 533.9 ms and 3,461 to 3,558 ms, and form Ln at `585fb8a2` read
  12.2 to 14.5 ms, 603.6 to 613.4 ms and 3,524 to 3,548 ms. The times include the fill's second write of each
  pending row. The six measures run on stores made at layout 3 and do not see the step.
- With the budget for both pending steps (`5d446529`), three warm-file runs of the same layout-2 fixtures took
  15.3, 10.5 and 14.2 ms for 389,120 bytes; 563.0, 561.1 and 562.4 ms for 32,841,728 bytes; and 2,983.7,
  2,948.8 and 2,973.1 ms for 268,668,928 bytes. The one-minute load average at the start of each open ranged
  from 2.34 to 2.82. Other verification work shared the host. These times describe the migration; they do not
  grade the six measures.

The limit for the step that comes next: a later layout step that makes an index anew on a standing store reads the
whole table under the write lock, so its ticket weighs a read of the file ahead of the lock, or a form that walks
the index's own entries. This step writes every row again, so an `open` that found the log empty leaves the
step's frames in the log, and the adapter's checkpoints in the commits behind it copy them into the file. `body`
stands last in `record`, and a column that a later step adds by `ALTER TABLE ADD COLUMN` stands behind `body` in
each row written after that step, so a read that takes such a column's value from the row follows the body's
overflow pages; a read that reads no body takes such a column from an index that holds it, or its step rebuilds
the table with `body` last. A null value, a row written before that step and a read that takes the column from
an index that holds it read no overflow page for it.

## The form taken, and the readings

The form is Ln. Form S, which kept the keyed table and put the listing's members in the index of pending events,
was built as a draft of its own beside it, and that draft is closed without a merge. The lead named the form on
19 December 2026 from the bench host's readings, by the rule below.

The rule by which the form was ruled (`ask:layout-record-table-form`, with the two forms of
`ask:layout-record-table-form-narrow-index`, both of 18 December 2026), word for word: "A form that reads worse
than the default branch on one of the six measures at the judge's noise bound is out; of two left, the one that
reads better on a measure and worse on none, and Ln at a tie; where both are out, the step goes back to the panel
and the ticket says so." The judge is the measure gate's, and the panel is the campaign's decision panel. The
quoted rule reads the six measures and, among the forms left, the ten-times rows. A ruling of the lead of 19
December 2026 (09:30 UTC, on the measure seat's findings) has the rule, read behind the landing of issue 366, also
read two workloads of the service that no id order moves.

The readings that rule are the measure gate's on the bench host: five runs a side, under drivers that mint every
id from a clock that moves (issue 366), of two helper heads, each a draft merged with the head of issue 366's
pull request, against that head, `f0777ddb5bf90fddb8e741f2df1b323bb005e1fe`. The drafts hold nothing of issue
366, and the gate's own reading of the head that lands comes at the lane's stand step. Every row reads the same
inside the judge's noise bound of 2.0 percent. The two base figures are each reading's own base, S's first.

| Measure | Base | S | Change | Ln | Change |
|---|---|---|---|---|---|
| `burst_intake`, events a second | 2,950.66 and 2,956.42 | 2,944.73 | -0.20 % | 2,955.54 | -0.03 % |
| `oldest_pending_age`, s | 0.634 | 0.634 | +0.00 % | 0.632 | -0.32 % |
| `recovery_throughput`, items a second | 395.28 and 395.61 | 398.42 | +0.80 % | 398.62 | +0.76 % |
| `bytes_per_event`, bytes | 3,828.57 | 3,884.81 | +1.47 % | 3,868.43 | +1.04 % |
| `hot_bytes`, bytes | 382,857,216 | 388,481,024 | +1.47 % | 386,842,624 | +1.04 % |
| `cost_per_accepted_report` | budget | same | | same | |

The rule, applied. No form reads worse on one of the six, so neither is out. On the six both read the same, so
the quoted rule alone takes Ln at its tie. The ten-times rows that rule are the measure seat's, under the clock that moves: the index in key order alone, S and Ln read the same as the default branch on the three time measures at ten times, on scratch trees at `50ee4aed`, and the seat's findings state no count of runs; the builder's rows below, under ids minted at one millisecond and under the host's clock, the lead took as evidence beside them, and they rule nothing. On the two workloads that the lead's ruling adds, Ln reads better than
S and than the default branch on both, and S better than the default branch on the first and within its range
on the second, by the measure seat's readings on its host with the service's own wiring, so ids follow the
host's clock, on scratch trees of each build at `50ee4aed`: one start over 64 arrivals of 65,280 subjects takes
3.0 s under Ln against 5.6 to 6.4 s under S and 30.7 to 31.1 s on the default branch; 64 arrivals behind 64
handled events of that size take 0.81 s under Ln against 1.6 to 2.6 s under S and 1.8 to 3.3 s on the default
branch. The seat's findings give a range for S and the default branch and one figure for Ln, and they state no
count of runs. So Ln is taken by the rule as the ruling reads it, and by the quoted rule's clause for a tie.

The limits stated beside the choice, where Ln costs more than S, by the builder's own readings on its host in the
implement step (the paragraphs below give each case): the file behind 10,000 small records is 12.0 percent
longer than on the default branch, where S's is 1.3 percent longer; 32 new subjects take 72 frames against 52 on
the default branch and 49 under S; 32 new pending tasks take 124 frames against 105 and 113; and the take-in of
one chunk of 30 deliveries writes 23.91, 44.62, 54.84 and 58.62 pages behind 1,920, 19,200, 76,800 and 192,000
stored events, against S's 23.53, 43.97, 53.66 and 56.78 and the default branch's 22.94, 43.38, 52.94 and
56.25. Where Ln costs less: 32 arrivals take 139 frames against 159 on the default branch and under S.

The ruling on the port's read (`ask:port-record-store-pending-of`, and the port's entry
`363-the-record-store-port-lists-a-source-s-pending-events.md`) said that the SQLite adapter answers the listing
from the index alone. The later ruling `ask:layout-record-table-form-narrow-index` amends that sentence for the
adapter: it answers by the index and the row, and reads no body.

The builder's own readings, on its host, five interleaved runs a side of the default branch at `50ee4aed`, form S
at `42a435f9` and form Ln at `585fb8a2`, ranges apart counting as better or worse: under drivers that mint every id of a run at one millisecond, Ln read 3,080 to 3,106 events a second on the deep
burst (2,400 and 800 deliveries a source) against 2,295 to 2,640, and 380.6 to 381.6 and 374.2 to 376.0 items a
second on the recovery driver at 5,120 and 20,480 tasks against 388.1 to 388.5 and 380.4 to 382.7, so 1.8 and
1.5 percent worse, where the outside measurement read Ln 1.59 percent worse at 5,120 tasks; S read
`oldest_pending_age` 0.696 to 0.709 s against 0.685 to 0.688 s and the same on the other rows but one. Under a
scratch clock that gives the kernel the host's elapsed time, S and Ln read the same as the default branch on the
three time measures at the gate's size but Ln's recovery row (393.6 to 394.8 against 395.2 to 395.8), and both
about 1.2 percent under it on the deep burst (3,605 to 3,617 against 3,638 to 3,664); S read 0.6 percent better
on the recovery driver at 5,120 tasks. Every difference under that clock is under 1.3 percent of the median. The
byte pair reads on the builder's host as on the bench host, and `cost_per_accepted_report` reads 15.54 on all
three builds. The lead took these readings as the builder's evidence beside the bench host's; they do not choose
the form.

Two costs that the six measures do not show. First, the intake of a deep burst. The outside measurement read
`burst_intake` at 2,400 pending deliveries a source 4.2 percent worse with the index in key order alone and 10.8
percent worse with the listing's members in the index, on drivers that minted every id of a run at one
millisecond; the measure seat read the index alone, S and Ln the same as the default branch on the three time
measures at the judge's size and at ten times (27 of 27 readings, on scratch trees at `50ee4aed`, with no count of runs stated) once the drivers minted from a clock that moves,
so those rows came from the ids' order and from no cost of the forms. The pages that one chunk of 30 deliveries
writes to the record store's log at its take-in, random delivery keys, with a backlog standing, behind 1,920,
19,200, 76,800 and 192,000 stored events, the builder's own count by the measure seat's case `take_in_pages.rs`, which stands outside this repository:
the default branch 22.94, 43.38, 52.94, 56.25; S 23.53, 43.97, 53.66, 56.78; Ln 23.91, 44.62, 54.84, 58.62. Where
the store keeps up (each chunk put back as handled), S writes as the default branch (19.12, 38.78, 47.69, 50.84)
and Ln 20.62, 42.31, 52.25, 55.00. The record store's trees behind 192,000 pending events hold 21,324 pages on the
default branch, 23,482 under S and 23,179 under Ln. The per-chunk counts equal the measure seat's rows; the seat
counted 21,312, 23,470 and 23,167 pages of the file. Second, small records under a rowid table: the outside
measurement read a file of 10,000 small records 10.8 percent longer, and a new subject and a new pending task 19
and 28 percent more pages, where an arrival writes fewer. The builder's own case (10,000 small records through
the port, a quarter each of tasks, waits, operations and subjects, then 32 commits of each kind on a handle of
its own) read under Ln a file 12.0 percent longer (2,527,232 bytes against 2,256,896), and 72 against 52 frames
for 32 new subjects, 124 against 105 for 32 new pending tasks and 139 against 159 for 32 arrivals; under S a file
1.3 percent longer and 49, 113 and 159 frames. Under Ln a put writes a page of the table and a page of its key
index, `sqlite_autoindex_record_1`, where the keyed table's put wrote one page. Why an arrival writes fewer
frames under Ln: cause not found.

Behind ticket 388's kept update a commit that handles a chunk of 30 pending events writes 3 or 4 frames under
layout 3, and four frames more where the chunk's entries start a new leaf of `record_pending_source`: layout 2
holds the same edge, and layout 3 moves it to other stored counts, since an entry of that index holds four
columns and the rowid (by the builder's runs on its host on 20 December 2026, at 2,160 and 19,200 stored events
of one source under layout 3 and at 1,950 and 2,040 under layout 2), so the case of `tests/handling_pages.rs`
compares the least sum of eight such commits over three stored counts a chunk apart, 31 frames behind 1,920 and
behind 19,200 stored events.
