# The fourth persistent-store test drops the peer's read before the stop
Area: SQLite record store

This entry narrows one sentence of "The record store's contract after the delta round": "it drops the writer's
reply, lets a peer read the batch, stops the store abruptly and reopens it from its persistent state alone to
find the whole batch at its versions." The test this adapter runs is the kill of `step_commits_with_resume_state`
at the second site of a commit, after the commit record and before `COMMIT` returns: the writer's reply is lost,
the process stops abruptly, and the parent reopens the store from its files alone and finds the whole batch at
its versions. It holds no peer's read before the stop. On this engine a peer reads a commit from the log file,
and a process kill keeps the operating system's page cache, so a read before the stop can turn no defect red:
whatever the peer read, the reopened store reads the same pages. Whether `synchronous` holds at `FULL` is read
back by the store file unit's test, and power loss is the deploy increment's to test. The race of two handles
and the overlap of a scan with a commit of many rows stand in `two_handles_at_once`, and the reopen after an
abrupt stop is the kill at each of the three sites.
