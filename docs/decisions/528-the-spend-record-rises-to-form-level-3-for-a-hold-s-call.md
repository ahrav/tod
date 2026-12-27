# The spend record rises to form level 3 for a hold's call
Area: Stored form

This is the second raise under `190-each-record-kind-has-its-own-stored-form-level.md`, by that entry's rules. A hold of
the spend row gains its call as a last field, for the pass of
`528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`. A store that a binary of form level 2 made can hold level 1 spend
rows, so the shape does not change in place.

## The rules of this raise

- **The level.** `RecordKind::Spend` rises from level 1 to level 3, since by entry 190 "the next raise of any kind takes
  3". `FORM_LEVEL`, the highest level of any kind, is 3, and the next raise of any kind takes 4. `Event` and `TraceEntry`
  stay at 2, and each other kind at 1. The compile-time assertion beside `FORM_LEVEL` holds these three levels.
- **The shape.** `Hold` gains `call: Option<(RunId, u64)>` behind `reserved_at`. Absent, it is the one byte `00`. Present, it
  is `01`, the run id's 16 bytes and the position as a varint, so a hold is 1 byte longer with no call and 18 bytes longer
  with a call at a position below 128. No other field of the row moves.
- **The reader.** `decode` reads a spend body tagged 1 through `SpendLevel1` and `HoldLevel1`, private frozen copies in
  `crates/tod-core/src/records/form/level_1.rs`, with the refusals that entry 190 states for a lower body, and fills each
  hold with no call. A spend body tagged 2 is `Malformed`, whatever follows the tag and once the length bound holds: no
  binary wrote one, so level 2 of this kind has no shape. A tag above 3 is `NewerThanReader` with the reader 3.
- **The writer.** `encode` writes level 3 alone, and `Spend::new` stamps `RecordKind::Spend.level()`. A put of a spend row
  with the version 1 or 2 is `Invalid` on both adapters. A stored level 1 row keeps its bytes until the next put of its
  scope's row.
- **The store.** A new SQLite store's `meta` row holds form level 3. The service's start alone raises a standing store. It
  opens the store by `SqliteStore::open`, which raises a store at level 1 or 2 to 3, as
  `190-the-store-s-form-level-is-raised-at-open.md` states. An operator's word of this binary (`status`, `pause`, `resume`,
  `cancel` or `replace-spool`) opens a store at level 2 as it finds it and leaves it at 2, by
  `527-an-operator-s-word-opens-the-record-store-at-the-form-level.md`. No word puts a spend row, the one kind whose put
  through a handle at level 2 is `Invalid`. An earlier binary's reopen of a raised store is held by the persisted level,
  which that binary refuses with `NewerFormLevel`, and by no run of that binary in this repository's cases. Four cases of
  `crates/tod/tests/serve.rs` read the persisted level of a store at level 2: behind the words, behind a start that raises it
  and behind a start that refuses its log.
- **What ends.** Clause (b) of entry 190 lets the shape of a kind change in place until the first store that outlives a test
  run. No entry has recorded that event yet. For `Spend` that leave ends here, for both shapes, so that no store's spend rows
  depend on when the event is recorded. Its level 1 shape, its two level 1 golden constants and what a level 1 body fills to
  are frozen. Its level 3 shape and its two level 3 golden constants are frozen from the landing of this change: a later
  change to a hold or to the row takes the next level. The leave of every other kind stands as entry 190 has it.
