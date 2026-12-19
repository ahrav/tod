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
`pending_compartment` null; drops `record`, which drops its indexes; renames `record_rows` to `record`; and makes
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
null, and the step commits: the fill adds no refusal of `open`. The fill is tied to the third step's text, so the
test seam's step lists keep their meaning, `create` runs it over no row, and a store at layout 3 never meets it
again.

The listing. `SqliteStore` answers `pending_of` by a statement pair of its own, a first page and a continuation
behind an exclusive key, in the form of the adapter's other paged statements. It selects `key`,
`pending_event_task`, `pending_correlation` and `pending_compartment` through `record_pending_source`, for
`pending_source` equal to the source's bytes and the event kind, in key order, with the page's limit, and reads
no body and no version of a listed row. The engine finds the page by the index and reads the task, the
correlation id and the compartment from each listed row; the body is the row's last column, and a large body
stands on overflow pages that this read does not follow: the case `a_page_of_pending_events_reads_no_body` holds
the bytes that a page reads over large bodies within 64 KiB of the bytes it reads over small ones. Each id is
built from its cell by `Key::from_bytes` of the kind whose key that id is, since the ids' constructors from bytes
are private to the core crate. A row whose key,
task or correlation cell holds no id, or whose compartment cell holds null or no 16 bytes, is damage: the whole
read fails with `PortErrorKind::Unavailable` and the detail `a stored record is damaged`, no row of the page is
returned, and the handle is quarantined with the read's damage fault, as `records_with` answers a row whose body
does not decode or whose record does not hold the entry it was selected by. So over a store of layout 2 that held
a pending event with a cut body, a page that ends ahead of that row answers its rows by both listings, and a page
that reaches it fails by both with the same error and the same fault. The listing does not judge a row's columns
against its body: it reads the columns, so a row whose columns disagree with its body is answered from the
columns, where `records_with` answers it as damage. A put writes the columns and the body in one statement, so the
two differ only in a file changed outside the adapter. One corner holds no case: a pending event whose body's
level tag is above this binary's and whose compartment cell is null, which `records_with` answers `Refused` with no
fault and the listing answers as damage with a fault. The fill leaves null only where the body does not decode as
this binary's, a put of this binary writes this binary's level, and `open` refuses a store whose `meta` row holds
a higher form level, so only a file changed outside the adapter holds such a row.

What the step does with a table the engine refuses. The step's own statements read every row of `record` (the
copy into the new `STRICT` table reads and checks every row), so a store whose table holds a page or a cell that
the engine refuses fails in `open` at "run the pending layout steps", and the store stays at layout 2, where the
earlier binary opened it and answered damage at the read. "A store that opened yesterday opens today" holds
behind this step for every store that the engine reads whole; only a file changed outside the adapter holds a
refused cell. The case of a cell of another storage class at layout 2 pins it.

## The sentences this entry amends

Each landed entry keeps its bytes; this entry names each sentence it amends and what stands in its place.

| Landed entry and lines | The sentence | What stands in its place |
|---|---|---|
| `36-layout-steps-under-user-version.md`, lines 9 to 11 | "a step only adds a table, a column or an index; a later projection arrives as an added column, a partial index and a bounded backfill outside `open`." | The third step drops an index and makes it again, fills a column inside `open`'s write transaction and, in form Ln, moves every row into a rowid table. It loses no row, no column and no record. |
| `56-two-general-indexed-reads-and-eight-index-entries.md`, lines 93 and 94 | "the bounded backfill for a later projection (a populated older store is refused, and a backfill waits for the first deployed store)" | A store of layout 2 that holds records takes the third step in `open`, with its fill; a store of layout 1 that holds a record is refused as before. |
| the same entry, lines 54 to 56 | "the measurement against the busy timeout that "Layout steps under `user_version`" asks of the first step that changes `record` moves to the first layout step that changes `record` on a store whose record table holds rows." | The third step is the first that changes `record` on a store whose table holds rows; the figures of the section "What the step costs on a store that stands" are that measurement. |
| `37-index-columns-from-index-entries.md`, lines 4 to 6 | "Every put writes all five index columns, set or null: `delivery`, `pending_source`, `pending_correlation` and `open_wait_task` from `index_entries` of the record, and `pending_since` from the event's `created_at` beside its source entry" | A put also writes `pending_compartment` from the event's compartment beside its source entry; like `pending_since` it comes from the event itself and from no entry. |
| `56-two-general-indexed-reads-and-eight-index-entries.md`, lines 48 to 50 | "The landed entry of a source's pending events is answered by `records_with` through the landed index on `(pending_source, pending_since)`, so each page sorts that source's pending events" | The index stands in key order behind the source with `pending_since` among its columns: a page finds its own rows, and the summary reads the same index. |
| `82-a-page-of-new-events-ends-the-scan.md`, lines 13 to 15 | "SQLite's `(pending_source, pending_since)` index requires a sort for key-ordered pages, so their cost grows with the source's pending backlog. A key-ordered index would require a layout change" | The same: the third step is that layout change, and a page costs alike at 70 and 700 pending events. |
| `171-pending-events-reads-the-ids-of-a-source-s-pending-events.md`, lines 35 to 40 | "On the SQLite adapter that read runs through the index on `(pending_source, pending_since)`, so each page of `PageLimit::MAX` rows visits the source's whole pending set in that index and sorts the rows past the page's cursor [...] the index on `(pending_source, pending_since)` stays for `pending_event_summary`." | The same: the read runs through `record_pending_source` in key order, and the summary reads that index. |
| `36-one-table-for-all-kinds-with-index-columns.md`, lines 4 to 5 and 9 to 10 | "keyed by `(kind, key)`, `STRICT` and `WITHOUT ROWID`" and "One table keeps a transaction over records of several kinds one engine transaction over one b-tree" | The table is a rowid table with the primary key `(kind, key)` in its own index, `sqlite_autoindex_record_1`; a transaction over records of several kinds stays one engine transaction over that table and its indexes. |

