# The word check reads across a stopped root's stores and its sink
Area: Operator commands

`tod check <root>` now makes three reads behind its walk of the record store. It refuses a root where a stored event's
payload is not held, a stored cursor stands apart from the spool's positions, or a receipt stands above the sink's whole
lines or on two operations. It compares each stored event's payload with its compartment's file, each stored source cursor with
the spool's positions, and each receipt of a confirmed operation with the lines of the private sink. It opens no store, calls
no engine, locks nothing more and writes no byte. This file adds to
`610-the-word-check-judges-a-stopped-root-s-record-store-and-writ.md`, which describes the word.

A copy taken under a running service can hold each store whole with the stores and the sink of different moments. Outside
measurements on one host show it. At `1336a6f62aa1`, 8 of 68 copies by `rsync -a` held an event whose payload no blob file
holds, with 30 or 244 events left pending for good, and 0 of 184 by `cp` and `tar` did. At `c68eefe9b67e`, 35 of 96 copies
held an acknowledged position above a stored cursor. At the same commit, 46 of 388 copies that `tod status` passes held a
confirmed operation whose line the sink lacks, and the next publish takes the same receipt. `tod status` passes the first
and the third state and a start serves them. It refuses the second. Both commits are older than `tod check`, so these counts
show the states that a copy can hold and nothing of what the three reads find.

## The order

The word runs as that file states it to the end of its walk, and each end that is no whole root stays. Behind a walk with no
fault it looks at the spool and the sink, and holds the main files that the reads would open against its list ("The files").
Then the three reads run in the order payload, position, receipt, each to its end. Where one cannot judge, the word ends as
not judged, ahead of any class. The second look at the files comes behind the last read.

## The rows

`read_trees` takes a function of its caller and hands it the values of each table row that it counts, in its one pass. What
the walk judges stays as built. `Stored::row` in `crates/tod/src/serve/across.rs` decodes the body of each event, source
cursor and operation by `tod_core::records::decode` and keeps what the three reads compare. A body of those kinds that does
not decode ends the word as not judged. Rows of other kinds are passed over.

## The reader of another store's file

`read_cells` stands beside `read_trees` in the record store's adapter. It takes the open main file, the open log where one
stands, the application id and the layout number that page 1 has to state, and the trees, each by its name and its kind
(`TreeKind`: a table of rowids, a table without them, an index). It hands its caller the values of each cell of those trees,
and the caller answers whether they are its table's.

- The page size is the file's own, by its header, since a compartment's file of 512-byte and one of 1,024-byte pages both
  stand (`227-a-new-compartment-s-file-takes-512-byte-pages.md`).
- `walk` gives the log's valid frames, which are laid over the main file. Each page image is fetched at most once.
- It judges no bound and no order. It follows a tree, the schema's too, to the 20 levels that the engine and the walk take
  (`DEPTH`).
- It reads the schema as a tree from page 1. A named tree has one row there, of its kind's type and with a root from 1 to
  2^32 - 1. The caller states the kind, and the reader takes nothing from the row's SQL text. A row of another name is passed
  over. Page 1 can be an interior page with no cell, where its one child does not fit beside the file's header.

The trees are read in the order of the caller's list, each to its end ahead of the next. The cells of one tree come in no key
order. The caller's `false` is a refusal of the cell and ends the read, and cells can have been handed over ahead of any end.
A record holds at most 19 values, the bound of the walk, and a rowid column reads as null in it. For a table of rowids the
row's id stands behind the record's values, as one value more. A table without rowids and an index hand over the record's
values alone, and the rowid of an index entry is part of its record.

On a small page a spool source record can extend onto one overflow page. For a table without rowids, the reader joins the
local bytes to that page before decoding the record. The largest supported overflow record holds a 256-byte source name,
two eight-byte positions and a five-byte header. The overflow page comes from the same laid-over file, must end the chain,
and counts toward the same one-fetch limit. Other tree kinds require the entire record to fit on the tree page. An interior
cell of a rowid table must contain both the child pointer and the complete separator rowid.

It ends as not judged, with the reasons of `NotJudged`:

