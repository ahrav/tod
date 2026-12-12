# The quarantine and its results
Area: Local blob store

Decision 6 of the package 1 specification (a failed writer is quarantined) holds for puts: a handle whose put met an engine error other than a busy
`BEGIN` or an oversized payload, or whose read met the engine's corruption error, is quarantined. Every later
put on it, into any compartment, returns `Unavailable` before any engine or filesystem call, for good, and the
handle keeps the first error as its fault; `get` still answers and returns what other handles and processes
put later; the detail of a quarantined put names the quarantine and the first fault. The quarantine of one
handle stops no other handle and no other process. The adapter rolls back only while the connection is still
inside the transaction and never retries a commit or a sync. This replaces "never reopens a connection": where
a failed put leaves the connection inside its transaction after the engine's guard and one more `ROLLBACK`,
the handle closes that connection, which releases the compartment's write lock where the caller finalized its
statements and the connection owns its native handle, records a fault for the close, so the handle is quarantined whatever the put's own error was (an
oversized row included), and a later `get` on the compartment opens the file again through the checks; that
connection serves reads alone, since the handle puts nothing more. A refusal or a `Failed` step of the lazy
open leaves the handle usable for `put` as for `get`: the open has begun no write. A sync inside the engine's
automatic checkpoint reports no result to the adapter, so its failure quarantines nothing; the log keeps the
committed frames until a checkpoint completes its database sync, except the frames of a pass that ended before
the log's live end, the second limit of "Two durability modes". `fault()` is none until a quarantine; afterwards it gives the failed step, the error's class (busy,
full, I/O, corrupt, other) and the engine's extended code or the operating system's error number, with no path
and no message text. Two results are the blob store's own: an engine error from `COMMIT` is `OutcomeUnknown`,
and a failed sync while building, or of the root before a first put returns, is `Unavailable`; both
quarantine. Three cases the decision leaves open are settled here: the engine's corruption error met by a read
quarantines; a hash mismatch on `get` is `Refused` and quarantines nothing; a filesystem error while building
that is no failed sync returns `Unavailable` and leaves the handle usable.
