# The record store syncs its directory at open and quarantines a handle whose sync failed
Area: SQLite record store

This replaces two parts of `docs/decisions/37-a-failed-writer-is-quarantined.md`: its list of phases, which gains
`directory sync`, and its sentence that a fault of a commit or a read alone sets the quarantine. A failed directory
sync at `open` or `from_connection` sets it too, as below; the first fault stays the one `fault()` names. The rest
of that entry stands. It also replaces the rule of
`docs/decisions/37-the-record-store-s-cases-hold-what-a-planted-defect-would-ch.md` that a fault carries the
engine's extended code, for the one phase `directory sync`: its fault carries class full where the system reports
no space or an exceeded quota, class I/O otherwise, and the system's error number, or 0 where the error carries
none; the other phases keep the engine's code. And it replaces the clause of
`docs/decisions/36-one-host-and-the-compiled-in-engine-alone-on-a-live-store.md` that `create` names the store
directory's parent by its path twice, once to make the directory and once to sync it: `create` now opens the
parent's handle before it makes the directory and syncs that handle, so the sync no longer looks the parent up by
its path.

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
recorded since the handle opened; it covers the log's name
where the call's first read made the log. It is no evidence for a log that stood before the handle opened, an
`open` beside a quarantined handle included, and it says nothing of the directory's own name, which rests on
`create`'s passed parent sync.

Where the handle could not be opened or its sync failed, the call returns the handle quarantined, in place of a
refusal: the handle is admitted in full as a healthy one, its reads and `now` answer, every commit answers
`Unavailable` and runs no statement, and `fault()` names `DirectorySync` with the class and code that `create`
reports for the same error: class full where the system reports no space or an exceeded quota, class I/O
otherwise, and the system's error number, or 0 where the error carries none. A refusal of the store or the
connection is returned as before. Since the handle is admitted with the close checkpoint restored, a clean close as
the last connection of a handle that `open` made, or of one over a connection whose close checkpoint is on and
whose log is not persistent, folds the log into the main file and removes it, and the next `open` makes the log's
name again under a handle of its own. A close whose checkpoint or unlink fails leaves the log in place. A connection that came to `from_connection` with its close checkpoint held, or
with a persistent log, keeps the log at the quarantined handle's drop, and a later `open`'s passed sync is no
evidence for that log's name. The caller then drops every handle on the store, opens it with `open` and drops that
handle as the last connection, which folds the log into the main file and removes it, and opens again once the
log's name is absent; it removes no log by hand, since the log can hold committed frames. The case
`a_quarantined_handle_over_a_connection_that_holds_its_close_checkpoint_keeps_the_log` commits a record into the
kept log, shows that the quarantined drop keeps the log with its frames, that the drop of a handle `open` made folds
it, and that the record then reads. The rustdoc of `from_connection` keeps its earlier paragraph by the lead's
ruling for this ticket, and this file holds the exception.

`from_connection` opens the parent of the connection's path, the directory of the store file, only where a
metadata read of that path, links followed, finds a directory, through the same check that `create` runs on its
parent; for another entry the admission checks answer as before and no handle opens, so a named pipe standing at
that path when the check reads it cannot hold the call. The check and the open are two lookups: an entry replaced
between them reaches the open, which the caller's duty to keep the store's directory in place rules out.

The way out is the caller's: it reads `fault()` after the call, drops every handle on the store, in every process,
and opens again once the log's name is absent; where the name still stands after the last drop, the caller opens
with `open` and drops that handle as above, and resumes writes only once the name is gone. The store keeps no
record of the failure. The wiring of the stores into the binary (#40) is the
first such caller. Two states last: in a directory the process cannot open for reading, and on a file system
that fails every directory sync, every `open` returns a quarantined handle, so a writer loses its commits until
the state ends, where the earlier code committed on a directory entry it never checked.

On a file system whose directory sync checks the kernel's writeback error counter of the directory, as the
local journaling file systems these claims rest on do, a directory handle's sync fails where a writeback error of
the directory was recorded since the handle last checked, its open being the first check, and reports that error once; where several were recorded between two
checks, it reports the latest one's code. It can also report one recorded before its open that no descriptor had
been told of. It never reports one that another descriptor was told of before this handle opened; the engine's own
directory sync is such a descriptor. An error recorded after the handle opened reaches this handle whatever another
descriptor was told. The rustdoc keeps the clause in the ticket's words, "reports each writeback error of the
directory recorded since the handle's open, once", by the lead's ruling for this ticket; this paragraph narrows
it: the counter keeps one error between two checks, and a file system whose sync checks no such counter can
report less.
The ground is the kernel's error sequence counter (https://www.kernel.org/doc/html/latest/core-api/errseq.html).
The claims rest on a local journaling file system that honors file and directory syncs. The entries above the
store's parent are the caller's to make durable. The unit cases pass recording or failing functions to the
private bodies, or a socket as a handle: they check the order of the calls and the answers, and are no evidence
of a power loss.