- `Layout` with the number at another layout.
- `Header` at another application id, or where another word that the walk of the record store holds page 1 to differs: the
  engine's magic, the versions of the file format, the kept bytes and the payload fractions, the schema format, the encoding.
  A count of pages in page 1 is taken where it is above 0 and the page's two change counters agree. It then ends as `Header`
  where it is above the laid-over file's count, and is the count of pages where it is not.
- `PageSize` at a size that the engine does not take, or where the laid-over page 1 states another size than the main file.
- `Log` where `walk` answers nothing, and `Read` for a failed read.
- `Schema` where the whole schema has no row of a named tree as above, or a row under a named tree's name that is not taken as
  its root. `known` counts the trees with a root. `other` counts the rows that are not taken: one of another type, one whose
  integer root is outside that range, and each one behind the first that fits. A row of another name counts in neither.
- `Page`, the new reason, with the page's number. A page ends so where it does not read as its tree's, states more cells than
  the engine admits, is reached twice, stands below the 20 levels, or holds a cell that passes into another page or that the
  caller refuses. A row of the schema that is other than five values with a text type, a text name and an integer root ends so
  too, whatever its name, with the page that holds it, ahead of `Schema`. The reader decodes the row's table name and its SQL
  and compares neither: the SQL is null for an automatic index. A size that the engine would write in fewer bytes does not
  read, as in the walk.

`609-a-reader-walks-the-record-store-s-table-and-each-index-of-a.md` says that a third reader of pages brings one shared
reader. `Laid` is that reader for the walk and for `read_cells`: it opens the laid-over file, checks page 1 and fetches each
page once. The landed `rows` read keeps its own, since the four reads of a pair stay as built.

The expected numbers stand in the binary's crate, which sees both adapters. A constant assertion ties the spool's layout to
`tod_intake_spool::LAYOUT`. No adapter shows a compartment's layout 1 or the two application ids, and the case of a whole
root holds them.

## The three reads

| Class | What fails | Counts |
|---|---|---|
| `payload` | an event whose payload hash does not stand in the unique index on `hash` of its own compartment's file | `unheld`, and `pending_unheld` for those of them that are pending |
| `position` | a stored source cursor above the spool's last position of its source, or one that `covered` of `crates/tod/src/serve/wire.rs` does not take | `apart` |
| `receipt` | a receipt of a confirmed operation above the sink's whole lines | `lineless` |
| `shared` | a receipt of a confirmed operation that an earlier one holds | `shared` |

*Held.* A payload in the log alone, in a whole commit, is held. An event whose compartment has no file is not held, and a
hash in another compartment's file holds nothing. Every stored event is read, a handled one too. The file has to be its
compartment's own: the word reads its table `meta` ahead of the index, and takes a hash only behind one row with the
compartment's 16 bytes. Another compartment's bytes, a second row, a hash with no such row ahead of it, and an entry of the
index that is no hash of 32 bytes beside a rowid are `page <n>`. If the file exists but both `meta` and the index are empty,
the word reports `blobs: a read failed: invalid data`: it cannot establish which compartment owns the file.

*Positions.* The word takes each stored cursor by its own source's name, with no fixed list. A source with no row in the
spool takes the position of the table `base` for its last and its acknowledged position. The word calls `covered` itself, the
function by which a start compares them, so the exception for a spool that acknowledged nothing holds here too. What the
source has left is computed as `IntakeSpool::left` computes it. A table `base` with no row, and a source whose two positions are
not negative and stand outside the ranges that `IntakeSpool::range` admits, are `a read failed: invalid data`. Values that
the page's table does not take are `page <n>`: a negative position, a base of 0 or one that is no multiple of 2^20, a second
row of `base`, a second row under one source's name, and a row of another form. The one row of `base` and of `meta` has the
id 1, as the two stores' own opens have it, and another id is a value that the table does not take.

*Receipts.* The word reads the sink once, in pieces. A receipt is the `<n>` of `line-<n>`, the line's ordinal from 1 in
digits with no leading 0, compared as a number. An operation stored `Confirmed` to `private` with no receipt, or with one of
another form or above 2^64 - 1, ends the word as not judged. A part line, the bytes behind the last line end, is counted and
is no refusal alone.

