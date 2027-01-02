# A reader walks the record store's table and each index of a stopped root
Area: SQLite record store

`read_trees` of `crates/tod-store-sqlite/src/trees.rs` walks the table `record` and each of its 14 indexes in a stopped
store's two files, the main file and its log. It calls no engine and writes no byte. It answers six classes of fault with
a count for each and the first faulted page, or the reason why it judged nothing.

The laying that the open does not tell is the later main file beside the earlier log, and the walk is for that laying.
Such a pair can hold an index leaf whose keys lie outside the bounds that its parent gives it. A start, `tod status` and
the open read the page images that the log names, the rows of the log's table leaves and the pages that a statement
touches, and no index. A store with such a leaf serves, and each later write can move further rows out of the reach of a
read by an index.

No production code calls the reader yet. The word of the binary that runs it on a stopped root is a ticket of its own.

## What the reader takes and reads

1. *The files.* The function takes the open main file and, where one stands, the open log. It opens no connection, takes
   no lock, makes no copy and reads no index file. The caller holds the store stopped: a file that a process writes during
   the walk can read as faulted.
2. *The laid-over file.* `walk`, the landed walk of a log, gives the valid frames: those with the header's salts and the
   running checksum, up to the last commit frame. For a page that a valid frame names, the laid-over file holds the image
   of the last such frame. For every other page it holds the main file's. It has as many pages as the last commit frame
   states. Where no commit frame stands, it has as many as the main file holds, and a part of a page at the file's end
   counts as one, as the engine counts. Page 1 states a count of pages too. The reader takes it where it is above 0 and
   page 1's two change counters, at bytes 24 and 92, agree. Elsewhere it passes the count by, as the engine does. A
   lower count that it takes holds, since the engine refuses each page past it. Beside a higher one it judges nothing,
   since the engine then refuses the whole file on an ordinary open. A regular file of at most a log's 32-byte header is
   no log.
3. *The shared arithmetic.* Six functions of `rows.rs` serve both readers: `page_at`, `pointers`, `leaf`, `integer`,
   `varint` and `four`. They change their visibility alone.

## What it does not judge

The answer is then `NotJudged`, which holds a named reason with numbers or the kind of a failed read. It holds no text of
the store.

| Reason | When | What it holds |
|---|---|---|
| `PageSize` | the page size of the main file, or of the laid-over page 1, is another than 4,096 | the page size |
| `Header` | page 1 is not this store's: the engine's magic, the versions of the file format, the kept bytes and payload fractions, the schema format, the auto-vacuum word, the encoding or the application id differs, or the count of pages that the reader takes from page 1 is above the laid-over file's | the place of the first such word, and the word |
| `Layout` | the layout number is another than 4 | the number |
| `Log` | the log is no regular file, which the reader tells from the open handle and reads no byte of; or `walk` answers nothing: a header it does not know, more than 1,048,576 frames, or a failed read of the log; or the log's header states another format version than 3,007,000 under a checksum that holds | the log's length in bytes, which tells the count of frames from the other causes |
| `Read` | a read of a file fails, or the main file ends inside page 1 and no valid frame names page 1 | the error's kind |
| `Schema` | page 1 does not hold the table and exactly the 14 indexes, or it gives a table of another name a root outside the laid-over file | the count of known names that have a root, and the count of rows beside them |

Of the words of `Header`, the magic, the payload fractions and the count of pages follow the engine's own rule. Each other
word holds this store's own value alone, and the engine reads an otherwise sound file with other values there. It refuses
a read version only above 2 and a schema format only above 4, and it opens a file with a write version above 2 for reads
alone. It takes kept bytes that leave 480 to use, another encoding and any application id. An auto-vacuum word above 0,
at byte 52, tells it that some pages hold a map of pointers. This reader knows no such page, and a store that the adapter
makes holds 0 there. The cases hold the engine's answer beside the reader's for the versions, the schema format and the
auto-vacuum word.

The second number of `Schema` counts each row that does not read, each row that repeats a known name or gives it another
type or no root that a page number can hold, each table of another name with a root outside the laid-over file, and each
other object of the schema. A table of another name with a root inside it, such as `meta`, counts in neither number. Both
numbers are 0 where page 1 does not read as a leaf of at most 681 rows. Within such a leaf, one unreadable cell
counts as one other row; the remaining cells keep their counts. Page zero is outside the file.

A constant assertion ties the reader to layout 4, so a new layout step fails the build. Its message names what to look at:
the list of names and columns, the place of the primary key's index in it, the count of columns, the two assertions on
the lengths of an entry and of a row, the types that a record can hold, their order, the rowid that ends an entry, which
rows owe an entry, and the cases' own list of indexes. The store's own open compares the catalog's texts; this reader
compares names, types and roots.

