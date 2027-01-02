# Layout steps under `user_version`
Area: SQLite record store

The layout moves by ordered SQL steps in Rust source; the layout number is the count of steps a store has
run, and `user_version` and `meta.layout` both hold it. `create` runs every step in its one transaction.
`open` runs the pending steps in one transaction that also sets `user_version` and the `meta` row, so a step
that fails leaves the schema, `user_version` and the `meta` row as they were. A binary refuses a store whose
layout is above its own. A landed step's text is never edited, since the schema check compares the
statement text each store holds with a scratch build of the steps it ran, and a step only adds a table, a
column or an index; a later projection arrives as an added column, a partial index and a bounded backfill
outside `open`.
The runner takes its step list as a parameter, so a unit test passes a second step of its own and the crate
gains no public item for it. A store with pending steps is checked twice: once in the read transaction, then
again inside the `BEGIN IMMEDIATE` transaction under the write lock, and only the steps still pending there
run. After the steps the checks run once more inside that transaction, and the transaction commits only where
they find the full layout, so a step or a marker write that took no effect rolls back; a `BEGIN` or `COMMIT`
that leaves the connection's autocommit state unchanged fails its step. Where two processes open one older
store at once, the second to take the write lock finds the store
moved and opens it, or refuses it as newer where the first binary knows more steps, so a shorter step list
never lowers `user_version` or `meta.layout`. A step that changes `record` is work that grows with the table
(`ALTER TABLE ... ADD COLUMN` on a `STRICT` table checks every row, and `CREATE INDEX` reads every row), and
it runs once per store inside `open`'s write transaction; layout 1 has no pending step, and the first step
that changes `record` states its measured cost against the busy timeout. Where `COMMIT` reports an error
after the moved layout became durable (a caller's log hook can do that), the constructor returns `Failed`
for a store that moved, and the next `open` reads its layout.
