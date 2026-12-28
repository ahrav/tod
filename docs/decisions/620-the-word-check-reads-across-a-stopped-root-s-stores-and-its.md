# The word check reads across a stopped root's stores and its sink
Area: Operator commands

`tod check <root>` now makes three reads behind its walk of the record store, and refuses a root whose stores and sink are
of different moments. It compares each stored event's payload with its compartment's file, each stored source cursor with
the spool's positions, and each receipt of a confirmed operation with the lines of the private sink. It opens no store, calls
no engine, locks nothing more and writes no byte. This file adds to
`610-the-word-check-judges-a-stopped-root-s-record-store-and-writ.md`, which describes the word.

A copy taken under a running service can hold each store whole with the stores and the sink of different moments. Outside
measurements on one host show it. At `1336a6f62aa1`, 8 of 68 copies by `rsync -a` held an event whose payload no blob file
holds, with 30 or 244 events left pending for good, and 0 of 184 by `cp` and `tar` did. At `c68eefe9b67e`, 35 of 96 copies
held an acknowledged position above a stored cursor. At the same commit, 46 of 388 copies that `tod status` passes held a
confirmed operation whose line the sink lacks, and the next publish takes the same receipt. `tod status` passes the first
and the third state and a start serves them. It refuses the second.

## The order

The word runs as that file states it to the end of its walk, and each end that is no whole root stays. Behind a walk with no
fault the three reads run in the order payload, position, receipt, each to its end. Where one cannot judge, the word ends as
not judged, ahead of any class. The second look at the files comes behind the last read.

## The rows

`read_trees` takes a function of its caller and hands it the values of each table row that it counts, in its one pass. What
the walk judges stays as built. `Stored::row` in `crates/tod/src/serve/across.rs` decodes the body of each event, source
cursor and operation by `tod_core::records::decode` and keeps what the three reads compare. A body of those kinds that does
not decode ends the word as not judged. Rows of other kinds are passed over.

## The reader of another store's file

`read_cells` stands beside `read_trees` in the record store's adapter. It takes the open main file, the open log where one
stands, the application id and the layout number that page 1 has to state, and the names of trees. It hands its caller the
values of each cell of those trees, and the caller answers whether they are its table's.

- The page size is the file's own, by its header, since a compartment's file of 512-byte and one of 1,024-byte pages both
  stand (`227-a-new-compartment-s-file-takes-512-byte-pages.md`).
- `walk` gives the log's valid frames, which are laid over the main file. Each page image is fetched at most once.
- It judges no bound and no order.
- It reads the schema as a tree from page 1. A table is read as one of rowids unless its text ends with `WITHOUT ROWID`.
  Page 1 can be an interior page with no cell, where its one child does not fit beside the file's header.

The caller's `false` is a refusal of the cell and ends the read, and cells can have been handed over ahead of any end. A
rowid column reads as null. A row holds at most 19 values, the bound of the walk. The order of the cells is no key order.

It ends as not judged, with the reasons of `NotJudged`: `Layout` with the number at another layout; `Header` at another
application id, or where another word that the walk of the record store holds page 1 to differs (the versions of the file
format, the schema format, the encoding, the count of pages); `PageSize` at a size that the engine does not take, or where
the laid-over page 1 states another size than the main file; `Log` where `walk` answers nothing; `Schema` where a named tree
is absent; `Read` for a failed read; and the new reason `Page` with the page's number. A page ends so where it does not read
as its tree's, states more cells than the engine admits, is reached twice, or holds a cell that passes into another page or
that the caller refuses. A size that the engine would write in fewer bytes does not read, as in the walk.

`609-a-reader-walks-the-record-store-s-table-and-each-index-of-a.md` says that a third reader of pages brings one shared
reader. `Laid` is that reader for the walk and for `read_cells`: it opens the laid-over file, checks page 1 and fetches each
page once. The landed `rows` read keeps its own, since the four reads of a pair stay as built.

