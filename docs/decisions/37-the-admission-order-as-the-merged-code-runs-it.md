# The admission order as the merged code runs it
Area: SQLite record store

This entry replaces the order that the second paragraph of "`create` apart from `open`; the check order; one
reason for a damaged file" gives for `from_connection`, now that the record store's branch holds the store file
unit's admission. The reason for writing the order out whole is that a reader who follows a shorter list can move
a check across `synchronous`, and a refusal before that statement must leave the file unread.

`from_connection` runs in this order. It turns the connection's close checkpoint off. It refuses a connection
inside a transaction or with an active statement (after a `ROLLBACK`; where the rollback leaves the connection
idle, the refusal comes after the checks up to `synchronous`, and where it leaves the connection in use, no
further statement runs), then a read-only connection, an attachment, a main file whose name is no UTF-8, a main
file of 0 or 1 bytes, a rollback journal beside the main file, a connection whose file no longer stands at its
name, exclusive main locking and the schema repair setting. It drops the cached schema with
`writable_schema = RESET` and sets and reads back `synchronous=FULL`, the first statement that reads the file.
It refuses a `query_only` connection, sets and reads back `read_uncommitted=OFF` and `count_changes=OFF`, and
refuses a `temp` object. In one read transaction it reads the schema table, checks the main file's length
against its page size and page count, and reads the application id, the layout number, the journal mode, the
schema rows and the `meta` row, ending with the form level. It then refuses a store that the engine marks
read-only and runs any pending layout steps. The rustdoc of `from_connection` gives the same order.

The schema comparison, `layout::holds`, orders the catalog with a `LIMIT` of one row past the layout's count, so
"reading at most one row more than that build holds" in the same entry holds: the bound covers the rows the
engine's sort keeps, and the engine still scans every catalog row into that sort. The case
`the_schema_check_sees_one_object_past_the_layout` adds a view, which sorts after every object of the layout,
and shows that the check reads that one row.
