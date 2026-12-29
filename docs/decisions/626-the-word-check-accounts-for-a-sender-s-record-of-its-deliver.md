# The word check accounts for a sender's record of its deliveries
Area: Operator commands

`tod check <root> <record>` says for each line of a sender's record how far a stopped root holds that delivery. The record
is a file of delivery ids. Behind the pass of `tod check <root>` each line takes one of nine classes, and status 0 says that
every line is `done`. The word opens no store, calls no engine, locks nothing more and writes no byte. With one value it
runs and prints as before, to the byte. This file adds to
`610-the-word-check-judges-a-stopped-root-s-record-store-and-writ.md` and
`620-the-word-check-reads-across-a-stopped-root-s-stores-and-its.md`, which describe the word.

A deployment that moves to another root keeps the root it leaves stopped and aside. A sender that closed without reading an
answer holds an id whose outcome it does not know. Sent again, a delivery that the left root handled is a second task on the
other root. Held back, one that the left root answered and never handled has a task on neither. Outside plays on one host at
`a61af22a016d` show both. On the way out, 3 plays with three answers unread and no comparison each made 3 second tasks, and
11 plays with every answer read or the ids compared made none. On the way back with no comparison, 5 of 5 bodies of another
feed had a task on neither root, and 3 of 3 bundles handled with the answer unread were a second task. With the comparison
both counts were 0. Those plays compared the ids by an operator's statement with an engine, which writes into the directory
that it reads. They ran no `tod check`.

## The record

One line a delivery, ended by a line feed, the last with or without it. A line is one JSON object:

| Member | What it holds |
|---|---|
| `id` | the posted body's `id`, a string of 1 to 256 bytes. As a JSON string it holds any id that `POST /v1/intake` admits, on one line. It has to stand. |
| `feed` | the posted body's `feed`, a string. It may be absent. |
| `hash` | the content hash of the posted body's bytes (`ContentHash::of`, BLAKE3), 64 lowercase hexadecimal digits. It may be absent. |
| `project` | none: a line with this member is refused, whatever its value, until a later ticket brings the account by project. |

Any other member is passed over. One of them is `status`, the sender's own mark, which both runbook pages order: the JSON
number 202 says that the sender read that answer for the delivery ahead of the copy. The word looks at it in no line, and no
later member of the word takes that name. A line may name an id that no answer acknowledged, and one id may stand on several
lines. A line holds at most 4,096 bytes, its line feed apart, and the record at most 1,048,576 lines.

The word opens the record once and judges every line ahead of the mark's read, the lock and any file of the root
(`Account::of` in `crates/tod/src/serve/account.rs`). A refusal is one line on standard error at status 2, with nothing on
standard output and no byte of the record's line:

- `tod check: the record: line <n>: <reason>` for the first line that fails, with the first reason of this list: `long`;
  `many`; `form`, for a line that is no JSON object, has no `id`, has a `project`, or holds one of `id`, `feed` and `hash`
  twice or as no string; `id`, for an id outside its bytes; and `hash`.
- `tod check: the record: no line` for an empty file.
- `tod check: the record: a read failed: <kind>` where the file does not open or a read of it fails.

A `feed` that makes no event kind, such as one of upper case, is no refusal. No delivery has it, so it matches none.

The record is opened by its path as given, and may be a link or a pipe. A pipe that nobody writes to holds the word ahead of
the lock.

## What a line's keys find

The intake handler assigns `intake` to every admitted body on an unconfigured root. On a configured root with no project it
calls `triage::route::route`, which assigns `triage` to a bundle or an empty delivery of the feed `dst` and `intake` to
every other admitted body.
The record names no source, so each line is looked up by its id under both. A key finds the first of these that stands:

1. A stored event whose column `delivery` holds the source and the id (`DeliveryId::to_bytes`). Of several events of one
   delivery the one with the least key decides.
2. A row of the spool's table `delivery` with that source and key, in the main file with the log's valid frames laid over.
3. Nothing.

A find can be left out, and its key then finds nothing:

