# The tasks at the restart bound are a third due entry
Area: Ports

The tasks at the restart bound are a third time-ordered entry of the record store's port, beside the claimable
tasks and the open waits' deadlines. `IndexEntry` gains `AtRestartBound(Timestamp)` behind `OpenWaitDeadline`
and ahead of `Source`, which stays last, and `DueIndex` gains `AtRestartBound`. `index_entries` gives a task the
entry where `claimable_from` gives it a time and its `grants_since_step` stands at or above
`tod_core::verbs::RESTART_BOUND`, 8, and the entry's time is that claimable time. `IndexEntry::kind` and
`DueIndex::kind` answer `Task` for it, and `DueIndex::time_of` gains its pair. `records_due` and `records_with`
answer the entry by the sentences they hold; no trait method and no sentence of a trait method changes. For a
task the entry follows the count and the claimable time: the grant that brings the count to 8 enters it at that
grant's expiry plus one millisecond, each later grant and each renewal moves it with the claimable time, a
committed step and a cancel take it out, and a task at the bound that waits or is done holds none.

## The ruling and what speaks against it

The project's decision panel ruled the form on 19 December 2026, two seats, both for it: the read is an entry
under the two general reads of the port and no new trait method, as
`56-two-general-indexed-reads-and-eight-index-entries.md` ruled for every lookup; `index_entries` stays the one
definition of which records an indexed read matches; and the port's suite holds the new entry by its rules for a
time-ordered entry over every adapter. A method with a default body that walks the claimable index was weighed:
an adapter that forgets the read would scan in silence, and a status would answer from as many committed states as
it reads pages. Both reads of `tod status` page the restart-bound index. Neither scans the claimable backlog or
passes its alerts to the other read.

The price the ruling names: the port's definition of an entry now holds a rule of the kernel, the bound of 8, and
the SQLite adapter stores that judgement in rows.

The entry of #56 keeps its bytes, and this entry amends its counts: `records_with` answers all fourteen entries,
the twelve of #56, `Source` of `71-every-source-cursor-holds-the-index-entry-source.md` and `AtRestartBound`,
where #56 reads "all twelve entries"; `DueIndex` names three time-ordered entries, where #56 reads "the two
time-ordered entries"; and the suite's fixture of the due read holds three arms, where #56 reads "a fixture of its
own for the two time-ordered entries". The suite runs the rules of a time-ordered entry once for each index of
its two literal lists, in `stopped_handle_refuses_commits` and in `entries_hold_their_records`, which gain the new
index. `due_fixture` gains a third arm: the eight matches of the claimable fixture at counts of 8, 9 and
`u32::MAX`, and as misses four tasks at the bound that hold no claimable time (waiting, done, cancelled, and
running under an expiry of `u64::MAX`) and four claimable at the fixture's time below the bound, at 7 and at 0,
without a lease and under one. `tasks_claimable_from_a_time` takes the index: for the new index it builds its
candidates and its misses at the bound, adds one miss claimable at the time at a count of 7, reads the misses'
times through the index's own `time_of`, and takes the residue 2 in `exact_time_reads`.

## The column, the fourth step and the fill

The SQLite adapter holds the entry in the column `at_restart_bound`: the entry's time as 8 big-endian bytes, null
where the record holds no such entry, as the two time columns hold theirs. `ENTRY_PARAMS` and the entries of
`Columns` grow from twelve to thirteen, `column` and `due_column` gain their arms, and the insert, the update and
the kept update of #388 each set the column from `index_entries`, as the take step of #364 had the kept update
set the compartment. `records_due` builds its statement from the column's name, so the index is named
`record_at_restart_bound`.

A handle of the record store that has used each of its kept texts keeps 55, under the statement cache's `KEPT` of
64, where `408-the-three-stores-keep-their-statements-compiled.md` reads 50: the case
`each_data_statement_of_a_serving_path_runs_compiled_from_its_first_use` of `tests/kept_statements.rs` counts the
two pages of `records_with` for the new column and the three pages of `records_due` for the new index beside the
50.

`STEPS` gains a fourth step behind #364's third. The first three keep their text byte for byte and
`LEAST_POPULATED` stays 2. The step adds the column to `record` with `ALTER TABLE .. ADD COLUMN`, behind `body`,
and makes the partial index `record_at_restart_bound` on `(at_restart_bound, key, kind)` where the column is
set, the form in which #364 restated the two time indexes. No read takes the column from a row without the row's
body: the due read and the exact-time read answer the record, and the fill reads the body.

`tod version` and `tod status` report `records_layout=4`. This replaces the `records_layout=2` value in the
example in `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`, which records the earlier layout.

