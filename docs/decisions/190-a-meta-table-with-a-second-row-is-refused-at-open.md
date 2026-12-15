# A `meta` table with a second row is refused at open
Area: SQLite record store

This entry adds to "One table for all kinds, with index columns"
(`36-one-table-for-all-kinds-with-index-columns.md`), decision 36, whose layout states "a one-row `meta` table". It
adds one refusal and changes no sentence of that entry.

`open` and `from_connection` answer `Meta` for a store whose `meta` table holds a second row beside the row at id 1.
The meta read of `check` returns the row at id 1 only where the table holds no row with another id, so a table with
a second row takes the answer of a table with no row at id 1. `check` runs ahead of the migration and again under
the migration's write lock, ahead of the raise and behind it, so the raise commits on no such table. The refusal
writes nothing and removes no row: the store directory keeps every entry and byte, and with the second row deleted
the same file opens. A commit reads the row at id 1 with the statement it had, `META`, and counts no rows.

The reason is finding C70 of the first review round of pull request 195. The layout's `CHECK (id = 1)` admits one
row, so a second row needs a writer that turned CHECK constraints off. Both constructors returned a handle on such
a table, and at form level 1 the raise committed beside the second row. "A `meta` row with a cell out of range is
refused" (`36-a-meta-row-with-a-cell-out-of-range-is-refused.md`) refuses a row that breaks the layout's `CHECK`
constraints on its cells; this entry refuses the table that breaks the constraint on its id.

The cases `open_refuses_a_meta_table_with_a_second_row` and `from_connection_refuses_a_meta_table_with_a_second_row`
of `crates/tod-store-sqlite/tests/store_file.rs` plant a second row at id 0 and at id 2, with CHECK constraints off,
in a store at form level 1 and in one at form level 2. The rustdoc and the display text of `OpenError::Meta` keep
their bytes and name no second row; the display text reads "the store file's meta row is missing, names another
layout or holds a cell out of range". The builders' comment check refused the rustdoc sentence that names the second
row in each of three wordings, so this entry holds that reason of `Meta` alone.