- With `hash`, an event whose `payload_hash` differs is left out. A row of the spool holds no hash and is not compared.
- With `feed`, an event or a row whose `kind` is not `feed.<feed>` is left out. The row of the spool at the least position
  decides for its key, as the least key does for several events: a start makes an event of that row alone and drops each later
  one. So a line whose `feed` is that of a later row alone reads `other`.

An event that is left out stands for its key all the same: a row of the spool behind it is not looked at.

## The nine classes

They stand in the order of a delivery's path. A line's class is that of the find least far along of its two keys, nothing
apart (`least_far`). It is `absent` where neither key finds anything, and `other` where no find is left and one was left out.

| Class | Decided by |
|---|---|
| `absent` | no row of the spool and no event |
| `spooled` | a row of the spool and no event |
| `unbound` | an event whose `task` is none, with or without a pause |
| `open` | the event's task is `Pending`, `Running` or `Waiting` |
| `halted` | as `open`, and the store's scope holds a pause time or the task's `grants_since_step` is at least `RESTART_BOUND` |
| `published` | as `open` and not `halted`, and an operation of the task stands `Confirmed` |
| `cancelled` | the task is `Cancelled` |
| `other` | a find was left out, and none is left |
| `done` | the task is `Done` |

`done` is the last class. The kernel finishes a task only where each of its operations stands `Confirmed`. The account reads
the store's operations against that: a done task that a line's event names, beside an operation of it in another state, ends
the word as not judged. Where the root serves, the third read of entry 620 has passed too, so what the root published for the
delivery stands among the sink's whole lines. For a done task with no operation `done` says that its work ended.

The least far find decides because it is the one with work left. An id that is done under one source and unbound under the
other reads `unbound`. A feed distinguishes the two finds only if their kinds differ. A hash distinguishes events with
different stored hashes but cannot exclude a spool row. Even status 0 can match another body of the same id and feed:
a `dst` bundle and a non-bundle, nonempty `dst` delivery can have different sources. The runbooks require an identity check
before acting on the classes, including `done`.

## The reads

- *The walk's rows.* The word hands each row of the walk to `Account::row` beside `Stored::row`. It decodes the body of each
  event that a line names, of each task, of each operation and of the store's own scope. It tells an event by the columns
  `kind` and `delivery` and the store's scope by `kind` and `key`, ahead of any decode. A row of a kind that it does not read
  passes, and so does a scope's row under the key of another scope. A decoded body has to be that of its row (`agrees`): its
  key equals the column `key`, an event's delivery the column `delivery`, an operation's task the column `operation_task`, and
  a task's two due times the columns `claimable_from` and `at_restart_bound`. Each of these two time cells has to hold what the
  store writes for the body: the 8 big-endian bytes of the time that `DueIndex::time_of` gives, or null where it gives none. A
  cell of another type or of another time is refused. `claimable_from` is null for a task that is `Waiting`, `Done` or
  `Cancelled`, `at_restart_bound` for these and for each task below `RESTART_BOUND`, and both for the store's scope. A row that
  was written ahead of layout 4 can hold no value at the place of `at_restart_bound`, and that reads as null. The store's own
  reads compare the key too, and the column that they read a row by (`checked` in `crates/tod-store-sqlite/src/store.rs`). So
  the constants `KEY_COLUMN`, `DELIVERY_COLUMN`, `OPERATION_TASK_COLUMN`, `CLAIMABLE_FROM_COLUMN` and
  `AT_RESTART_BOUND_COLUMN` join `KIND_COLUMN` and `BODY_COLUMN`. Of an event that no line names the account reads the column
  `delivery` alone: it has to hold a source and a key that the core's constructors take, in the bytes that
  `DeliveryId::to_bytes` gives for them (`is_delivery`).
- *The spool's rows.* `read_first_values` stands beside `read_cells` in the record store's adapter crate. It hands over the
  first four values of each row of one table: the source, the position, the key and the kind. It takes them from the bytes
  that a cell keeps on its own page. A row's payload can be 1 MiB in a chain of other pages, and none of them is fetched. It
  judges no row's bound or order. A row whose first four values do not lie in those bytes ends as `Page` with the page's
  number. On the spool's pages of 4,096 bytes a cell keeps 489 bytes at least, and a row of either source with the longest id
  and the longest kind needs fewer than 360. The account takes each of these rows or refuses it (`Account::spooled`). It takes
  a row whose four values are a blob, an integer, a blob and a blob, where the core's constructors take the source, the key
  and the kind. Of the position it judges the type alone. At any other row the word ends as `Page` with the page of that row,
  whatever the lines name. A row of any source that the constructors take, a project's among them, passes.