The expected numbers stand in the binary's crate, which sees both adapters. A constant assertion ties the spool's layout to
`tod_intake_spool::LAYOUT`. No adapter shows a compartment's layout 1 or the two application ids, and the case of a whole
root holds them.

## The three reads

| Class | What fails | Counts |
|---|---|---|
| `payload` | an event whose payload hash does not stand in the unique index on `hash` of its own compartment's file | `unheld`, and `pending` for those of them that are pending |
| `position` | a stored source cursor above the spool's last position of its source, or one that `covered` of `crates/tod/src/serve/wire.rs` does not take | `apart` |
| `receipt` | a receipt of a confirmed operation above the sink's whole lines | `lineless` |
| `shared` | a receipt of a confirmed operation that an earlier one holds | `shared` |

*Held.* A payload in the log alone, in a whole commit, is held. An event whose compartment has no file is not held, and a
hash in another compartment's file holds nothing. Every stored event is read, a handled one too.

*Positions.* The word takes each stored cursor by its own source's name, with no fixed list. A source with no row in the
spool takes the position of the table `base` for its last and its acknowledged position. The word calls `covered` itself, the
function by which a start compares them, so the exception for a spool that acknowledged nothing holds here too. What the
source has left is computed as `IntakeSpool::left` computes it. A table `base` with no row, and a source whose two positions are
not negative and stand outside the ranges that `IntakeSpool::range` admits, are `a read failed: invalid data`. A negative
position, and a base that is no multiple of 2^20, are values that the page's table does not take: `page <n>`.

*Receipts.* The word reads the sink once, in pieces. A receipt is the `<n>` of `line-<n>`, the line's ordinal from 1 in
digits with no leading 0, compared as a number. An operation stored `Confirmed` to `private` with no receipt, or with one of
another form or above 2^64 - 1, ends the word as not judged. A part line, the bytes behind the last line end, is counted and
is no refusal alone.

A root with no entry `spool` and no entry `sink.jsonl` does not serve. The second and the third read are not owed, and
`serves=0` says so. A root with one of the two, or a `spool` with no `spool.db`, is not judged.

## The files

Each file of a read is opened beneath the lock's own descriptor, as the record store's two are, and has to be a regular file.
The two looks at the record store's three names now cover more (`across::stamps`): the main file, the log and the index file
of every store that the word lists, the directories `blobs` and `spool`, and `sink.jsonl`. A file made or removed in one of
the two directories moves the directory's time of change, so a compartment's file that a read finds absent is covered. A name
in `blobs` or `spool` that no read opens moves it too, and the word then ends as not judged.

## The lines

A pass, on standard output at status 0, is the line of a whole root with eleven members behind its last:

    check records=whole pages=<n> frames=<n> rows=<n> indexes=14 events=<n> unheld=0 pending=0 serves=<0|1> cursors=<n> apart=0 lines=<n> part=<n> receipt=<n> lineless=0 shared=0

A refusal, on standard error at status 1, holds the eleven members with the counts as read and the first class of the table
above whose count is above 0. Where `apart` is above 0, the positions of the first stored cursor that fails, in the walk's
order, follow:

    tod check: events=<n> unheld=<n> pending=<n> serves=<0|1> cursors=<n> apart=<n> lines=<n> part=<n> receipt=<n> lineless=<n> shared=<n> class=<class> cursor=<n> acked=<n> last=<n>

`events` and `cursors` count the stored rows, `lines` the whole lines, `part` the part line's bytes, and `receipt` is the
highest receipt or 0. Not judged, on standard error at status 1, is `tod check: not judged: ` and the first of `a stored
body`; `the spool or the sink`, or `a read failed: <kind>` where the look at the two fails; `blobs: ` or `spool: ` with a
reason of the reader or `page <n>`; `a receipt`; `sink: a read failed: <kind>`; and `a file changed under the walk`.