`NotJudged` and `TreeFault` are exhaustive on purpose. By its ticket, the word of the binary gives each reason a line of
its own, and a torn root one line with the first fault's class and the six counts. A new reason or class so fails the
build of a match that lists them all and has no arm for the rest.

A log whose 32-byte header holds another magic, or a page size that is no power of two from 512 to 65,536, ends as `Log`,
though the engine passes such a log by and opens the main file. A header of zeros is one. By reading and not run, a power
loss ahead of the log's first sync could leave it.

The format version stands at bytes 4 to 7 of the log's header. The engine checks it behind the header's checksum and
ahead of any frame. Where it is another than 3,007,000, each statement that reads the store fails, also where the log
holds no whole frame. A header that fails its checksum reads as a log with no valid frame on both sides, whatever version
it states.

## The table's walk

The walk starts at the root that page 1 gives. Each rowid stands above the one before it on its page, above the bound at
its left and at or below the bound at its right, which is the engine's rule for a table. A row holds at most 19 values.
A value that it lacks reads as null, as the engine reads a row written before the last column was added.

Each row's payload is read with its chain of overflow pages, up to the largest body and one page. A constant assertion
holds that page above a row's other columns. The landed `rows` read follows no chain. This walk does, since an indexed
column can lie past the 489 bytes that a cell is sure to keep: an event's delivery bytes and its source's name do, and
`at_restart_bound` stands behind the body. Without the chain the reader refuses a sound root or passes a torn one.

## The 14 indexes and the reads that reach them

A row owes an index one entry where the index's first column is not null in it. Every row owes the primary key's.

| Index | Columns, then the rowid | The port's read that reaches it |
|---|---|---|
| `sqlite_autoindex_record_1` | kind, key | `get`, `scan`, each expectation of `commit`, and `records_with` for `Source` |
| `record_delivery` | delivery, kind, key | `event_by_delivery` |
| `record_pending_source` | pending_source, kind, key, pending_since | `pending_of` and `pending_event_summary` |
| `record_pending_correlation` | pending_correlation, kind, key | `pending_events_by_correlation` |
| `record_open_wait_task` | open_wait_task, kind, key | `open_waits_of_task` |
| `record_operation_task` | operation_task, kind, key | `records_with` for `OperationTask` |
| `record_owner_link_to` | owner_link_to, kind, key | `records_with` for `OwnerLinkTo` |
| `record_result_of` | result_of, kind, key | `records_with` for `ResultOf` |
| `record_child_of` | child_of, kind, key | `records_with` for `ChildOf` |
| `record_pending_event_task` | pending_event_task, kind, key | `records_with` for `PendingEventTask` |
| `record_wait_task` | wait_task, kind, key | `records_with` for `WaitTask` |
| `record_claimable_from` | claimable_from, key, kind | `records_due` for `ClaimableFrom` |
| `record_open_wait_deadline` | open_wait_deadline, key, kind | `records_due` for `OpenWaitDeadline` |
| `record_at_restart_bound` | at_restart_bound, key, kind | `records_due` for `AtRestartBound` |

A constant assertion holds the longest entry under the 1,002 bytes that an index page keeps of a cell, so the reader
follows no chain of an index. A longer entry is a fault of the class *unread*.

## The comparison and the seek

The indexes are compared one by one behind the table's walk, by unique key and never by counts. Each cell of an index is
an entry, on a leaf and on an interior page. An entry is judged against the row of its rowid: the index's columns as the
row holds them, by a 64-bit digest.

A row is reached where the engine's search for its entry's whole key ends on that entry. The reader plays the search of
`OP_SeekGE` over `sqlite3BtreeIndexMoveto`, as the bundled engine's source (3.54.1) states it. On each page it compares
the middle cell of the open range, `(low + high) / 2` with both ends inside. A cell below the key sends it right, and any
other sends it left. An equal cell of an interior page so sends it into that cell's left child, and the entry is reached
where the search then leaves the child's subtree at its right end.

The search is not only a count. On a torn root the engine's own statement can answer another row than the one asked for:
an equal cell that the search met on its way lets the statement skip the comparison behind it, and the row of the entry
where the search ended comes back. The cases therefore compare the rowid that the engine answers, and count a row as
reached where it is the row's own.

## The six classes

Each fault names its tree, which is the table or an index, and its page.