- *One walk of the module.* Both functions run `read_named`, which holds the body that `read_cells` had. `read_cells` keeps
  its signature, its answers and its reasons.

Where the root serves and the three reads find no refusal, the account opens the spool's main file and its log beneath the lock's descriptor, as the second read
does, ahead of the second look at the files. On a root with no spool and no sink it reads the record store alone.

## The order and the lines

The word runs as entries 610 and 620 state it to the end of the second look, and each end of theirs that is no pass keeps its
status and its line with nothing on standard output. The account's own reasons are told behind those ends. On a pass:

- For each line outside `done`, in the record's order, on standard output: `line=<n> class=<class>`, with the line's number
  from 1.
- Where every line is `done`, at status 0 on standard output, the line of a whole root with eleven members behind its last:

      check records=whole ... shared=0 ids=<n> hashed=<n> absent=0 spooled=0 unbound=0 open=0 halted=0 published=0 cancelled=0 other=0 done=<n>

- Else, at status 1, behind the rows, on standard error:

      tod check: ids=<n> hashed=<n> absent=<n> spooled=<n> unbound=<n> open=<n> halted=<n> published=<n> cancelled=<n> other=<n> done=<n>

`ids` counts the record's lines, and the nine counts sum to it. `hashed` counts the lines that hold `hash`, each judged by
what it holds. `hashed=0` says that the account went by the ids, and by the feeds where the lines hold them.

Not judged, on standard error at status 1, is `tod check: not judged: ` and the first of:

- `a stored body`, where the body of an event that a line names, of a task, of an operation or of the store's scope does not
  decode, or decodes and is not that of its row, where the column `delivery` of any event is null or holds no delivery id,
  where the key of a scope's row is no scope id, or where the column `kind` of any row holds no kind that the store writes;
- `a stored task`, where an event that a line names has a task with no row, or a task that is `Done` and has an operation in a
  state other than `Confirmed`. Item 6 of the issue decides `done` by the task's state, and this end tells rows that stand
  against each other, as a copy with pages of two moments can have them;
- `spool: ` and a reason of the reader, as entry 620 prints it, `page <n>` for a row that the account refuses among them.

Where standard output fails, the word ends at status 1 with `tod check: standard output failed`, and rows can stand ahead of
it. No line holds an id, a hash, a feed or a path.

A line of words of any other form ends at status 2 with `usage: tod check <root> [<record>]`.

## The caller

The word's function calls `Account::of`, `Account::row` and `Account::read` once each, and `Account` calls
`read_first_values` once. Nothing else calls them, and a case holds this by the sources. Neither a start nor `tod status`
makes an account, so no serving path changes.

## The cases

They stand in `crates/tod/tests/serve.rs`, in the module `a_sender_s_record`, over the built binary. Each run of the word
compares every entry of the case's directory, the record among them, ahead of it and behind it.

