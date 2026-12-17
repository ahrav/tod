# The engine's restart of the log leaves a window
Area: Workspace

This entry states a limit of all three stores, the record store, the blob store and the intake spool. When the
bundled engine (SQLite 3.54.1) restarts the log, it publishes the index's header and then clears the copied count
(`walRestartHdr`, `sqlite3.c` 69114 and 69115). A process killed between those two stores, beside a live peer in
another process that keeps the index in use, leaves a stale count. The loss needs commits made behind the kill:
frames that the peer or a later writer commits at numbers at or below the stale count are frames that readers
take as copied, so a reader takes those pages from the file before any checkpoint, a later checkpoint copies
none of them, and a truncating one then drops them.

The default branch reaches the two lines at every restart of the log by a writer, in all three stores, and so do
the spool's truncating checkpoint and the truncating passes of the record store and the blob store (`sqlite3.c`
69337). With no live peer the next connection that attaches the shared index for writing truncates it and
recovers a count of 0.

Measured by the harness at commit `4175f9f1` of the branch `tod/tod-1/outside/explore-store-sync-faults/bet-3`,
with the engine patched to die between the two stores, a live peer process, and 3 runs a store: the record store
lacked 540 of the peer's 1,111 acknowledged puts, the spool's file was malformed, and the blob store's peer could
not read its own puts, which a new process found. With no live peer, 1 run each, none lost.

The first deployment stands under the condition that each store has one process, which the service keeps, by a
ticket under the service's specification. The intake spool has a producer in another process by design, the
second holder that `295-the-first-open-writes-the-log-again-before-it-copies-a-frame.md` names, so for the
spool the window stands in the first deployment. No ticket changes the engine.
