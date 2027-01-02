# The rollback rule
Area: SQLite record store

After an engine error inside the transaction the adapter reads the connection's autocommit state, issues
`ROLLBACK` only while a transaction is open, and keeps the first error as the fault. Measured on the compiled-in
SQLite 3.54.1, as the specification measured on 3.40.0: a commit that the commit hook refuses (extended code
531) and a store filled under `max_page_count` (code 13) leave the connection already out of its transaction,
and a `ROLLBACK` then fails with code 1; a statement on a zeroed page (code 11) leaves the transaction open with
the write lock held, and `ROLLBACK` then succeeds. Reading the state follows the engine either way, and the case
`quarantines_failed_writer` shows the rollback: after the zeroed-page fault a second handle commits within its
busy timeout.