- **One limit.** No bound but `MAX_BODY_LEN`, 1,048,576 bytes, holds the count of a row's holds, and a level 1 row of `h`
  holds is `h` bytes longer at level 3. A level 1 row longer than `MAX_BODY_LEN - h` bytes and at most `MAX_BODY_LEN` reads,
  and a put of it with all its holds is `Invalid`. A level 1 hold takes 18 to 36 bytes, so such a row needs at least 28,000
  standing holds. With holds of 18 bytes, the smallest, in the plain level 1 golden:

  | Holds | Level 1 body, bytes | Level 3 body, bytes | `encode` |
  |---|---|---|---|
  | 55,186 | 993,388 | 1,048,574 | writes the row |
  | 55,187 | 993,406 | 1,048,593 | `TooLarge` |

  The core's case `a_level_1_spend_row_of_55_187_smallest_holds_reads_and_is_too_large_at_level_3` finds both rows. A settle
  puts the row with one hold fewer, so the row of 55,187 holds still settles one of them at a charge of nothing. From 55,188
  holds on, a settle ends with `KernelError::TooLarge`, and every hold stands and counts against the cap: measured once each
  at 55,188, 57,000 and 58,252 holds in a SQLite store raised from level 2, the last row at `MAX_BODY_LEN` itself. The
  clearing pass ends at such a row with its holds standing too, since a level 1 hold names no call. A settle is the kernel's
  one removal of a hold and takes one a put, so no verb of the kernel shrinks such a row at level 3.

  An operator drains the scope's holds on the earlier binary, ahead of the first start that raises the store, until each
  spend row's level 1 length plus one byte for each hold left is at most `MAX_BODY_LEN`. There a settle writes level 1. A
  dead run's hold needs a call of `Kernel::settle_spend` there, and no command of `tod` makes one. A start raises the store
  whatever the length of its rows. A store with no provider wired holds no hold: the peer that `tod serve` wires asks for no
  model call and no provider call, and `reserve_spend` has no caller outside the tests.

## The class of the change

The edit is backward compatible only: this reader takes level 1 and level 3 bodies, and an earlier reader refuses tag 3
with `NewerThanReader`. Readers come first. One change can hold both the reader and the writer, because no earlier binary
reads a store that holds a level 3 body. A service's data directory has one owning process
(`305-a-root-has-one-owning-process.md`), and a start commits the raise before its open returns a handle. A handle of the
earlier binary that was open when the raise ran is quarantined at its first commit that compares the `meta` row.

A rollback of the binary across this change is not safe, since no binary lowers a level. Once this binary has raised a store,
an earlier binary refuses it with `NewerFormLevel { found: 3, known: 2 }`, whether or not a level 3 body was written. Only a
copy taken ahead of the raise takes the earlier binary back: a copy of the whole data directory, taken with the service
stopped and every connection to the store closed. Everything committed behind the copy is lost with the rollback. A copy of
the record store alone is not enough, since a start compares the stored cursor with the spool.

## The comparison ahead of the raise

`455-the-first-use-step-requires-a-whole-log-header-at-each-count.md` says under "What waits" of a comparison that runs ahead
of the migration's commit: "That comparison is the first Scope line of the first ticket that adds a layout step or raises the
form level, and no part of this rule." This raise is that ticket's, so this change carries the comparison.

Where the log beside a store holds a byte and the `meta` row's form level is below this binary's, `validate` in
`crates/tod-store-sqlite/src/lib.rs` runs the comparison of entry 455 ahead of the migration's commit. A log header that
fails its sum is refused there at "compare the log with the engine's index". The main file, the log and the level stay as the
open found them.

- **At layout 2 or above** the whole first-use step runs ahead: the comparison, the checkpoint that empties the log and the
  sync. The migration then writes its frames, one where the raise alone is pending, and the step runs again over them. The
  second run stays, since an admitted open returns beside an empty log. A refusal behind the first run leaves the log's
  commits in the main file, as the table of `364-the-record-store-s-third-layout-step-puts-pending-events-in.md` has it for
  the third layout step.
- **At layout 1** the comparison runs alone and the log keeps its frames, since the migration refuses a store of layout 1 that
  holds a record and keeps both files' bytes.

The order was found by the campaign's outside seat, which built none of this change. On 26 December 2026 it laid the
production lines of `7654aa8c` on `63383398` and changed one byte of the log's header, the byte at offset 27, on roots at
level 2 that a kill had left with logs. The first start raised each store and read as healthy, with the log's frames gone. On
five bases 62, 62, 63, 63 and 0 of 560 tasks and 74, 74, 74, 74 and 42 trace entries of the base's dump were absent. The seat
made that header by hand: none of its 3,260 kills left one.