| Class | What it counts | Its page |
|---|---|---|
| *bounds* | a key outside the bounds that its parent gives it | the page of the key |
| *order* | a cell not above the one before it on its page | the page of the cell |
| *rowless* | an entry that no row owes: no row has its rowid and columns, or it is a second entry of one row | the page of the entry |
| *unreached* | a row that no seek reaches through an index that it owes an entry, once for each such index | the table leaf that holds the row |
| *twice* | a page that the walk reaches a second time, which it does not walk again | that page |
| *unread* | a page that does not read as a page of its tree, or a row whose record or chain does not read | the page, or the row's leaf |

A page does not read where its type is another tree's, where its number lies outside the laid-over file or neither file
holds it whole, where a cell or an entry on it does not read, where it states more than 681 cells, which is the engine's
bound, where it holds no cell and is no empty root leaf, and where it stands below level 20, the engine's own bound. The
engine refuses a page with no cell below a root in the same way. Page 262,145 does not read either: it holds byte 2^30,
which the engine keeps for its locks, so the engine gives it to no tree and refuses it as a page of one. A store with
pages on both sides of it is judged as any other.

A record does not read where its header runs past it, where a value is a real or of one of the two types that the engine
reserves, or where a byte stands behind its last value. The engine takes an entry's rowid from the record's end, so such a
byte would lead a seek to another row. A text reads, though no column of the table holds one, and it is compared as a
text.

A payload's size, a header's size and a value's type do not read where their first byte is 0x80. The engine writes each
in the fewest bytes. It reads a longer form by narrower rules: it takes seven bits of the ninth byte of a size, and some
of its comparisons read a header's size or a type from one byte. Other longer forms, such as a size in three bytes, it
reads right, and the reader refuses them all the same. A rowid stands outside this rule: the engine itself writes one
from 2^56 to 2^57 - 1 with a first byte of 0x80.

One cell can count under *bounds* and under *order*. A row whose chain meets a page a second time counts as *unread* at
its leaf, and the page counts as *twice*. The last overflow page must name zero. A nonzero link there makes the row
unread; the reader does not fetch its target and counts it as *twice* if it has already visited it.
A torn table under sound indexes is refused by the faults of the table's own
walk.

The first faulted page is the lowest page number. On one page the table stands ahead of the indexes, the indexes stand in
the order of the list, and then the order of the classes decides. The answer also counts the images read from the main
file, those read from the log, and the table's rows that read.

## Reads and memory

- `walk` reads the log at most once, in pieces, and stops behind the piece with the frame that ends the walk. It runs only
  where the log is a regular file longer than its 32-byte header. Behind its answer the reader reads those 32 bytes once
  more, since `walk` does not judge the format version. The reader then fetches at most one image for each page:
  the last valid frame's where the log names the page, the main file's elsewhere. It fetches no page of the main file that
  a valid frame names. Beside them it reads the two bytes of the main file's page size, which `walk` needs.
- A valid frame can so be read twice, once by each walk. Holding every image in memory, so that each frame is read once,
  was weighed and left: the memory would grow with the log.
- For each pair of a row and an index that it owes, the reader holds one entry of a hash map: the rowid, the digest, the
  row's page, a count of equal rows and two marks. That is 24 bytes and one control byte, in a table kept from 7/16 to 7/8
  full, so 29 to 57 bytes a pair. Every pair stands when the table's walk ends. An index's pairs go when its walk ends.
  While one map doubles, its old and its new table both stand.
- A set of the pages read, a map of the pages that the log names, the interior pages of one path and one row's payload
  stand beside it, and `walk` holds its list of frames while it runs. A row's decoded values stay at 19, so a damaged
  header that claims a value for each byte of a body adds nothing to them.

## Why the walk stands beside the landed `rows` read

`rows` compares the rows of the log's table leaves with the main file's, under a budget, at each start. It takes a row's
first 489 bytes and it is silent on what it cannot read. This walk reads the two files as one, follows each chain and
counts what it cannot read, and no start waits for it. The two share the arithmetic of a page and a cell, and their
answers to the same torn page differ by intent. A third reader of pages, or a layout step that changes both, brings one
shared reader.

## The cases

They stand in `crates/tod-store-sqlite/src/tests/trees.rs`. A case makes a store through the adapter. Most hold records
of every kind, keep the main file of an earlier moment, write on, and lay single pages of one moment over the other. The
engine's count is a seek for each row through each index that it owes an entry, or through the one index that the case
names, on a copy of the same two files.

On the private test copy, an uncommitted schema edit declares the primary key as `UNIQUE`. With the `PRIMARY KEY`
declaration SQLite seeks by kind and key alone. The edit lets it include the rowid without rebuilding the index. The
plan test checks the original index root and the number of fields in `SeekGE` for every index. The oracle compares
columns with `IS` so that two nulls match; only partial indexes exclude rows whose first indexed column is null.

