# A connection that the rollback leaves in use runs no check
Area: SQLite record store

This entry changes "`create` apart from `open`; the check order; one reason for a damaged file" and "A refused
connection must not checkpoint at an unverified sync level", by the campaign lead's ruling of 2026-12-10 on the
closing round of pull request 45.

`from_connection` tries `ROLLBACK` on a connection inside a transaction or with an active statement, and then
reads the idle state again: autocommit on, no active statement and no transaction. Where it holds, the checks
run as before up to the readback of `synchronous`, and the call returns `InTransaction`. Where it fails, no
further statement runs, the close checkpoint is turned off, and the call returns `InTransaction`. The earlier
entries ran the checks whatever the rollback answered. A caller's authorizer that denies or ignores the
rollback then left a leaked backup's write transaction open, and the schema load of the `synchronous`
statement committed the backup's first page under autocommit, so a refused store held a page of another
database in its log. A test leaks such a backup into a store beside a committed log, denies and then ignores
the rollback, and finds the main file and the log byte for byte as they were. A connection with an active
statement stays busy after the rollback attempt, so its refusal now also runs no check and keeps the close
checkpoint off, where the earlier entries closed it with the engine's checkpoint at `FULL`; the reason is the
same as for every refusal before the readback, the committed frames of another writer at a sync level the
call has not verified.
