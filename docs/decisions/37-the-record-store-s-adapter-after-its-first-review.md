# The record store's adapter after its first review
Area: SQLite record store

This entry replaces three sentences of the store file's entries, each for the reason given.

In "`rusqlite` with the engine compiled in; five crates", the role of `crates/tod-store-sqlite`, "the SQLite
record store: the store file today, the record store port in a later unit", becomes "the SQLite record store:
the store file and the record store port over it", since this unit adds the port; the crate's manifest
description says the same.

In "`create` apart from `open`; the check order; one reason for a damaged file", the sentence "beside a reader
that holds the log back, an open reads a log that grows with the commits since that reader began, which the
commit unit's checkpoint rule bounds" promised a rule that this unit does not add. The commit path sets no
checkpoint and `from_connection` keeps the caller's hooks, so beside a reader that holds the log back, or on a
connection whose hook replaces the automatic checkpoint, the log, and the work of the first open after a killed
writer, grow with the commits since; no rule of this crate bounds them. `restart_cost_bounded` measures stores
closed cleanly, with no log, and its progress-handler count does not see the engine's recovery of a log inside
the pager. A bound on the retained log is later work.

In the same entry, "a foreign catalog of any size costs no memory before the application id check" holds for
the adapter's own copies: the first check steps the schema table and keeps no row. The engine itself parses the
schema table when it first prepares a statement, within the connection's limits, which `from_connection` keeps
as the caller set them.