A row of a store of layout 2 or 3 holds no value in the new column, and the step's SQL cannot take the count from
a body, so behind the step's text, inside the write transaction of `migrate`, the adapter walks
`record_claimable_from` in pages of 64 and decodes each task's body. It writes the cell where the body decodes,
is the row's task, and `index_entries` of it holds the new entry at the time of the row's `claimable_from` cell.
The third step's fill and the fourth's share one loop over a pair of statements, a write and a judgement of a
row; the third's statements and its judgement keep their text and their effect. The fill is tied to the fourth
step's text as #364's is to the third's, so `create` runs it over no row and a store of layout 4 never meets it
again. A store of layout 2 runs the third step with its fill and then the fourth with its fill, in one
transaction; a store of layout 3 runs the fourth alone.

A row whose body does not decode, or is not the row's task, keeps a null cell. Status omits it. A claimable-index
read reports a malformed body or a mismatched key as damage. With a valid key and a body at a newer form level,
the read returns `Refused` and the handle stays usable.

On a store that holds rows the step runs under the write lock. `record` is a `STRICT` table with check
constraints, and for such a table the engine ends `ALTER TABLE .. ADD COLUMN` with its quick check of the table,
which reads every page of `record` with the overflow pages of every body and every page of its indexes; the
index build then reads every leaf of `record`, and the fill every claimable task's body. So the step reads about
the whole file once. It writes the schema's rows, the index's root and one row and one index entry for each
task at the bound. A row that the quick check refuses, a cell of another storage class or a failed check
constraint, fails the step: `open` answers the engine's error at the pending steps and the store stays at its
layout, as #364's step leaves a table that the engine refuses. Such a store of layout 3 opens at the base and
answers the row as damage at a read. A store that the first deployment creates with this binary meets no row.
The step runs once in a store's life, inside the open that holds the data directory's lock, and no read ahead of
the lock is added; #364's entry asks a later step that makes an index on a standing store to weigh such a read,
and the step's time below is the weighing. A rebuild of the table would write every row where this step reads
it, and was not taken.

The third step keeps its log budget. On its test store the fourth step adds one frame, the new index's root:
`32 + 444 * 4_120` bytes where #364's case read `32 + 443 * 4_120`.

Under the write lock, the fourth step reserves room for the existing log, the commit frame and sector padding.
It uses the remaining room to cap SQLite's page numbers for the transaction. Repeated spills of the same page
overwrite its uncommitted frame. This bounds the log a replacement worker may need to open after a crash. If the
existing database already exceeds the page limit, the open returns `LogBudget` even if no task needs an update.
If the index needs another page beyond the limit, SQLite returns `Full` and the transaction rolls back. A
successful migration restores the connection's original page limit before the handle serves requests.

A store of layout 2 runs the third and the fourth step in one transaction under that page limit. At the smallest
frame bound that the third step's budget admits, the limit is `2 * pages - 1` at 4,096-byte pages, and the two
steps reach 1.95 to 2.20 times the starting page count on stores of subjects. Measured on one host at that page
size: the open ends well through 2,400 subjects and returns `Full` from 2,600. The transaction rolls back and the
store stays at layout 2 with its page count. Computed and not measured: under a release build's `MAX_FRAMES`
the band is a store of layout 2 between about 64.9 and 71.5 GB. The case
`the_third_step_runs_where_its_log_budget_fits_the_frame_guard_and_the_log_it_leaves_opens` opens 2,000 subjects
at that bound and passes with three pages to spare, 142 of 145, so a larger fixture turns it.

Once the step commits, a binary whose steps end at layout 3 refuses a fresh open of the store with
`OpenError::NewerLayout { found: 4, known: 3 }`: putting the earlier binary back does not undo the step. Each open
of the record store by this binary commits the step, an operator command's open of a stopped service's root among
them. A service that goes back to an earlier binary restores the spool, the record store and the blob store as one
unit (`67-one-host-one-user-the-three-stores-restore-as-one-unit.md`), from copies taken with every connection
closed before this binary's first open. A handle of the earlier binary that stays open across the step meets the
moved `meta` row and schema at its next commit, which faults the handle at `Phase::Meta`.

## The limit: the bound is a stored byte

The column makes the bound a stored byte. `checked` compares a row's time cell with `time_of` of the decoded
record, which the reading binary computes from its own bound: a set cell over a count below the reader's bound is
damage, and a null cell over a count at or above it is a row that the index does not return, in silence. So a
later change of `RESTART_BOUND` owes a layout step that fills the column again, and no code of this ticket serves
that step. Two sentences end by this:

- Of `215-claim-refuses-a-task-at-the-restart-bound.md`: "The figure is the core's constant
  `tod_core::verbs::RESTART_BOUND`, and no stored byte holds it, so a later change of the figure moves no stored
  form." It ends: the SQLite adapter's column follows the bound, and a change of the figure owes a step that
  fills the column again.