| Case | What it holds |
|---|---|
| `a_key_outside_its_bounds_is_told_on_each_index_for_each_kind` | on each index a leaf of one moment under its parent of the other, with a key below, above and equal to a bound, and over all indexes a key equal to each bound; the counts of those keys and of the entries with no row; for each of the 13 kinds on the primary key |
| `one_entry_with_no_row_and_one_row_that_no_seek_reaches_are_told_on_each_index_for_each_kind` | one leaf of one index laid, so exactly one entry has no row, or exactly one row is out of reach |
| `a_row_whose_indexed_column_changed_since_leaves_an_entry_with_no_row` | an earlier table leaf under later indexes |
| `a_cell_out_of_order_is_told_on_a_leaf_and_on_an_interior_page` | two entries exchanged, one copied over its neighbour, and exchanged dividers, where every entry still has its row and rows are out of reach |
| `a_divider_that_its_left_child_hides_is_a_row_out_of_reach_and_two_indexes_count_each` | an earlier leaf as the left child of a later row's divider; two indexes laid on one root count each; a leaf that ends an inner page hides the divider above that page |
| `a_rowid_out_of_order_or_outside_its_bounds_is_told_on_the_table` | the table's own faults, and one row that counts under both classes |
| `a_sound_store_passes_at_rest_and_beside_a_log_of_one_filling_or_two` | no log, a log of 0 and of 32 bytes, frames with no commit, a frame with another salt and one with a broken sum, three commits, and frames of an earlier filling behind the header's |
| `a_store_raised_from_layout_3_passes_with_its_rows_of_18_values` | rows of 18 values pass |
| `a_cell_keeps_as_many_bytes_as_the_engine_leaves_on_the_page`, `an_entry_longer_than_an_index_page_keeps_is_unread` | the sizes at which a row and an entry leave their page, and the largest event |
| `a_row_with_an_integer_of_each_width_passes`, `a_row_at_the_longest_size_reads_and_one_byte_more_is_unread` | nine times from 0 to the largest, and the bound on a row's bytes from both sides |
| `a_page_of_681_cells_reads_and_one_of_682_is_unread`, `a_row_of_20_values_is_unread` | the engine's bound on a page's cells, and the table's count of columns |
| `a_number_in_more_bytes_than_the_engine_writes_is_unread` | a size in nine and in three bytes, a header's size and a type in two, on a row and on an entry; the engine misses the row on some and reaches it on the others |
| `a_divider_with_a_size_in_nine_bytes_is_unread_and_a_rowid_in_nine_reads` | the same rule behind the child pointer of an interior page, and rowids that it does not touch |
| `a_child_pointer_that_leads_astray_ends_as_a_counted_fault` | its own page, another parent's leaf, a page past the last commit's count, page 0, a page of another type, a page that neither file holds, and one of which the main file holds one byte |
| `a_tree_that_names_the_engine_s_lock_page_is_unread` | page 262,145 under a leaf's whole image, and the pages on both sides of it |
| `a_tree_of_20_levels_passes_and_each_page_at_level_21_is_unread` | the bound on the depth is the engine's |
| `a_row_whose_chain_or_record_does_not_read_is_unread_at_its_leaf`, `a_page_of_another_tree_or_with_no_cell_or_a_cell_past_its_end_is_unread` | torn rows, chains and pages |
| `a_record_with_a_byte_behind_its_last_value_is_unread`, `an_entry_of_another_type_has_no_row_and_one_of_another_shape_is_unread` | a row and an entry with a byte more, a text in the place of a key, bytes in the place of a rowid, an entry with a column fewer and one of no byte |
| `a_page_past_the_count_that_page_1_states_is_unread` | an earlier page 1 at the head of a later main file, and in a log whose last commit frame states more pages |
| `a_page_1_that_states_more_pages_than_the_file_has_is_not_judged` | a page 1 that states a page more than the last commit frame or than the main file, and two that pass: the same count beside change counters that differ, and a count of 0 |
| `a_row_on_two_leaves_of_the_table_is_out_of_reach_once_for_each` | a row held twice counts twice |
| `on_one_page_the_table_stands_ahead_of_an_index_and_the_classes_keep_their_order`, `on_one_page_the_indexes_stand_in_the_order_of_their_list` | the order of the first faulted page |
| `the_seek_of_the_cases_is_the_engine_s_search_by_a_whole_entry` | the engine's plan of the seek that the cases count by |
| `a_root_that_the_reader_does_not_know_is_not_judged` | each reason of `NotJudged`; beside the header's words and the schema's rows, whether the engine reads the same file; and one damaged text of the schema, which passes |
| `a_log_of_another_format_version_is_not_judged` | three other versions under sums made for them, with one whole frame and with none, where the engine cannot open the same two files; and what passes on both sides: the engine's version, another version in a header alone, and one under a broken sum |
| `an_edited_page_passes_only_where_the_engine_reaches_every_row` | 600 edits of one page: where the reader finds no fault, the engine reads every row and reaches each one, and each index holds as many entries as rows owe it |
| `two_entries_of_equal_columns_stand_in_order_by_their_rowids`, `an_entry_under_another_rowid_has_no_row_and_its_row_is_out_of_reach` | a second entry of a row's columns under the rowid before its own, and a row's one entry under that rowid |
| `an_entry_whose_kind_is_below_zero_stands_ahead_of_every_other`, `an_entry_s_values_stand_in_the_order_of_null_integer_text_and_blob` | a kind of -1, and a null, a text and a blob in the place of a kind, each in its place of the engine's order |
| `a_row_whose_kind_is_null_owes_the_primary_key_s_index_an_entry` | the primary key's index is owed an entry by every row |
| `on_one_page_a_row_out_of_reach_stands_ahead_of_a_second_reach_and_that_ahead_of_a_failed_read` | the classes' order on one page of one index: a child pointer led to the table leaf of a hidden row, and two led to one page of another table |
| `a_row_on_two_leaves_is_out_of_reach_at_the_lower_page_though_the_walk_meets_the_higher_first` | a row held twice counts at the lower of its two leaves, where the walk reads the higher one first |
| `a_changed_byte_of_the_name_or_the_fractions_and_the_main_file_s_own_page_size_are_not_judged` | each of the header's bytes 4 to 15 and 21 to 23, in the main file and in the log's page 1, and a main file of another page size under a log's sound page 1 |
| `a_row_with_a_blob_or_a_text_of_no_byte_passes`, `a_value_of_a_type_that_the_file_format_keeps_back_is_unread` | the types 12 and 13 read; the types 10 and 11 do not, on a row and on an entry |