| Case | What it holds |
|---|---|
| `each_line_takes_one_class_and_the_spool_is_read_with_its_log` | done, unread and absent lines; a row of the spool with a chain of pages, and one in the spool's log alone; one id under two feeds in the spool; one id twice; a repeat in the spool beside its event; further members; a full device as standard output; a root that does not serve |
| `each_class_behind_the_event_is_decided_by_its_rows` | a taken-in event with and without the store's pause; each state of `open`; the restart bound and one below it; two confirmed operations of one task between two that are not, and a task with an intended, a dispatched, an unknown and a failed one; a task behind `tod cancel`, with a confirmed operation and, at the restart bound, with an unknown one; a done task with and without an operation; all of it again under `tod pause` |
| `a_body_of_another_feed_ends_unbound_on_a_root_of_both_sources` | a body of another feed, a bundle and an empty delivery, as the door routes them, ahead of the take-in and behind it |
| `a_delivery_is_a_source_and_a_key_and_the_least_far_find_decides` | one id under both sources, each way round, with no feed and no hash, with one of the two and with both, the hash of one event beside the feed of the other among them; a feed that the id lacks and one that is no label |
| `another_hash_is_other_and_an_equal_one_keeps_the_event_s_class` | one id posted twice with two bodies; another hash beside a row of the spool; three events of one delivery, with the hash of each |
| `a_record_is_judged_ahead_of_the_mark_the_lock_and_the_root` | each refusal on a whole root, on an absent one, under the mark and on a held root; the longest line and the longest id |
| `a_record_holds_1_048_576_lines_and_none_more` | the bound of lines, and the order of `long` and `many` |
| `a_record_from_a_pipe_is_accounted_for_as_the_same_lines_of_a_file` | a record that can be read once alone |
| `each_landed_end_keeps_its_status_and_its_line_with_a_record` | a torn root, a told pair, a class of entry 620 beside a spool that does not read, two reasons, the mark and a held root |
| `an_account_that_cannot_judge_ends_with_its_reason_and_no_line` | each reason of the account beside a control, and the order of the three; a body of another row, and each column that a body is compared with; on a paused root with a task that reads `halted`, the store's scope under a key of one byte, of 17 and of a text and under the kind 99, and an event under the kind 0; a scope other than the store's that does not decode |
| `the_row_at_the_least_position_decides_for_its_key` | two rows of one id with two feeds, where the reader hands over the row at the lower position last, ahead of the take-in and behind it, and the one event that the start makes |
| `a_done_task_beside_an_operation_that_is_not_confirmed_is_not_judged` | each state but `Confirmed`, on the one operation of a done task, behind a confirmed one, and with another ahead of a confirmed one; such a task whose event was stored ahead of it; a done task with no operation, one with a confirmed operation alone, and such a pair that no line names |
| `a_row_whose_own_fields_do_not_read_is_not_judged` | a kind, a key and a source of a row of the spool that the core's constructors refuse, and a column `delivery` of an event that is null or holds no delivery id, each with a feed in the line and without one, and with a line of another id; beside them another feed, another key, a source of another name, and an event of another delivery and one of the longest id, which pass |
| `a_hash_is_compared_in_each_digit_and_beside_a_feed` | the event's hash and four others, each with one digit turned: the first, the second, the last but one and the last; the event's hash beside its feed and beside another, and another hash beside its feed |
| `a_record_that_its_owner_cannot_write_is_read` | a record of mode 0400, whose one line is done |
| `a_bundle_in_the_spool_beside_a_held_event_of_its_id_is_spooled` | a bundle in the spool and an unbound event of its id under `intake`: with no feed, with each of the two feeds, and with a feed one letter short of either or one longer; a feed that is no label beside nothing |
| `a_stored_body_is_told_ahead_of_a_stored_task` | a named event whose task has no row, as the control, and beside it task bodies that do not decode |
| `a_root_that_the_three_reads_refuse_prints_no_row_of_the_account` | a root whose blob store lacks each payload, with a line that is `absent` and one that is `done` |
| `a_task_whose_time_cells_are_not_those_of_its_body_is_not_judged` | a number and a text in `claimable_from` of a done task; in `at_restart_bound` a time at a done task, a time and a number at a pending task below the bound, and null, another time, the own time as a text and no value at one at the bound; each beside the sound root, whose three tasks read `done`, `open` and `halted`; a root behind the step to layout 4, where the rows of the done task and of the one below the bound hold no value there, which reads the same |
| `the_account_and_its_reader_have_one_caller_by_the_sources` | the one call of each function, in the word's function or in the account |

In `crates/tod/src/serve/account.rs`, `a_line_takes_the_least_far_find_of_its_two_keys` holds the rule of the least far find
over each pair of classes. `a_delivery_column_reads_at_each_length_of_its_source` holds `is_delivery` against
`DeliveryId::to_bytes` for sources of 1 to 256 bytes, with a byte less, a byte more and a length past the end.
`a_record_of_a_kind_that_the_account_passes_over_agrees_with_no_row` holds that `agrees` refuses a kind that it names no
column for. The cases of `crates/tod-store-sqlite/src/tests/cells.rs` hold `read_first_values` against the engine's rows at
pages of 512 and 4,096 bytes with a log, a chain whose pointer names no page, rows whose first four values end at the last
byte that the page keeps and one byte behind it, rows at the last size of which a page keeps the surplus and one byte past it,
and its reasons. `read_cells` reads a record of 19 values and refuses one of 20, as before.