No member of the word's earlier lines changes its bytes or its place, and the statuses stay. A later ticket may add a member
behind `shared`, on both lines, and changes none that stands. A count and a position are numbers. No line holds a key, a
hash, a path, a source's name or an engine's message.

## The caller

The word's function calls the three reads once, and nothing else calls them. A case holds this by the sources. Neither a
start nor `tod status` makes them, so no serving path changes. The change adds one parameter to `read_trees`, whose one
caller is the word.

## The cases

They stand in `crates/tod/tests/serve.rs`, in the module `across_the_stores_and_the_sink`, over the built binary. Each run of
the word compares every entry of the case's directory ahead of it and behind it. Each made root is copied, and the five
members that a pass holds at 0 equal the counts that the case takes on the copy through the adapters.

| Case | What it holds |
|---|---|
| `an_event_whose_payload_its_compartment_s_file_lacks_is_refused_as_payload` | an earlier compartment beside a later record store; a payload in the log alone; that log cut short of its last commit, with a handled event; no file of the compartment |
| `a_payload_in_the_file_of_another_compartment_alone_is_not_held` | two compartments |
| `a_cursor_apart_from_the_spool_s_positions_is_refused_as_position` | an earlier record store beside a later spool; an earlier spool, once with no row of the source; an acknowledgement that stands in the spool's log alone |
| `a_cursor_that_a_start_takes_passes` | a spool with unread deliveries; a cursor above the acknowledged position with its deliveries stored; a root behind `tod replace-spool`; a start takes both |
| `each_stored_cursor_is_read_against_the_positions_of_its_own_source` | a second source under another name |
| `a_receipt_above_the_sink_s_whole_lines_or_on_two_operations_is_refused` | the sink cut at a line's end and inside its last line; a lost line behind a later publish |
| `receipts_are_numbers_a_part_line_alone_passes_and_the_first_class_is_named` | ten receipts over nine lines; a part line of no confirmed operation; three classes on one root |
| `a_root_that_a_read_across_does_not_judge_ends_with_its_reason` | a stored body, the spool or the sink, a receipt, a failed read of each store and of the sink, another layout, a page that does not read; each beside a control. A reason ahead of a class, a torn walk ahead of the reads, and a root that does not serve |
| `the_reads_across_have_one_caller_by_the_sources` | the one call of each function, and the reads ahead of the second look |

The unit cases of `across.rs` hold the sink's count over a reader that hands out small pieces, the forms of a receipt, a full
and drained spool, and the comparison of the two looks. Those of `crates/tod-store-sqlite/src/tests/cells.rs` hold
`read_cells` against the engine's rows at four page sizes, each reason, the most bytes that a cell keeps, and the reads: one
walk of a log and each page fetched at most once. `each_counted_row_is_handed_over_with_its_kind_and_its_body` holds what
`read_trees` hands over. The word's own lines for `the first page`, `the schema page`, `the log` and `page size <n>` of a
compartment or the spool have no case, and neither has a file that changes while the word reads.

## Limits

- The reads compare the files of one root with each other. The word is handed no record of a sender, so a root that lacks a
  whole acknowledged delivery in every store alike passes. A later ticket adds that comparison. Until it lands it is an
  operator's act.
- They tell no payload of a record other than an event. A hash that stands is no proof that a read answers its bytes.
- Behind a start that published on, the highest receipt is silent and `shared` alone tells the root.
- A sink of a later moment than the record store passes. `lines` above `receipt` is its one sign, and an operation that was
  sent and not yet confirmed shows the same.
- A destination outside the root is not read, and neither are the deliveries between a cursor and the acknowledged position.
- A copy of a stopped root gains no refusal by these reads.
- A start does not make the third read. Whether it does is a ticket of its own, behind the decision panel's ruling.
- The limits that the file of ticket 610 states on the host's page cache hold for these reads.
- The word holds in memory one entry for each payload hash of an event, one for each receipt and one for each cursor.

