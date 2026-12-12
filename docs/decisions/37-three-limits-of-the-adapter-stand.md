# Three limits of the adapter stand
Area: SQLite record store

By the lead's ruling of 2026-12-10 three findings of the second review stay declined, each as a limit of the
adapter that this entry states.

- A matching put on a row whose stored version is `i64::MAX`, the largest the layout's signed column holds,
  answers `Conflict`, though the port's unsigned range has a successor: the layout's exception to the port's
  successor rule. The stored version is the engine's signed 64-bit integer, and the next version does not fit it.
  The adapter's own puts advance a row to that version, as a matching put on a row at `i64::MAX - 1` does; a wider
  range is a layout step. "One contract transaction is one SQL transaction" states the same rule.
- A VFS that locks the store file for the connection's life is the caller's duty on `from_connection`. The caller
  passes a connection on a VFS that lets other processes share the store's write-ahead log, as the default unix
  VFS does, and `open` opens the file on the default VFS. `from_connection` reads `main.locking_mode`, the pager's
  mode; `rusqlite`'s safe interface names no connection's VFS, so the adapter has no check of it.
- An authorizer of the caller's that drops column assignments is the caller's rule on a connection it hands over.
  Such a hook can make an `UPDATE` report success with a column unchanged, and the adapter's boundary checks read
  the transaction state after `BEGIN`, `COMMIT` and `ROLLBACK` alone. The rustdoc of `from_connection` states that
  the caller hands over a connection with no authorizer of its own, and "A failed writer is quarantined" states
  the limit.