Seven rows of three landed cases change with the word's line: three of `the_word_check_takes_one_root_and_is_no_command`, two
of `a_whole_root_ends_at_status_0_with_the_engine_s_counts_and_moves_no_entry` and two of
`the_word_keeps_the_order_of_its_steps_and_is_the_reader_s_one_caller_by_the_sources`.

## Limits

- The root's hashes pair with no key. The word compares the hash that the event's row states and hashes no payload. A sender
  with standard commands cannot make `hash`, and the word writes no record.
- The account is of a stopped root at one moment. It says nothing of a delivery that the record lacks.
- A configured service binds no task to an event of the source `intake`, so a body of another feed ends `unbound` for good.
- With neither `feed` nor `hash`, an id that two feeds share reads as the one least far along, or as the one that stands alone.
- The account reads no project's source. A delivery that was posted on a project's path reads `absent`, until a ticket behind
  this one and issue 606 brings the account by project.
- The write of an `open` task may stand in the sink unconfirmed, where its operation is `Dispatched` or `Unknown`.
- A pause of a scope other than the store's is not told, and such a task reads `open`.
- A row of the spool is told by its feed alone. Two bodies of one id under one feed both read `spooled`, and so does each line
  with no `feed` where the key has a row, though a start takes in the first row alone.
- An operation whose row and index entries are both absent is not seen, so a done task that lost one so reads `done`.
- The account reads no row's position against its source's range, which the spool's own read does at the next start, and it
  does not tell a damaged text that still passes the constructors, which that read takes too where it is a key or a kind.
- A body that agrees with the columns named above is taken as it stands. The account passes over an event whose column
  `delivery` holds an id that no line names, whatever its body holds.
- The account compares with the body a row's key, the two time cells of a task, the column `delivery` of an event and the
  column `operation_task` of an operation. A row's other index columns stay uncompared, `pending_event_task` of an event among
  them, so a row passes with a value there that its body does not give, where the row's index entries agree with that value.
- A scope's row under the key of another scope is passed over, and so is a row under the code of another kind that the account
  does not read. The walk passes such a row where its index entries agree with it. Where the store's own scope stands under
  such a key or kind, its pause goes unread, and a task behind it reads `open` or `published`. A root with no row of the
  store's scope reads as not paused, since the first pause writes that row.
- The word holds two keys for each line, one event for each of them that has one, and one entry for each stored task and for
  each task that an operation names, beside the entries of the walk. Three readings each on one host (aarch64, a release build
  of the change that wrote this line, a root with no event, 1,048,576 lines with an id of its own each, the maximum resident
  size that GNU `time` prints) agreed within 1 MB: a peak of 361 MB with ids of 14 bytes, of 394 MB where each line holds a
  `feed` of four letters too, and of 885 MB with ids of 256. A build of `852f5959f546` read 388, 420 and 912 MB. That is no
  bound on the process. The rest is a count for aarch64 and no reading. Each stored event that a line names adds 112 bytes and
  the text of its kind. Each task takes a place of 32 bytes and one control byte, so 38 to 75 bytes in a large table by the
  reckoning of entry 609, and the old table stands beside the new one while it grows. A record in parts lowers the share of
  the lines and of their events, and leaves that of the walk and of the tasks.
- With a record the word reads the spool's log once more, and it holds the lock for that read and the account.

## The sentences of landed entries that this change ends

Each stands whole in its own file, which keeps its bytes. What holds now stands behind it. *With a record* means a call with
two values.

`610-the-word-check-judges-a-stopped-root-s-record-store-and-writ.md`:

- "It answers by a status and one line." With a record and a line outside `done` it answers by status 1, the rows on standard
  output and one line on standard error. Every other answer is still one line.
- "The word's opens refuse a link and do not wait on a pipe by those flags alone." That holds for each open of a file of the
  root. The record is opened by its path as given, so that open follows a link and waits on a pipe.