A root with no entry `spool` and no entry `sink.jsonl` does not serve. The second and the third read are not owed, and
`serves=0` says so. A root with one of the two, or a `spool` with no `spool.db`, is not judged.

## The files

Each file of a read is opened beneath the lock's own descriptor, as the record store's two are, and has to be a regular file.
The two looks at the record store's four names now cover more (`across::stamps`): the main file, the log, the index file and
the rollback journal of every store that the word lists, the directories `blobs` and `spool`, and `sink.jsonl`. A file made
or removed in one of the two directories moves the directory's time of change, so a compartment's file that a read finds
absent is covered. A name in `blobs` or `spool` that no read opens moves it too, and the word then ends as not judged.

A file made behind the word's list and ahead of the first look has no stamp of its own, and no comparison of a pair read it.
So ahead of the first read, behind the look at the spool and the sink, the word ends as `a file changed under the walk` where
a main file that a read would open stands and the list lacks it. The names are compared as whole paths beneath the one data
directory. A file made later moves its directory's time of change.

The branch of ticket 610 hardened the word behind the first form of this file, and the three reads stand on that form. They
run behind its opens of each name of a listed store, so an entry of the spool or of a compartment that is no regular file ends
the word as `a read failed: <kind>` with no store's name, a rollback journal beside one ends it as `a rollback journal`, and
both looks read that fourth name of each listed store. `read_cells` takes the walk's refusal of a log of another format
version and of the engine's lock page, which it reckons from the file's own page size, and it passes the auto-vacuum word,
which the walk refuses, since the spool's adapter opens a file with a map of pointers. The second look, the stamps of the
record store's two open handles and the name `records` are compared behind the last of the three reads.

## The lines

A pass, on standard output at status 0, is the line of a whole root with eleven members behind its last:

    check records=whole pages=<n> frames=<n> rows=<n> indexes=14 events=<n> unheld=0 pending_unheld=0 serves=<0|1> cursors=<n> apart=0 lines=<n> part=<n> receipt=<n> lineless=0 shared=0

A refusal, on standard error at status 1, holds the eleven members with the counts as read and the first class of the table
above whose count is above 0. Where `apart` is above 0, the positions of the first stored cursor that fails, in the walk's
order, follow:

    tod check: events=<n> unheld=<n> pending_unheld=<n> serves=<0|1> cursors=<n> apart=<n> lines=<n> part=<n> receipt=<n> lineless=<n> shared=<n> class=<class> cursor=<n> acked=<n> last=<n>

`events` and `cursors` count the stored rows, `lines` the whole lines, `part` the part line's bytes, and `receipt` is the
highest receipt or 0. The lead renamed the member `pending` to `pending_unheld` on 28 December 2026, ahead of the line's
landing, since it counts the pending events whose payload is not held and so reads 0 at every good end, while `tod status`
prints `pending` for all pending events of a source.

Not judged, on standard error at status 1, is `tod check: not judged: ` and the first of `a stored
body`; `the spool or the sink`, or `a read failed: <kind>` where the look at the two fails; `a file changed under the walk`
where a main file that a read would open stands and the list lacks it, or `a read failed: <kind>` where the look at such a
name fails; `blobs: ` or `spool: ` with a reason of the reader or `page <n>`; `a receipt`; `sink: a read failed: <kind>`; and
`a file changed under the walk` at the second look.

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
| `a_root_that_a_read_across_does_not_judge_ends_with_its_reason` | a stored body, the spool or the sink, a receipt, a failed open of a log of each store and of the sink, another layout of each store, another compartment's file under an event's compartment, a second row of `meta`, of `base` and of a source, a page that does not read; each beside a control. A reason ahead of a class, a torn walk ahead of the reads, and a root that does not serve |
| `the_first_reason_is_told_where_two_reads_do_not_judge_a_root` | a missing sink takes precedence over a blob layout error; a missing spool base takes precedence over a missing receipt |
| `a_reason_of_the_third_read_is_told_ahead_of_the_class_of_the_second` | an invalid receipt or unreadable sink takes precedence over a cursor mismatch |
| `a_file_of_another_application_id_and_a_spool_of_another_layout_are_not_judged` | the complete `blobs: the first page` and `spool: the first page` refusals for a different application id, and `spool: layout 2` for a different layout |
| `a_name_made_in_the_spool_s_directory_moves_the_look_at_the_files` | creating or removing an entry changes the spool directory's stamp |
| `the_reads_across_have_one_caller_by_the_sources` | the one call of each function, and what the two looks read. `the_word_keeps_the_order_of_its_steps_and_is_the_reader_s_one_caller_by_the_sources` holds the reads ahead of the second look |

