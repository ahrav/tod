# The record store syncs its directory at open and quarantines a handle whose sync failed
Area: SQLite record store

This replaces two parts of `docs/decisions/37-a-failed-writer-is-quarantined.md`: its list of phases, which gains
`directory sync`, and its sentence that a fault of a commit or a read alone sets the quarantine. A failed directory
sync at `open` or `from_connection` sets it too, as below. The rest of that entry stands.

Every directory sync of the store runs on a handle opened before the call made an entry in that directory. In
`create` the parent's handle opens before the store directory is made, where the parent's path, links followed,
names a directory, and the directory's handle opens once its mode is set and before `store.db` is created. Both
syncs stand behind the layout commit, the directory's first, and a failed one returns `Failed` with that sync's
step. A handle that cannot be opened is answered at its sync's step with the open's class and code. Since the
layout has committed, a `create` that failed at a directory sync leaves a store that a later `open` admits. The
caller removes what such a call left only where that call made it and has had exclusive access since, and
creates again.

`open` opens the store directory's handle behind its checks by name and mode and before its first read of the
file, and `from_connection` opens the handle of the parent of the connection's path, as the engine names it,
before its first read. Each syncs that handle once, after its checks and every pending layout step have passed,
behind the restore of the close checkpoint. A passed sync shows that no writeback error of the directory was
recorded since the handle opened, beyond one that another descriptor was told of first; it covers the log's name
where the call's first read made the log. It is no evidence for a log that stood before the handle opened, an
`open` beside a quarantined handle included, and it says nothing of the directory's own name, which rests on
`create`'s passed parent sync.

Where the handle could not be opened or its sync failed, the call returns the handle quarantined, in place of a
refusal: the handle is admitted in full as a healthy one, its reads and `now` answer, every commit answers
`Unavailable` and runs no statement, and `fault()` names `DirectorySync` with the class and code that `create`
reports for the same error: class full where the system reports no space or an exceeded quota, class I/O
otherwise, and the system's error number, or 0 where the error carries none. A refusal of the store or the
connection is returned as before. Since the handle is admitted with the close checkpoint restored, its drop as
the last connection folds the log into the main file and removes it, and the next `open` makes the log's name
again under a handle of its own.

The way out is the caller's: it reads `fault()` after the call, drops every handle on the store, in every process,
and opens again; the store keeps no record of the failure. The wiring of the stores into the binary (#40) is the
first such caller. Two states last: in a directory the process cannot open for reading, and on a file system
that fails every directory sync, every `open` returns a quarantined handle, so a writer loses its commits until
the state ends, where the earlier code committed on a directory entry it never checked.

A directory handle's sync reports each writeback error of the directory recorded since the handle's open, once.
It can also report one recorded before its open that no descriptor had been told of. It never reports one that
another descriptor was told of before this handle opened. The engine's own directory sync is such a descriptor.
The ground is the kernel's error sequence counter (https://www.kernel.org/doc/html/latest/core-api/errseq.html).
The claims rest on a local journaling file system that honors file and directory syncs. The entries above the
store's parent are the caller's to make durable. The unit cases pass recording or failing functions to the
private bodies, or a socket as a handle: they check the order of the calls and the answers, and are no evidence
of a power loss.