## The sentences of landed entries that this change ends

Each stands whole in its own file, which keeps its bytes. What holds now stands behind it.

`610-the-word-check-judges-a-stopped-root-s-record-store-and-writ.md`:

- "`tod check <root>` judges a stopped root's record store and leaves the root as it found it." It also compares the root's
  stores and its sink with each other.
- "It reads the inode, the length and the time of change of the record store's main file, of its log and of its index file
  (`stores::stamps`)." It reads those of the files and directories under "The files" as well.
- "It reads the three names of step 5 again. Where one moved, the root is not judged." It reads all of them again, behind the
  last of the three reads.
- "No other store's files are compared." They are.
- "The word opens the two files for reading, with no engine." It opens the main file and the log of the spool and of each
  compartment that an event names, and the sink, in the same way.
- "It holds the lock for the four reads and the walk." It holds it for the three reads as well.
- "It passes a whole copy of an earlier moment and a root that lacks whole files." It refuses a root that lacks the file of an
  event's compartment, and does not judge one that lacks the spool or the sink alone. The rest holds.
- The row "| not judged | 1 | `tod check: not judged: ` and one of `no record store`, `page size <n>`, `layout <n>`, `the first page`, `the schema page`, `the log`, `a read failed: <kind>` and `a file changed under the walk` |". The forms under "The lines" join it.
- "The line of a whole root goes to standard output, and every other line goes to standard error with nothing on standard
  output." That holds. The row of a whole root, "`check records=whole pages=<n> frames=<n> rows=<n> indexes=14`", has eleven
  members more, and a refusal by one of the three reads is a further end at status 1.
- "A file that changed under the walk is told ahead of what the walk answered." It is. It is told behind the reasons of the
  three reads.
- "It reads no page of the spool or of a compartment beyond the four reads of each pair." It reads the trees `base` and
  `source` of the spool and the index of the hashes of each compartment that an event names. "It walks the record store alone."
  stays.
- "It reads nothing across the stores and the sink: whether the blob store holds every stored event's payload, whether the
  spool's acknowledged position agrees with the stored cursor, or whether the highest receipt of a confirmed operation stands
  among the whole lines of the private sink. A copy taken under a running service can differ in each and pass. The two pages
  say so beside the word, until a later ticket adds those reads behind the walk." This is that ticket. The two pages say what
  the reads tell and the first limit above.
- "For the word status 0 is an answer: the record store is whole." It also says that the three reads found no difference.
- "For the word status 1 is also a torn root, a told pair and a root that is not judged." And a root of different moments.
- "The word walks them once more, and the record store's log twice." It walks the log of the spool, and of each compartment
  that an event names, twice as well.
- "On a laid copy the word is a guard of the record store beside it, and of no other part." It also guards what the three
  reads compare.
- Under "What waits": "The reads across the stores and the sink that "Limits" names, behind the walk." They wait no longer.

`609-a-reader-walks-the-record-store-s-table-and-each-index-of-a.md`:

- "The function takes the open main file and, where one stands, the open log." It also takes the function that each counted
  row is handed to.
- "Six functions of `rows.rs` serve both readers: `page_at`, `pointers`, `leaf`, `integer`, `varint` and `four`." Five do:
  `page_at` serves the landed `rows` read alone. `pointers`, `integer`, `varint` and `four` serve `read_cells` too.
- "A third reader of pages, or a layout step that changes both, brings one shared reader." `read_cells` is the third, and it
  shares `Laid` with the walk. The `rows` read stays apart.

`583-a-whole-copy-of-the-data-directory-is-taken-with-the-service.md`:

- "So status 0 behind a put-back says nothing of the blob store where single files were laid." That holds for `tod status`.
  Status 0 of `tod check` says that the hash of each stored event's payload stands in its compartment's file.

## What waits

- The comparison with a sender's record of its acknowledged deliveries.
- The third read in a start.
- A play of the runbook's lines on the word.
