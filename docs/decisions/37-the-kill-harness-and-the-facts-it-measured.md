# The kill harness and the facts it measured
Area: SQLite record store

The kill cases run the test binary itself as the child, with its role in `TOD_ACCEPTANCE_ROLE`, which only files
under `tests/` read. A child installs the engine's commit hook and log hook on its own connection before
`from_connection`, and a hook acts only while armed for the one planned commit: it writes its line and blocks
reading its standard input, so the child dies with its parent. The log hook replaces the engine's automatic
checkpoint on that connection, and one commit stays far below its threshold. Measured on the compiled-in SQLite
3.54.1 on the aarch64 host: the commit hook fires once for each committed write transaction, also one that
changed no page, and never for a read transaction or for `from_connection`'s checks; the log hook fires after
the commit record is in the log and before `COMMIT` returns, so a kill there leaves the commit applied; and the
autocommit states of the rollback rule hold as listed there.

`restart_cost_bounded` counts the callbacks of a progress handler of period 1, installed on the case's connection
after it opens and before `from_connection`: about one for each virtual-machine step that connection runs, and
none of the pager's page reads or the engine's log recovery. It takes N history commits of 30 records each (handled events and settled waits of the
current state's source, correlation id and task, with ids minted in rising time order, and one handled event of
each commit on the delivery id of the measured hit, so the hit's matches grow with history) for store A, and store B
starts as a copy of store A's closed file and takes 9 N further commits. The opening, `get`, the four indexed
reads and two misses (a `get` and a delivery read whose keys sort past the whole history) cost the same count of
engine operations on both stores within 64, and one scan of the event kind costs at least 640 operations more on
B. N is a measurement that replaces the specification's figure of 200. On the aarch64 host, in a debug build at
`synchronous=FULL`, one such commit took about 3.6 ms on a small store and about 4.5 ms as the store grew. At
N = 200 the acceptance binary took about 8 seconds against its 5-second bound; at N = 100, by the lead's first
ruling, it took about 5 seconds, 4.95 to 5.86 seconds over six runs, with no margin. By the lead's ruling of
2026-12-10 15:05 UTC, N is 50: store B takes 450 further commits, and the control still fails a restart that
scans the history by a wide margin. At N = 50 the acceptance binary takes about 2.3 seconds for one seed (2.31 to
2.36 seconds over six runs of seed 0, and at most 2.40 seconds a seed over the seed set after its first run, which
also links the test binary). This replaces the N of 100 that this entry named before. The 30 records a
commit, the 5-second bound and the store's sync mode stay as they ship, and the case adds no knob of its own.
