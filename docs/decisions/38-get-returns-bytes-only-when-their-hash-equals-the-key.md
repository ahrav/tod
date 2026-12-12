# `get` returns bytes only when their hash equals the key
Area: Local blob store

`get(compartment, hash)` reads `SELECT data FROM blob WHERE hash = ?1;`. No file for the compartment, or no row,
is none. Bytes are returned only when the cell is a BLOB whose BLAKE3 hash equals the key; a row whose bytes
do not match, or whose cell holds another type, is `Refused`, the row stays, and the handle stays usable, so a put of the same bytes through the same handle
repairs the row. The hash check runs after the handle's lock is released. An adopted connection whose authorizer
ignores a read of `blob.hash` reads the key as NULL, and one whose authorizer ignores a `SELECT` returns no row,
so under either `get` answers none for a stored payload; `adopt` takes a connection with no authorizer of the
caller's and names this among the caller's duties.