The unit cases of `across.rs` hold the sink's count over a reader that hands out small pieces, the forms of a receipt, a full
and drained spool, the comparison of the two looks, a store file that the list lacks, which ends the word with no file opened,
and `a read failed: <kind>` for a failed look at the spool. Those of `crates/tod-store-sqlite/src/tests/cells.rs` hold
`read_cells` against the engine's rows at four page sizes, each reason, the most bytes that a cell keeps on a leaf and on an
interior page, the most cells of a page and the most levels of a tree beside the engine's answer, the rows of the schema with
a row of another type for each kind of tree, and the reads: one walk of a log and each page fetched at most once.
`each_counted_row_is_handed_over_with_its_kind_and_its_body` holds what `read_trees` hands over. The word's own lines for
`the schema page`, `the log` and `page size <n>` of a compartment or the spool have no case, and neither has a
file that changes while the word reads.

## Limits

- The reads compare the files of one root with each other. The word is handed no record of a sender, so a root that lacks a
  whole acknowledged delivery in every store alike passes. A later ticket adds that comparison. Until it lands it is an
  operator's act.
- They tell no payload of a record other than an event. A hash that stands is no proof that a read answers its bytes.
- Behind a start that published on, the highest receipt is silent and `shared` alone tells the root.
- A sink of a later moment than the record store passes. In the line, `lines` above `receipt` is a sign of it, and so is
  `part` above 0, where the sink ends inside a further line. An operation that was sent and not yet confirmed shows either as
  well. A count of the stored operations past `Intended` would be a sharper sign for the whole lines, since each of them is the
  write of an operation that was sent, and the word does not make it. It would be a bound by count, which tells no line's
  owner.
- A destination outside the root is not read, and neither are the deliveries between a cursor and the acknowledged position.
- A copy of a stopped root gains no refusal by these reads.
- A start does not make the third read. Whether it does is a ticket of its own, behind the decision panel's ruling.
- The limits that the file of ticket 610 states on the host's page cache hold for these reads.
- The word holds in memory one entry for each distinct pair of a compartment and a payload hash of an event, one for each
  receipt and one for each cursor. An entry of a payload is a hash of 32 bytes, two counts of 8 and one control byte, so 56 to
  112 bytes in a large map by the reckoning of entry 609. Each compartment has a map of its own, and a small one costs more
  for each entry. These entries stand beside the walk's own from the table's walk until the first read takes their
  compartment. That is no measurement and no bound on the process.
- The three reads lengthen the time that the word holds the lock. No time and no memory of theirs is measured here.
- The word calls a root whole that a start and `tod status` refuse by the test of a log's first block (issue 598) in two
  states: newer frames of the record store's log behind an earlier filling's admitted commit, and the spool's log under an
  older header with the cursor at the main file's last position. The word of issue 610 calls both whole too. `tod status`
  behind the word tells them, as both runbook pages have it.
- One mutant of the cell reader is an equal build: in `source_payload` of `crates/tod-store-sqlite/src/trees/cells.rs`, the
  line that extends the copy of the kept bytes with `-` read as `+` copies more bytes, and the `truncate` below drops them.
  The line runs at pages of 512 and 1,024 bytes alone, where the longest record of 277 bytes ends the copy inside the page.
  Both copies were compared over the 222 pairs of page and record size that reach the line, with none that differed. At
  `db4032d022b1` `cargo mutants --list` prints it as
  `crates/tod-store-sqlite/src/trees/cells.rs:147:37: replace - with + in source_payload`.