A start that is refused behind the record store's open, at the spool, the blob root or the listener, or that is killed behind
the raise's commit, has raised the store, so the copy of the data directory is taken ahead of the first start attempt.

Four cases of the SQLite adapter's `src/tests.rs` hold the order: a changed header at level 2 beside the same header at level
3, at level 1, and at layout 1, and a sound log at level 2, whose syncs show the comparison ahead of the raise and whose
records all read. One case of `crates/tod/tests/serve.rs` holds that a start refuses such a root with the line of
`tod status` and leaves it at level 2.

## The ruling

The campaign's decision panel ruled on the form as built on 26 December 2026, both seats passing. A commit that changes the
stored form, a class's charge, a rule, the cap, the conduct of a failed pass or the bound brings the change back to the
panel.

## The golden constants after this change

The frozen reader's table `LEVEL_1_GOLDENS` holds six bodies: the four of `Event` and `TraceEntry`, and the two of `Spend`
(38 and 76 bytes), whose hex text moved there unedited from the goldens table. The goldens table keeps 25 bodies, with the
two of `Spend` at level 3: the plain row of 38 bytes, and a full row of 95 bytes with one hold that names a call and one
that names none. `spend_golden_by_hand` states both levels field by field, with the first hold linked and unlinked.

## The cases on the tag and the version

The cases of entry 190 run over `Spend` at both levels. The oracle for a raised spend body puts one `00` byte behind each
hold's `reserved_at`, since the fill stands inside the list and not at the body's end. `a_spend_body_tagged_2_is_malformed`
reads the four goldens under tag 2, with their own version and with version 2. `an_option_holding_zero_bytes_stays_set`
gains a call of a zero run id at position 0, and the helper `shape` counts a hold's call as an option of the row. In the
SQLite adapter, `a_store_at_level_2_opens_raised_and_its_level_1_spend_row_takes_a_call` opens a store at level 2 that holds
the full level 1 golden, reads it with no call, puts it with a call and reads that back. The two cases of a `meta` table with
a second row run at the levels 1, 2 and 3.

## The sentences this file replaces

In `190-each-record-kind-has-its-own-stored-form-level.md`:

- "`RecordKind::level` gives each kind its level: 2 for `Event` and `TraceEntry`, 1 for every other kind".
- "the next raise of any kind takes 3".
- "A compile-time assertion beside `FORM_LEVEL` holds `Event` and `TraceEntry` at level 2 and every other kind at level 1,
  since `decode` reads every tag below a kind's level through the level 1 copies of those two kinds".
- "A tag below the level selects a private frozen copy of that level's shape, `EventLevel1` or `TraceEntryLevel1`". A spend
  body's tag 1 selects `SpendLevel1`, and its tag 2 selects none.
- "A new SQLite store's `meta` row holds form level 2".
- "Three clauses hold until the first store that outlives a test run; the change that first makes a binary open a store for
  work adds the decision entry that ends them. (a) The reader and the writer of a raise land in one change." The reader and
  the writer of this raise land in one change on the ground that "The class of the change" above states, whether or not the
  end event is recorded. "What ends" above holds what this file changes of clause (b).
- "Readers come first, which one change that holds both the reader and the writer meets until the end event." This raise
  meets it on that same ground.
- "optional field `j` of a kind is set where bit `j` of the seed is 1". The seeded cases draw the call of each hold on its
  own, from the seed's stream.
- "The frozen reader's table holds four", and of its list of constants that may change until the end event, the two of
  `Spend`.

In the other files:

- `190-a-put-s-schema-version-follows-its-kind-s-level.md`: "2 for `Event` and `TraceEntry`, 1 for every other kind".
- `190-what-the-level-2-fields-of-event-and-traceentry-mean.md`: "2 for `Event` and `TraceEntry`, 1 for the others".
- `190-the-store-s-form-level-is-raised-at-open.md`: "a put of each of the ten other kinds writes level 1". A put of `Spend`
  writes level 3. The same file: "the highest level of any record kind, 2 in this change", which is 3; "a failed call leaves
  the store whole at level 1 or at level 2", where a failed call now leaves the level the store had, 1 or 2, or 3; and of the
  kill case's sites 2 and 3, "a peer reads level 2", where it reads level 3.
- `364-the-record-store-s-third-layout-step-puts-pending-events-in.md`: "A new store's `meta` row holds `(1, 3, 2, 0)`", for
  its third cell alone. The form level of a new store is 3.
- `190-a-meta-table-with-a-second-row-is-refused-at-open.md`: "in a store at form level 1 and in one at form level 2". The two
  cases also plant the second row in a store at form level 3.
- `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`: the example line of `tod version`, "form_level=2".
  `tod version` prints `form_level=3`.
- `79-spend-is-the-twelfth-record-kind-with-the-code-12.md`: "A `Hold` holds `correlation: CorrelationId`, `amount: Cost` and
  `reserved_at: Timestamp`", and "The stored form stays at level 1".
- `34-the-rules-that-keep-stored-bytes-stable.md`: "A record gains a field only at its end, after every existing field", and "a
  field added later stands after `schema_version`". The later field of `Spend` stands at the end of each hold, inside the
  list, and `schema_version` stays the row's last field. The same file: "raises the level by one". By entry 190's one rising
  sequence, this raise goes from 1 to 3.
- `527-an-operator-s-word-opens-the-record-store-at-the-form-level.md`: "with eleven kinds in the place of the ten" that
  write level 1. Ten kinds do, and `Spend` writes level 3. "Through a handle at level 1 a put of `Event` or `TraceEntry` is
  `Invalid` and writes nothing." So is a put of `Spend` through a handle at level 1 or 2. "Every store that a service of the
  default branch made stands at level 2, so the first store that this keeps is one that meets the next raise." This raise
  is that one.
- `455-the-first-use-step-requires-a-whole-log-header-at-each-count.md`: "a record store that owes the form-level raise:
  `validate` commits it ahead of the step and writes the log's header anew over one that is not whole." The comparison now
  stands ahead of that commit.
- `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md`: "Behind the checks, with every pending layout step and
  the raise of a lower form level committed, and ahead of the handle's making, the call reads the log's entry by its name
  again". Where a raise is pending beside a log that holds a byte, the call also does so ahead of the raise.
- `190-the-store-s-form-level-is-raised-at-open.md`: "Where that policy gives up under a peer's held write lock, the call fails
  with that step text and the class `Busy` and writes nothing." Beside a log that holds a byte the comparison asks for the
  write lock first, so a lock held then answers `Busy` at "empty the store's log".

In this file's own text ahead of the join with the change of issue 527:

- "A new SQLite store's `meta` row holds form level 3, and `open` and `from_connection` raise a store at level 1 or 2 to 3,
  as `190-the-store-s-form-level-is-raised-at-open.md` states." Every open of this binary raised a standing store then.
  "The store" above says which open raises one now and which leaves it.
- "An open raises the store whatever the length of its rows." and "an open commits the raise before it returns a handle".
  Both now say that a start does.

## Rustdoc that this entry holds

The builders' comment check refused three wordings of each of two sentences, so both keep their earlier text. The rustdoc of
`decode` names `Event` and `TraceEntry` alone among the kinds it reads below their level: it also reads a `Spend` with tag 1
through `level_1::spend`, and answers `Malformed` for a `Spend` with tag 2, a cause that the doc of `FormError::Malformed` does
not list. A test's doc in
`crates/tod-store-sqlite/tests/store_file.rs` says that `open` commits "the change to level 2" on a store at form level 1:
`open` raises it to `FORM_LEVEL`, which is 3.