`Root::read` runs each read twice. It holds one answer, at most one walk of a log, each image fetched at most once and no
page of the main file fetched under a valid frame. Where the answer is judged, it holds one walk beside a log longer than
32 bytes, with one read of the log's header behind it, and none of the two beside a shorter log or no log. Three reads
call the reader once and are held to their error: a directory in the place of the main file, a device in the place of the
log, which is not walked, and a log past the bound on frames.

## Limits

- The walk compares indexed columns. A table leaf of an earlier moment whose rows hold the same indexed columns passes
  it, as it passes the engine's own check.
- It does not tell a log taken as empty, and it does not see a store that answers whole older pages behind an unreported
  failed sync.
- It passes a whole copy of an earlier moment and a root that lacks whole files.
- A picture of a whole volume at one moment stays outside until a row on a device stands for it.
- The table `meta`, the free pages, the spool and the blob compartments are not walked.
- The seek is played by an entry's whole key, as a read's. A read that seeks by fewer columns and steps forward is not
  played, nor is an insert's search for an equal key, which stops at an equal cell. A store that already holds one key
  under two rowids can count differently from such a read.
- A child pointer led to a leaf of another parent counts one row more than the engine's seeks do, since a page reached
  twice is not walked again. The class *twice* refuses the root.
- An entry whose columns differ from its row's under an equal 64-bit digest passes. The digest's keys are fixed, so two
  runs give one answer. The reader tells damage; it is no defence against a store that someone made to pass it.
- The count of *unreached* stops at 65,535 for the rows of one rowid with the same indexed columns. Such rows are a fault
  of the table's own walk too.
- An interior page with one cell that does not read hides the pages below it, and their own faults are not counted. Below
  such a page of an index the rows count as *unreached*. Below one of the table no row is read, so the entries of those
  rows count as *rowless*.
- A chain or a child pointer that names page 0 makes 0 the first faulted page, ahead of the page that holds the pointer.
- The reader compares no text of the schema and does not judge the order of its rows. A root whose schema the engine
  refuses to load, by a damaged `CREATE` text, a repeated row of another table or two exchanged rows, passes. The store's
  open refuses it.
- The reader does not judge the free space inside a page: the first free block, the start of the cells' content and the
  count of loose bytes in the page's header. A read of the engine passes over them, and a write to a page where one is
  damaged can fail.

## What waits

- The word of the binary that runs the reader on a stopped root and prints its answer.
- A repair, a progress line, and a reader of another layout.
