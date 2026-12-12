# A refused connection must not checkpoint at an unverified sync level
Area: SQLite record store

This changes the close policy in "What a refusal leaves unchanged" for caller-supplied connections.
The last connection can checkpoint another worker's durable WAL frames even if it never wrote a record.
If adoption fails before the adapter verifies `synchronous=FULL`, it preserves the WAL rather than let an
unsynced checkpoint replace it. That refusal can leave an empty WAL and shared-memory index. A later
connection at `FULL` can recover the committed state and clean up both files. A refusal after the readback
(`query_only`, and every reason of the checks) closes with the engine's checkpoint at `FULL` on the private
cache the caller supplies, except where the caller set the connection to skip the close checkpoint or to keep
its log: such a connection keeps its log and index beside the file after a refusal, as after a successful
adoption, which preserves both settings. None of these guarantees covers a recovery
that the caller already triggered before passing in the connection.
