# The suites' readings of `now` on this adapter
Area: SQLite record store

The first suite function's rule on `now` compares readings of its two handles with no commit between them. On
this adapter that rule holds where both handles share one host clock function, since each handle keeps its own
last reading; the conformance case gives both handles one stepped clock. The second function's rule, a reading
on the second handle after a commit through the first is not earlier than the first handle's reading before
that commit, carries the adapter's own promise: the commit raised the mark to that reading, and the case runs
it with a second handle whose host clock is fixed below the first's, so the rule passes through the stored
mark alone. The stopped handle of the second function is a handle quarantined by a commit that the engine's
commit hook refused, reached through `from_connection`. The case runs both functions on a fresh store with a
second handle on the same file, then again after every handle is dropped and the store opened again, each call
with a run number of its own.