- "The word's opens go beneath the lock's descriptor." The open of the record goes by its path, ahead of the lock.
- "The word opens files for reading alone, with no engine: in step 5 each present main file, log and index file of a listed
  pair, and in step 7 the two files of the walk." With a record it opens that record too, ahead of them.
- "`cli::line` answers the first word `check` itself, as it answers `replace-spool`: one argument behind it is the root, and
  any other count prints `usage: tod check <root>` at status 2, with nothing on standard output." A second argument is the
  record, and any other count prints `usage: tod check <root> [<record>]`.
- The row "| a wrong line of words | 2 | `usage: tod check <root>` |". Its line is the new usage line, and status 2 is also a
  refused record.
- "Each end is one line." With a record the rows of the account can stand ahead of the line of its counts.
- "The line of a whole root goes to standard output, and every other line goes to standard error with nothing on standard
  output." With a record, the rows go to standard output, and the line of the counts to standard error at status 1.
- "It takes `tod check <root>` too, which `cli::line` answers." And `tod check <root> <record>`.
- "For the word status 0 is an answer: the record store is whole." With a record it also says that each line of it is `done`.
- "For the word status 1 is also a torn root, a told pair and a root that is not judged." With a record it is also a whole root
  with a line outside `done`.
- The row of `a_whole_root_ends_at_status_0_with_the_engine_s_counts_and_moves_no_entry`: "a full device as standard output;
  no root and two roots". The wrong lines are no value and three.
- "Ahead of step 1, and so ahead of the lock and of every open, it reads
  `tod_store_sqlite::READ_FLAGS`." With a record the word reads that record ahead of this read.
- "Its memory grows with the rows." With a record it also grows with the record's lines, with the stored events that they
  name, at most one for each key of a line, and with the stored tasks.
- "It passes a whole copy of an earlier moment and a root that lacks whole files." Entry 620 ends the second half. With no
  record such a copy still passes. With one, the word ends at status 1 where a line names a delivery that the copy lacks or
  holds at a class ahead of `done`, and at status 0 where the copy holds each line's delivery as `done`.
- "The word does not tell a log taken as empty. Only a refusal at the open does." It does not name one with a record either. A
  delivery whose rows stood in that log alone can read `absent` or `spooled` then.
- "The word prints nothing until it ends, and nothing bounds its time. It holds the lock for all of it, and a start waits for
  that lock by `LEASE_TRIES` pauses alone, so a start beside a long walk can be refused." With a record the word reads and
  judges that record ahead of the lock, and holds the lock for the rest of its time.
- "The list behind it, to which `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md` added three records,
  gains `check`." With a record it also gains the row `line=<n> class=<class>`.

`620-the-word-check-reads-across-a-stopped-root-s-stores-and-its.md`:

- "The word's own lines for `the schema page`, `the log` and `page size <n>` of a compartment or the spool have no case, and
  neither has a file that changes while the word reads." With a record,
  `an_account_that_cannot_judge_ends_with_its_reason_and_no_line` holds `spool: the schema page`. The others have none still.
- "A destination outside the root is not read, and neither are the deliveries between a cursor and the acknowledged position."
  With a record the account reads the first four values of every row of the spool's table `delivery`, those deliveries among
  them. It reads no position against its source's range, so it does not say that the interval is whole.
- "For the three reads it opens the main file and the log of the spool and of each compartment that an event names once more,
  and the sink, in the same way." With a record it opens the spool's two files once more again.
- "A record holds at most 19 values, the bound of the walk, and a rowid column reads as null in it." and "For a table of rowids
  the row's id stands behind the record's values, as one value more." Both hold for `read_cells`. `read_first_values` stops
  behind four values, does not count the others and hands over no row id.
- "The reads compare the files of one root with each other. The word is handed no record of a sender, so a root that lacks a
  whole acknowledged delivery in every store alike passes. A later ticket adds that comparison. Until it lands it is an
  operator's act." This is that ticket. With no record such a root still passes.
- "It refuses a root that lacks the file of an event's compartment, and does not judge one that lacks the spool or the sink
  alone. The rest holds." The rest is a whole copy of an earlier moment, and it holds with no record. With one it ends as the
  list above says.
