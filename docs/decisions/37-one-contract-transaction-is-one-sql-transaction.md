# One contract transaction is one SQL transaction
Area: SQLite record store

`SqliteStore` implements `RecordStore`, and `commit(transaction)` runs these steps in order. Step 1 takes no
engine lock and runs no engine operation, under the handle's own mutex: a quarantined handle returns
`Unavailable`; then an invalid transaction (over 64
entries, two puts on one key, a check on a key the same transaction puts) or a put whose record `encode` refuses
(a `schema_version` other than `SchemaVersion::INITIAL`, or a body longer than `MAX_BODY_LEN`) returns
`Invalid`; then each put's body and its five index columns are built, and the handle's last clock reading is
converted to the engine's signed 64-bit integer. Step 2 is `BEGIN IMMEDIATE`. Step 3 reads the `meta` row.
Step 4 judges the guards in list order: a check reads the key's version, a fence reads the task's body, decodes
it and compares its `fencing_token`. Step 5 runs the puts in list order: under `Absent` an insert with
`ON CONFLICT (kind, key) DO NOTHING`, under `Version(n)` an update of the row whose key and version match,
which stores `n + 1`. Step 6 raises the clock mark with
`UPDATE meta SET clock_mark = ?1 WHERE id = 1 AND clock_mark < ?1`, which only raises it, so a handle with an
older reading never lowers the mark. Step 7 is `COMMIT`. The puts and the mark stand in the one transaction, and
`commit` answers only after `COMMIT` returns.

Step 3 also compares the rows of `main.sqlite_schema`, cell by cell as the cursor reaches them, with the rows
the handle's checks validated, so a schema change that another connection made after `open`, a trigger for
one or an edit of the stored text, quarantines the handle at its next commit, whatever the header's schema
version holds; a `VACUUM` by a peer, which raises that version and keeps the rows, leaves the handle usable.
It requires the clock mark to be an integer of 0 or more. `BEGIN IMMEDIATE`, `COMMIT` and `ROLLBACK` are each
followed by a read of the autocommit state: a statement that returns no error and leaves the state as it was,
as an authorizer that answers `Ignore` leaves it, is a fault of its phase with class `Other` and code 0, so
no guard or put runs outside the transaction, a `COMMIT` that left the transaction open never returns `Ok`,
and a refusal is returned only once the transaction has ended.

| Step | Event | Result | Handle afterwards |
|---|---|---|---|
| 1 | The handle is quarantined | `Unavailable` | quarantined; no engine statement ran |
| 1 | The transaction is invalid, or `encode` refuses a put | `Invalid` | usable; no lock was taken |
| 1 | The last clock reading does not fit a signed 64-bit value | `Unavailable` | no fault and nothing began; reads still answer, and since `now` never lowers the handle's last reading, every later valid commit on this handle is `Unavailable` too, with `Invalid` still ahead of it; a fresh handle on an in-range clock commits |
| 2 | Busy at `BEGIN IMMEDIATE` after the timeout, with no transaction begun | `Unavailable` | usable; `fault()` is none |
| 2 | Any other engine error at `BEGIN IMMEDIATE`, or a `BEGIN` that left the connection in autocommit | `Unavailable` | quarantined |
| 3 | The `meta` row is missing, its layout or form level differs from the handle's, or the schema's rows differ | `Unavailable` | quarantined |
| 3 | The clock mark is no integer of 0 or more | `Unavailable` | quarantined |
| 4 | A check fails | `Conflict(key)` | usable |
| 4 | A check or a fence reads a stored version that is no integer of 1 or more | `Unavailable` | quarantined |
| 4 | A fence finds no task row or another token | `Fenced(task)` | usable |
| 4 | A fence finds a task body that does not decode, also one above the binary's level | `Unavailable` | quarantined |
| 5 | A put changes no row, or its expected version is 0, or it or the next one does not fit the engine's integer | `Conflict(key)` | usable |
| 5 | A put that changes no row meets a held version that is no integer of 1 or more | `Unavailable` | quarantined |
| 3 to 6 | Any engine error (full, I/O, corruption, constraint, other) | `Unavailable` | quarantined |
| 7 | `COMMIT` returns an error | `Unavailable` | quarantined; whether it applied is unknown to the handle |
| 7 | `COMMIT` returns no error and leaves the transaction open | `Unavailable` | quarantined; the handle rolled it back |
| 7 | `COMMIT` succeeds | applied | usable |
| 4, 5 | The `ROLLBACK` after a refusal fails or leaves the transaction open | `Unavailable` | quarantined; a transaction still open retires the connection |

A refused guard or put rolls the transaction back; a `ROLLBACK` that fails there quarantines the handle with the
phase `rollback`. Where `ROLLBACK` leaves the transaction open, the handle closes its connection in the failing
call, which ends the transaction and frees the write lock at once, and every later read and `now` on the
handle returns `Unavailable` with a detail that names the closed connection. This is the one case where a
quarantined handle stops reading: a connection whose transaction stands sees its own staged writes and holds
the write lock, and the adapter never reopens a connection. Closing frees the lock only for a connection that
owns its SQLite handle and holds no unfinalized statement, which `from_connection` asks of its caller; a
close that fails keeps the connection. When `commit` returns, with any result, the handle's
connection holds no transaction and no active statement, which a unit test checks for each judged result. Where
a panic between `BEGIN` and its end leaves a transaction open, the handle's next read, or its next commit while
it holds no fault, rolls it back and quarantines the handle with the phase `rollback`, which frees the write
lock for other handles; a read refuses with `Unavailable` while the transaction still stands, since it would
see that transaction's own writes. A commit on a quarantined handle, and `fault()`, read the handle's state
alone. A fence reads the task row through the read path's own row check and counts every row that check
refuses as damage, also a task body above
the binary's level, unlike a read: step 3 found the `meta` row's level equal to the binary's in the
same transaction, so such a body disagrees with its own store. A version above `i64::MAX` matches no stored
row, so an expected version that does not fit is a conflict at its turn, as the in-memory adapter answers. The
adapter's versions stop at `i64::MAX`, the largest version the layout's signed column holds: a matching put on a
row at that version answers `Conflict`, though the port's unsigned range has a successor and the in-memory adapter
would store it. That is the layout's exception to the port's successor rule. The adapter's own puts advance a row
to that version, as a matching put on a row at `i64::MAX - 1` does, and a wider range needs a layout step. The guards are read after `BEGIN IMMEDIATE`, under the write lock, so
two handles that each check the key the other puts cannot both apply; the conformance case
`two_handles_at_once` races them for 64 rounds.

The handle keeps the layout number and the form level its checks found, and step 3 requires the `meta` row to
hold both, so a handle open across a layout step or a raise of the form level by another process is
quarantined at its next commit and changes nothing. This replaces the sentence of "The store's clock" that the
mark stays 0 until the unit that adds commits: every applied commit now raises the mark to the committing
handle's last reading, so a second handle or a restarted process reads a time at least that reading.
