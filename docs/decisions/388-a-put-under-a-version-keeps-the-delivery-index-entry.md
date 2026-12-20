# A put under a version keeps the delivery index entry
Area: SQLite record store

SQLite chooses the indexes an `UPDATE` writes when it compiles the statement, from the column names of its
`SET` list: for each index that holds an entry of the row and names a column of that list, it deletes the entry
and inserts it again, whatever the values. The present statement `UPDATE` of
`crates/tod-store-sqlite/src/store.rs` names all thirteen index columns, so every later version of an event
(bound, handled) wrote its leaf of `record_delivery` again, though no put of the kernel changes an event's
delivery. Random delivery keys can place events from one chunk on different leaves. A leaf can hold several
events, and a handling commit of 30 events wrote more distinct pages as the store grew. A trial for ticket 388
over the kernel's take-in read a mean of 12.16, 27.84 and 34.25 pages a handling commit at 1,920, 19,200 and 192,000 stored
events, against 5.00 at each size under this decision.

A put under `Version(n)` takes three steps. First the narrow statement `UPDATE_KEPT` runs: the text of `UPDATE`
with `delivery = :delivery, ` taken out of the `SET` list and ` AND delivery IS :delivery` behind the `WHERE`
clause, so it changes the row at version `n` whose delivery is the put's and the engine leaves the row's entry
of `record_delivery` as it stands; `IS` matches two nulls, so a record with no delivery takes it too. Where it
changes a row, the put is done. Where it changes none, `version_of` reads the row: a missing row and another
version answer `Conflict`, and a cell that holds no integer of 1 or more answers damage at `Phase::Put`, the
answers and the two statements of the put before this decision. Where `version_of` reads version `n`, the row
holds another delivery, and `UPDATE` runs and writes every column. Every put under a version that the kernel
makes meets a row of its own delivery, so it lands by the first statement alone, or conflicts or answers damage
behind the first two. An engine error of each statement is a fault at `Phase::Put`. On a row whose entry of
`record_delivery` is missing, a put on the common path now lands and leaves that entry missing, where `UPDATE`
met the missing entry and the commit answered `Unavailable` with a fault at `Phase::Put`; a put that changes
the delivery still runs `UPDATE` and meets it.

| The row the put meets | Statements before | Statements now |
|---|---|---|
| at version `n` with the put's delivery | 1: `UPDATE` | 1: `UPDATE_KEPT` |
| missing, or at another version | 2; `Conflict` | 2: `UPDATE_KEPT`, `version_of`; `Conflict` |
| a damaged version cell | 2; damage | 2; damage |
| any, where `n` is 0 or has no successor in the column's range | 0; `Conflict` | 0; `Conflict` |
| at version `n` with another delivery | 1: `UPDATE` | 3: `UPDATE_KEPT`, `version_of`, `UPDATE` |

The rule: the fewest statements on the common path that keep every answer of the port on a store whose indexes
hold their entries, and among such forms the one that keeps a conflict at the two statements it took before.
The forms weighed, each built and run in the trial, with the trial's figures:

| Form | Common path | Conflict or damage | Changed delivery | Production lines in the trial | Pages a handling commit at 1,920 and 192,000 events in the trial |
|---|---|---|---|---|---|
| `UPDATE` alone (before) | 1 | 2 | 1 | | 12.16 and 34.25 |
| `UPDATE_KEPT` alone | 1 | 2 | `Conflict` | 5 | none: the port's suite fails at "the least key takes another delivery id" |
| `UPDATE_KEPT`, then `UPDATE` where it changes no row | 1 | 3 | 2 | 12 | 5.00 and 5.00 |
| `UPDATE_KEPT`, `version_of`, then `UPDATE` (this decision) | 1 | 2 | 3 | 14 | 5.00 and 5.00 |

The landed form of this decision counts 19 production lines, where `cargo fmt` splits the version check over
four lines. The trial's page figures are means over 32 handling commits of the kernel's take-in, counted by
tree; the test `handling_pages` counts the log's frames over eight handling commits of the store alone, and
reads 34 frames at each size it compares.

A conflict is an ordinary answer under competing workers; the third statement stands where the delivery changes,
which no production put does. The two statements stand as two literal texts, as `INSERT` and `UPDATE` each name
every column: one text for both by a `macro_rules!` item would take about 30 changed lines for 14. A change that
adds an index column names it in three texts, `INSERT`, `UPDATE` and `UPDATE_KEPT`, and its cases hold the
column at a put under a version. The test `handling_pages` of the crate holds that the handling commits of eight
chunks add as many frames to the log behind 19,200 stored events as behind 1,920, and, run by name, behind
192,000.

`UPDATE_KEPT` keeps the twelve other index columns in its `SET` list, and each of the eleven other indexes
names one of them, so the engine still writes a row's entry of each of those indexes again where the row holds
one, whatever the put keeps. Among them stand five entries that a put of the kernel keeps:
`record_pending_source` and `record_pending_correlation` when an event is bound and stays pending, and
`record_wait_task`, `record_operation_task` and `record_claimable_from` at a put that keeps their column.

This entry narrows three standing sentences and edits none of their files.
`37-index-columns-from-index-entries.md`, lines 4 to 6: a put under a version names `delivery` in the
statement that changes its row only where the row's delivery differs from the put's; behind the commit every
cell equals the put's value. `35-the-record-store-has-four-indexed-reads.md`, line 19: narrowed in the same way;
its conclusion stands. `37-one-contract-transaction-is-one-sql-transaction.md`, lines 12 to 14 and the rows of
its table at lines 42 and 43: a put under a version may run `UPDATE_KEPT`, `version_of` and `UPDATE`, and "a
put changes no row" reads as "no statement of the put changes a row".