- "A sink of a later moment than the record store passes." With a record it passes where each line is `done`.
- "The word holds in memory one entry for each distinct pair of a compartment and a payload hash of an event, one for each
  receipt and one for each cursor." With a record it also holds the keys of the lines, the events that they name and the
  stored tasks.
- "It also guards what the three reads compare." With a record it also tells each delivery that the record names and the laid
  copy lacks.
- "A later ticket may add a member behind `shared`, on both lines, and changes none that stands." Eleven members stand behind
  `shared` with a record, on the line of a whole root alone. The refusal's line and each line of a call with one value gain
  none. A later ticket may add a member behind `done`, on both lines of the account, and changes none that stands.
- "A pass, on standard output at status 0, is the line of a whole root with eleven members behind its last:". With a record
  that line stands where every line is `done`, with eleven more.
- "Rows of other kinds are passed over." `Stored::row` passes them over. With a record `Account::row` reads tasks and the
  store's scope too.
- "A body of those kinds that does not decode ends the word as not judged." With a record so does the body of a task and of the
  store's scope.
- "Not judged, on standard error at status 1, is `tod check: not judged: ` and the first of `a stored
  body`; `the spool or the sink`, or `a read failed: <kind>` where the look at the two fails; `a file changed under the walk`
  where a main file that a read would open stands and the list lacks it, or `a read failed: <kind>` where the look at such a
  name fails; `blobs: ` or `spool: ` with a reason of the reader or `page <n>`; `a receipt`; `sink: a read failed: <kind>`; and
  `a file changed under the walk` at the second look." With a record the account's three reasons stand behind the last of
  them.
- "Other tree kinds require the entire record to fit on the tree page." That holds for `read_cells`. `read_first_values` takes
  the front of a row that passes into other pages.
- "`Laid` is that reader for the walk and for `read_cells`: it opens the laid-over file, checks page 1 and fetches each page
  once." It is that reader for `read_first_values` too.
- "It reads the trees `base` and `source` of the spool, and the table `meta` and the index of the hashes of each compartment
  that an event names." With a record it reads the spool's table `delivery` too.
- "It holds it for the three reads as well." With a record it holds the lock for the account too.
- "A page ends so where it does not read as its tree's, states more cells than
  the engine admits, is reached twice, stands below the 20 levels, or holds a cell that passes into another page or that the
  caller refuses." `read_first_values` takes a row that passes into another page where its first four values do not.
- "`Page` is `read_cells`'s alone, and `tests/cells.rs` holds it." `read_first_values` answers it too, and the same file holds
  that.
- "It walks the log of the spool, and of each compartment that an event names, twice as well." With a record it walks the
  spool's log three times.
- "It also names `KIND_COLUMN` and `BODY_COLUMN`, the places of a row's kind and of its body in the values that the reader hands
  over." And `KEY_COLUMN`, `DELIVERY_COLUMN`, `OPERATION_TASK_COLUMN`, `CLAIMABLE_FROM_COLUMN` and `AT_RESTART_BOUND_COLUMN`.
- Under "What waits": "The comparison with a sender's record of its acknowledged deliveries." It waits no longer.

`628-the-way-back-from-a-configured-root-stops-at-a-compare.md`:

- "No landed line prints a key or reads a sender's record, so at the compare of the senders' ids an operator stops and sends
  nothing again." The first half holds. The second half ends, since `tod check <root> <record>` reads a sender's record. The
  page's own sentence at its point 4 says the same, and a later ticket of that page lays it.

`71-the-command-line-its-exit-statuses-and-its-lines.md`:

- "Exit 2: usage, with
  nothing on standard output and the usage line on standard error: no argument, an unknown word, a missing root, an
  extra argument, an id where none is taken, `cancel` with no id, a malformed id, and a word or an id outside UTF-8." A
  refused record ends at status 2 too, with nothing on standard output and a line on standard error that opens with
  `tod check: the record: `.

## What waits

- The account by project. Until it lands a line with `project` is refused, and the runbook orders no record on a root that
  holds projects.
- A record that the word writes, and a sender's `hash` by standard commands.
- The third read of entry 620 in a start.
- A play of the runbook's lines on the word.