- Of `337-the-sentences-that-a-stand-ending-by-time-ends-or-narrows.md`: "no stored byte holds the bound or the
  rest's figures." It ends for the bound. The rest's figures stay in no stored byte, so the sentence of
  `337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md` on them, that the core holds `REST_TERMS`,
  `REST_BASE_RESTS` and `REST_CEILING_TERMS` beside `RESTART_BOUND` "and no stored byte holds them", stands for
  the rest's three figures.

## The status reads the entry

`restart_alerts` reads `DueIndex::AtRestartBound` in the place of `DueIndex::ClaimableFrom`. It keeps its checks
of a page's length, of a row's time and of the order, and its filter on the count, which now holds for every row
the index returns. `Kernel::status` and the two reads of `tod status` keep their code: each read is one page where
fewer than 64 due tasks stand at the bound, where it was one page for every 64 due claimable tasks. The alerts a
status answers, their order and their tokens do not change. These sentences of landed entries, found by the words
`claimable index` over this directory, end where they say that the status walks the claimable index; the status
walks the index of the tasks at the bound, and the command walks that index twice:

- `215-claim-refuses-a-task-at-the-restart-bound.md`: "`Kernel::status` walks the claimable index behind the
  sources' alerts and lists, in the index's order, each task whose count is at or above the bound and whose
  claimable time is at or before the read's clock, as a standing alert of the kind `restarts`, and writes no
  note: `recorded` says whether the read's lookup found the stand's note." It now walks the index of the tasks at
  the bound, which holds exactly those tasks with their claimable times.
- The same entry: "The walk reads every due task, so `status` gains a read that grows with the backlog;" ends:
  the walk reads the due tasks at the bound, and its reads grow with them and not with the backlog. The rest of
  that sentence, on the listing's memory, stands.
- The same entry: "`tod status` reads `Kernel::status` twice, once for its sources ahead of `raise_alerts` and
  once for what it prints, so the command walks the claimable index twice." The command walks the index of the
  tasks at the bound twice.
- `215-the-fourteen-cases-of-the-pause-and-the-restart-bound.md`, case 13: "`status` lists each claimable task at
  the bound as a standing alert of the kind `restarts` that names the task, by a walk of the claimable index,
  until the task is cancelled or a step sets its count back." The walk is of the index of the tasks at the bound.
- `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`: "nor `Kernel::status`, which walks the
  claimable index;" `Kernel::status` walks the index of the tasks at the bound; the handler calls it no more than
  before.
- `337-one-stand-at-the-restart-bound-keeps-one-note-and-one-alert.md`: "`Kernel::status` lists a task as #215 has
  it: a task whose count is at or above the bound and whose claimable time is at or before the read's clock, by
  the walk of the claimable index." and "A `restarts` line reports a due task of the claimable index whose count
  stands at or above the bound," The listing walks the index of the tasks at the bound; a `restarts` line reports
  a due task of that index.
- `215-the-sentences-that-the-pause-and-the-bound-in-claim-end.md`, on the read order of
  `71-the-operator-s-value-types-stand-in-the-kernel.md`: "behind the sources the read walks every page of
  `DueIndex::ClaimableFrom` through `at`, `alerts` ends with one restart alert for each due task at the bound in
  the index's order". Behind the sources the read walks every page of `DueIndex::AtRestartBound` through `at`;
  `alerts` ends as before.

The sentence of `215-the-sentences-that-the-pause-and-the-bound-in-claim-end.md` and of
`215-claim-refuses-a-task-at-the-restart-bound.md` that `Kernel::next_work` reads one page of the claimable index
stands: a worker's seek and `next_work` read the claimable index as before, and a task at the bound stays in it.

## The counts of earlier entries

- `36-one-table-for-all-kinds-with-index-columns.md` and `37-index-columns-from-index-entries.md` count the
  first step's five index columns and four partial indexes, which #56 and #364 grew; a put now writes thirteen
  entry columns with `pending_since` and `pending_compartment`, and the table holds thirteen partial indexes
  beside its primary key.
- `36-layout-steps-under-user-version.md`: a projection that arrives as an added column, a partial index and a
  backfill runs inside `open` here, as #364's entry has it for the third step's fill: the fourth step's fill runs
  in the write transaction of `migrate`.
- `364-the-record-store-s-third-layout-step-puts-pending-events-in.md`: "`STEPS` holds three steps" reads four;
  its twelve indexes remade under the third step stand, and the fourth step adds a thirteenth entry index; a
  created store's schema holds 16 rows where it held 15, and `user_version` and the `meta` row read 4. Its
  sentence that the case of `tests/handling_pages.rs` "compares the least sum of eight such commits over three
  stored counts a chunk apart" ends: the case reads the three sums of each side as "The moved cases" below states,
  since the least of three sums passed a rise at one or two of the three counts.

