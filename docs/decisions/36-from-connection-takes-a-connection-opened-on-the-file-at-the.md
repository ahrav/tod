# `from_connection` takes a connection opened on the file at the path
Area: SQLite record store

This entry narrows the precondition that "`from_connection` judges the file before its first read" states, and the
reason of the decline of C6 in "A refused store keeps its files as they were", by the campaign lead's ruling of
2026-12-10 on the third closing round of pull request 45 (its finding C17). Those entries had the caller keep the
store's directory and its entries in place for the call. A connection that the caller opened on a 0-byte file,
whose name another store then took before the call, passes the preflight, which reads the entry at the name,
while the engine holds the 0-byte file; the engine's first read finds no page and deletes the log at the name,
which is the other store's.

The precondition now runs from the connection's open: `from_connection` is for a connection opened on the file
that stands at the path, and from that open to the call's return the caller keeps the store's directory and its
entries as they are. `rusqlite` 0.43 offers the engine's check that a connection's file has moved through its safe
`Connection::file_control`, as `FileControl::HasMoved` on unix. After the preflight and before the next statement,
`from_connection` asks the `unix` VFS, which compares the inode of the connection's descriptor with the inode at
the name, and refuses a mismatch as `Failed` at "check that the store file stands at its name"; a name with no
entry is still refused first, at "read the store file's metadata". The crate adds no dependency and no unsafe code
for it. A test opens a connection on a 0-byte file, puts a store beside a committed log at the name, and finds the
refusal, the store and its log byte for byte as they were, the old file still empty, and the log's commit in the
store after an `open`; without the check the call returns `ApplicationId { found: 0 }`. A replacement between the
check and the first read still reaches the engine, so the precondition stays the caller's.