## The sentences of landed entries that this change ends

Each stands whole in its own file, which keeps its bytes. What holds now stands behind it.

`610-the-word-check-judges-a-stopped-root-s-record-store-and-writ.md`:

- "`tod check <root>` judges a stopped root's record store and leaves the root as it found it." It also compares the root's
  stores and its sink with each other.
- "It reads the inode, the length and the time of change of the record store's main file, of its log, of its index file and of
  its rollback journal (`stores::stamps`)." It reads those of the files and directories under "The files" as well.
- "Beside each other listed main file it reads the journal's name too, by one read of its metadata." Each of the two looks
  reads that name once more. Where that read fails in the first look, the word ends there, ahead of the four reads.
- "It reads the four names of step 5 again." and "Where one moved or differs, the root is not judged." It reads all of them
  again, behind the last of the three reads.
- "No other store's files are compared." They are.
- "The word opens files for reading alone, with no engine: in step 5 each present main file, log and index file of a listed
  pair, and in step 7 the two files of the walk." For the three reads it opens the main file and the log of the spool and of
  each compartment that an event names once more, and the sink, in the same way.
- "It holds the lock for the four reads and the walk." It holds it for the three reads as well.
- "It passes a whole copy of an earlier moment and a root that lacks whole files." It refuses a root that lacks the file of an
  event's compartment, and does not judge one that lacks the spool or the sink alone. The rest holds.
- The row "| not judged | 1 | `tod check: not judged: ` and one of `no record store`, `a rollback journal`, `page size <n>`, `layout <n>`, `the first page`, `the schema page`, `the log`, `a read failed: <kind>` and `a file changed under the walk` |". The forms under "The lines" join it.
- "The line of a whole root goes to standard output, and every other line goes to standard error with nothing on standard
  output." That holds. The row of a whole root, "`check records=whole pages=<n> frames=<n> rows=<n> indexes=14`", has eleven
  members more, and a refusal by one of the three reads is a further end at status 1.
- "A file that changed under the walk is told ahead of what the walk answered." It is. A main file that the list lacks is told
  ahead of the three reads too, and a change between the two looks is told behind their reasons.
- "A journal of the record store that appears between the two looks is a file that changed under the walk." It is, and so is
  a journal of each other listed store that appears behind step 5.
- The row of `the_word_keeps_the_order_of_its_steps_and_is_the_reader_s_one_caller_by_the_sources`: "the walk's answer used
  behind the second look alone". The word looks at the answer ahead of the second look to decide whether the three reads run,
  and a reason of theirs ends the word there. A torn walk or a failed one makes none of them. Its answer is told behind the
  second look alone, as is a refusal by the three reads, and a changed file is told ahead of both. The case holds the order
  of the source and changes no file.
- "`read_pair` answers nothing where it cannot judge, and the word does not tell that from silence." It holds for a
  compartment that no event names, and for an index file. For the spool of a root that serves and for each compartment that
  an event names, `read_cells` tells a page size that it does not take, a log that `walk` does not read and a failed read.
- "An entry of the spool or of a compartment that changes between step 5 and the four reads goes unseen too, since the second
  look reads the record store's names alone." The second look reads the four names of every listed store, so a change that
  moves an entry's inode, length or time of change is told.
- "A program that puts a link or another directory at one of them behind the list goes unseen: step 5 and the four reads then
  read what stands there." Both looks stamp the names `blobs` and `spool`, so one that moves either between the looks is
  told. One that stands there from the first look to the second goes unseen.
- "An entry that comes and goes between the two looks goes unseen where no open of the walk met it." It holds in `records`,
  whose directory the looks compare by device and inode alone, and in the root's own directory, of which they read no time of
  change. In `blobs` and `spool` such an entry moves the directory's time of change, which `across::stamps` reads in both
  looks, so the second look ends the word as `a file changed under the walk`. The comparison still misses a change inside the
  clock's tick.