## The moved cases

Each moved case keeps an exact equality, and each stands in a commit of moved cases alone. The kernel's case
`acceptance::claim_bound::status_lists_a_task_at_the_bound_until_its_cancel` and its double `Bent` count and bend
the reads of `DueIndex::AtRestartBound` where they counted those of `DueIndex::ClaimableFrom`, and the case's
queued pages and `due_pair` read that index. The walk behind a row that a commit moves past the first page reads
2 pages, as before, and so does the walk where the clock moves between two pages; one task at the bound behind 64
tasks below it reads 1 page, where it read 2; and the row due past the cutoff is a task at the bound under a live
lease, where it was a task granted once.

Thirty of the adapter's 31 cases move by one step, as #364's moved by one: the count of steps, the layout a refusal names,
each `meta` row and `user_version` that a case pins, and the schema's rows. `created_schema_equals_the_pinned_rows`
pins 16 rows, the new index's and the table's text with `at_restart_bound BLOB` behind `body`, and two cases count
16 schema objects. The case of the third step's log moves by one frame, the new index's root, to
`32 + 444 * 4_120` bytes. `refusal_reason_follows_the_cut_length` keeps its bytes: the root page of
`sqlite_autoindex_record_1` times the page size is still the created file's length.
`an_empty_layout_one_store_reopens_at_its_migration_budget` keeps its bytes: the raise through four steps fits the
budget's figure. By the lead's rulings the lists of index columns of `tests/indexed.rs` and
`tests/put_statements.rs` gain the column and read 15 names, and `COLUMNS_OF_OTHER_KINDS` of
`tests/put_statements.rs` reads 9 names, so its case counts 9 stray cells where it counted 8. The case of
`tests/handling_pages.rs` takes its stricter form: on each side of 1,920 and 19,200 stored events the three sums a
chunk apart, sorted, hold the two smaller equal and the largest equal to them or exactly 32 frames above, the
edge's four frames in each of eight commits, and the smallest is equal across the sides. The sums read 31, 31,
31 and 63, 31, 31 under layout 4, as under layout 3.

## The rows the builder read

These historical measurements used release builds on one otherwise idle aarch64 host with one volume. They
predate the merge of the statement cache and do not measure the final PR head. The status fixture was
`crates/tod/tests/operator_pace.rs` of the branch
`tod/tod-1/outside/use-operator-walk/bet-18` laid over it in a scratch tree and committed nowhere; the base holds
#363 and #364, which the ticket's measurement did not. The root was built by the base's binary with
`TOD_PACE_DEPTHS=155863` and the case `a_root_is_built_to_each_depth_bound_and_kept`, and held 153,381 pending
events, each with its task (the ticket's measurement held 155,863), in a store of layout 3 of 140,275,712 bytes.

The status beside the working loop, read over a copy of that root by
`TOD_PACE_ROOT=<kept root> TOD_PACE_REPLAY=20 TOD_PACE_WINDOW=100 TOD_PACE_STATUSES=5 cargo test --release --locked
-p tod --test operator_pace -- --nocapture --test-threads=1 --exact a_kept_root_replays_and_serves_at_its_depth`,
with `TOD_FORM` and `TOD_FORM_*` unset:

| Tree | A status alone, in process | A status through the endpoint beside the working loop | Due reads a status |
|---|---|---|---|
| Base `96019fd0` | 427 to 428 ms (2,269 ms at the first) | 4,881 to 8,557 ms | 4,794 pages, 306,722 rows |
| Pre-merge layout-4 build | 50 to 51 ms | 69 to 75 ms | 2 pages, 0 rows |

On that build, the three pending summaries took about 50.7 ms together.

The step's time: the first `open` by build `16896ec8` of a copy of that store, at 153,381 claimable tasks of which
none stood at the bound, took 329 ms and 327 ms with the store's file in the page cache, and 15.8 s and 16.8 s
with it out of the cache (dropped by `dd iflag=nocache count=0`, read back by `fincore` as 0 bytes resident). The
step wrote 3 frames. An open of the raised store, with no step pending, took 4 to 6 ms out of the cache. Out of
the cache the step passes the busy timeout of 5 s that a second connection asking for the write lock inside the
step would meet; the open holds the data directory's lock while it runs, and the step runs once in a store's life.
For as long as the step runs, the open holds the store's write lock, so a second handle's busy timeout of 5 s ends
ahead of it; a deployment runs a build that carries a layout step by a start outside its service unit, on a root
that no other process holds. No read ahead of the lock is added.
