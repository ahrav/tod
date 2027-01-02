# A failed writer is quarantined
Area: SQLite record store

A handle whose commit met an engine error other than a busy `BEGIN`, whose transaction-control statement left
the transaction state unchanged, or whose read met damage, is quarantined:
every later commit returns `Unavailable` without an engine statement, for good, and the crate exports nothing that
sets or clears a quarantine, so a fault alone sets it. `get`, `scan`, the four reads and `now` still answer, and
they return what other handles commit later, except on a handle that retired its connection after a `ROLLBACK`
that left the transaction open; the quarantine of one handle stops no other handle and no other
process. The adapter never retries a commit or a sync and never reopens its connection. `fault()` is none until
the quarantine and then holds a `Fault`: the phase (`begin`, `meta row`, `guard`, `put`, `clock mark`, `commit`,
`rollback` or `read`), the error's class (busy, full, I/O, corrupt, other) and the engine's extended code, which
is 0 where the fault carries no engine code: class corrupt for damaged stored bytes, class other for a moved
`meta` row or schema, a transaction-control statement that changed no state, a transaction left open, or an
error the wrapper raised. It holds no
path and no message text. A `Conflict`, a `Fenced`, an `Invalid` and a busy start quarantine nothing. Who reads
`fault()` in a worker loop, a durable quarantine mark and a second read connection are later work.

`from_connection` refuses a connection whose main database is in exclusive locking mode, which would hold the
store's lock against every other handle, and turns `count_changes` off, since a data statement that returns a
count row fails the adapter's writes. An authorizer the caller installed that answers `Ignore` or `Deny` for
the store's data statements or columns is outside the adapter's contract: such a hook can drop a write that
the engine then reports as done, and the boundary checks above cover only `BEGIN`, `COMMIT` and `ROLLBACK`.

One limit stands: after a failed sync inside `COMMIT` no live handle sees the transaction, but a later recovery
of the file may apply it. The record store reports that as `Unavailable`, which leaves the outcome open, as the
port's contract allows.