- "So does a journal that is laid beside the spool's or a compartment's main file behind step 5." The second look reads that
  name too, so such a journal is told as a file that changed under the walk.
- "Where `tod_store_sqlite::READ_FLAGS` is 0, as on Android, the word refuses every root ahead of the lock." It does, so none
  of the three reads runs there.
- "For each pair of a row and an index that owes the row an entry, the walk holds one entry of a map, 29 to 57 bytes by the
  reckoning of entry 609." The word holds the entries of the payloads under "Limits" beside them.
- "It reads no page of the spool or of a compartment beyond the four reads of each pair." It reads the trees `base` and
  `source` of the spool, and the table `meta` and the index of the hashes of each compartment that an event names. "It walks
  the record store alone." stays.
- "It reads nothing across the stores and the sink: whether the blob store holds every stored event's payload, whether the
  spool's acknowledged position agrees with the stored cursor, or whether the highest receipt of a confirmed operation stands
  among the whole lines of the private sink. A copy taken under a running service can differ in each and pass. The two pages
  say so beside the word, until a later ticket adds those reads behind the walk." This is that ticket. The two pages say what
  the reads tell, the first two limits above and the one on a sink of a later moment.
- "For the word status 0 is an answer: the record store is whole." It also says that the three reads found none of the four
  classes.
- "For the word status 1 is also a torn root, a told pair and a root that is not judged." And a root of one of the four
  classes.
- "The word walks them once more, and the record store's log twice." It walks the log of the spool, and of each compartment
  that an event names, twice as well.
- "On a laid copy the word is a guard of the record store beside it, and of no other part." It also guards what the three
  reads compare.
- "`tod check` judges a root too, does not pass `judge_with`, and compares no cursor with the spool." On a root that serves it
  compares each stored cursor with the spool's positions, by the last one and by `covered`. It still does not pass
  `judge_with`.
- Under "What waits": "The reads across the stores and the sink that "Limits" names, behind the walk." They wait no longer.

`609-a-reader-walks-the-record-store-s-table-and-each-index-of-a.md`:

- "The function takes the open main file and, where one stands, the open log." It also takes the function that each counted
  row is handed to.
- "Six functions of `rows.rs` serve both readers: `page_at`, `pointers`, `leaf`, `integer`, `varint` and `four`." Five do:
  `page_at` serves the landed `rows` read alone. `pointers`, `integer`, `varint` and `four` serve `read_cells` too.
- "A third reader of pages, or a layout step that changes both, brings one shared reader." `read_cells` is the third, and it
  shares `Laid` with the walk. The `rows` read stays apart.
- "Its message names what to look at: the list of names and columns, the place of the primary key's index in it, the count of
  columns, the two assertions on the lengths of an entry and of a row, the types that a record can hold, their order, the
  rowid that ends an entry, which rows owe an entry, and the cases' own list of indexes." It also names `KIND_COLUMN` and
  `BODY_COLUMN`, the places of a row's kind and of its body in the values that the reader hands over.
- The row "| `a_root_that_the_reader_does_not_know_is_not_judged` | each reason of `NotJudged`; beside the header's words and the schema's rows, whether the engine reads the same file; and one damaged text of the schema, which passes |".
  It holds each reason that `read_trees` answers. `Page` is `read_cells`'s alone, and `tests/cells.rs` holds it.
- "Three reads call the reader once and are held to their error: a directory in the place of the main file, a device in the
  place of the log, which is not walked, and a log past the bound on frames." They are.
  `each_counted_row_is_handed_over_with_its_kind_and_its_body` calls it once too, and is held to the rows.

`583-a-whole-copy-of-the-data-directory-is-taken-with-the-service.md`:

- "So status 0 behind a put-back says nothing of the blob store where single files were laid." That holds for `tod status`.
  Status 0 of `tod check` says that the hash of each stored event's payload stands in its compartment's file.

## What waits

- The comparison with a sender's record of its acknowledged deliveries.
- The third read in a start.
- A play of the runbook's lines on the word.