## What the step costs on a store that stands

No store of the first deployment stands when this step lands, so there the step and its fill meet no row. A later
binary's step will meet stores that stand, and this step is the first that changes `record` under
`LEAST_POPULATED` at 2. The figures:

- The step writes every row into the log and syncs it inside the one write transaction. The outside
  measurement's rowid table on a store of 1,075 MB (1,024 events of 1 MiB), on one host's root volume: 15.4 s in
  each of three runs with the file out of the page cache, and 9.35 s warm. A second connection that asks for the
  write lock is refused busy at 5.0 s there, and the lock is held 5 s from about 0.4 GB. The log peaks at the
  store's length, and the file doubles and stays doubled. A start that ends inside the step leaves layout 2 and a
  log of up to the store's length, and the next open runs the step again. The store's next commit then copies the
  log into the file: 7.99 s for 1,075 MB.
- The fill and the whole step, measured on this ticket's builds with the file in the page cache, by `open` of a
  store of layout 2 built by SQL, three runs each, release build, host load 1.9 to 2.1: 12.2 to 14.5 ms at 1,000
  small pending events (a file of 389,120 bytes ahead of the step), 603.6 to 613.4 ms at 100,000 (32,841,728
  bytes) and 3,524 to 3,548 ms over 256 pending events of 1,044,602-byte bodies (268,668,928 bytes). Form S, the
  form left, read 12.6 to 14.8 ms, 490.8 to 533.9 ms and 3,461 to 3,558 ms on the same stores. The six measures
  run on stores made at layout 3 and do not see the step.

The limit for the step that comes next: a later layout step that makes an index anew on a standing store reads the
whole table under the write lock, so its ticket weighs a read of the file ahead of the lock, or a form that walks
the index's own entries. This step writes every row again, so an `open` that found the log empty leaves the
step's frames in the log, and the adapter's checkpoints in the commits behind it copy them into the file.

## The form taken, and the readings

The form is Ln. Form S, which kept the keyed table and put the listing's members in the index of pending events,
was built as a draft of its own beside it, and that draft is closed without a merge. The lead named the form on
19 December 2026 from the bench host's readings, by the rule below.

The rule by which the form was ruled (`ask:layout-record-table-form`, with the two forms of
`ask:layout-record-table-form-narrow-index`, both of 18 December 2026), word for word: "A form that reads worse
than the default branch on one of the six measures at the judge's noise bound is out; of two left, the one that
reads better on a measure and worse on none, and Ln at a tie; where both are out, the step goes back to the panel
and the ticket says so." The judge is the measure gate's, and the panel is the campaign's decision panel. The
rule also reads the two workloads that the ticket's decided entries name, which no id order moves.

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

The rule, applied. No form reads worse on one of the six, so neither is out. Of the two, the one that reads
better on a measure or on one of the two workloads and worse on none is taken. On the six both read the same. On
the two workloads Ln reads better on both and S on neither, by the measure seat's readings on its host with the
service's own wiring, so ids follow the host's clock: one start over 64 arrivals of 65,280 subjects takes 3.0 s
under Ln against 5.6 to 6.4 s under S and 30.7 to 31.1 s on the default branch; 64 arrivals behind 64 handled
events of that size take 0.81 s under Ln against 1.6 to 2.6 s under S and 1.8 to 3.3 s on the default branch. So
Ln is taken by the rule, and not by its clause for a tie.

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
adapter under form Ln: the adapter answers by the index and the row, and reads no body.

The builder's own readings, on its host, five interleaved runs a side of the default branch at `50ee4aed`, form S
and form Ln, ranges apart counting as better or worse: under drivers that mint every id of a run at one millisecond, Ln read 3,080 to 3,106 events a second on the deep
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
measures at the judge's size and at ten times (27 of 27 readings) once the drivers minted from a clock that moves,
so those rows came from the ids' order and from no cost of the forms. The pages that one chunk of 30 deliveries
writes to the record store's log at its take-in, random delivery keys, with a backlog standing, behind 1,920,
19,200, 76,800 and 192,000 stored events, the builder's own count by the measure seat's case `take_in_pages.rs`:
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
