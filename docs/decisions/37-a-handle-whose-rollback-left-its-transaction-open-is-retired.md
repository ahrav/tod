# A handle whose rollback left its transaction open is retired
Area: SQLite record store

By the ruling of the campaign's decision panel of 2026-12-10, three seats of three, this entry amends the
specification's decision 6 for one state. Decision 6 publishes that a quarantined handle still reads; that holds
for every quarantine but one. Where a `ROLLBACK` leaves the handle's transaction open, the adapter closes the
connection in the failing call, and the handle holds no connection in that state and no stand-in for one. Every
later call on that handle (`commit`, `get`, `scan`, the four indexed reads and `now`) returns `Unavailable`
without an engine call, and `fault()` keeps the first error as the fault. The reason: a connection left inside its
transaction holds the write lock against every other handle and process, and its reads see rows that were never
committed, so a handle that kept it would stop the store's writers and answer reads off uncommitted rows. This
also replaces the sentence of "One contract transaction is one SQL transaction" that a close that fails keeps the
connection: the handle drops its connection whatever the close returns. The close fails only for a connection that
holds an unfinalized statement or is the source of an unfinished backup, and the handle holds neither when it
closes; a connection that does not own its SQLite handle closes nothing. `from_connection` asks its caller for a
connection that owns its handle, holds no unfinalized statement and is the source of no unfinished backup. Where a
caller broke one of those duties and the native close fails, the engine's writer lock can stay held until the
process ends. The case
`a_rollback_that_leaves_the_transaction_open_retires_the_connection` reads through each of the calls after the
retirement.
