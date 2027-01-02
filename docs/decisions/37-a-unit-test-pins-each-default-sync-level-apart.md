# A unit test pins each default sync level apart
Area: SQLite record store

This entry replaces, in "A refused connection closes with the checkpoint only after FULL reads back", the
sentence that the unit test `open_file_reads_the_engine_default_synchronous_full_on_a_wal_store` pins both
defaults, and in "A refusal before `FULL` reads back keeps the close checkpoint off, and a link at the name is
refused", the sentence that it pins the default `open`'s own connection opens at. That test reads the level of a pager that has opened its log, so it pins the write-ahead-log default
alone: a build with `-DSQLITE_DEFAULT_SYNCHRONOUS=0 -DSQLITE_DEFAULT_WAL_SYNCHRONOUS=2` passes it (finding C2 of
the record store's third delta round). The unit test
`the_engine_compiles_full_as_the_ordinary_and_the_write_ahead_log_default` pins the two apart: it requires
`DEFAULT_SYNCHRONOUS=2` and `DEFAULT_WAL_SYNCHRONOUS=2` among the engine's compile options, and it reads
`synchronous` as 2 on a rollback-journal file that `open_file` opened, with no statement that sets the level,
after a read that loads the schema. On the build above it fails at the compile options, and with that check
taken out it fails at the rollback-journal read, which returns 0. It also requires `NO_SYNC` absent from the
compile options, so an engine built with `-DSQLITE_NO_SYNC`, which keeps both defaults at 2 and performs no
sync, fails it there; it shows that the engine of the build the tests run under performs its syncs, and whether
the filesystem and the disk honor a sync stays outside it (finding C6 of the record store's third delta step's
second round). The write-ahead-log test stands as the
behavioral read of the level a store's pager closes at. The tests read the linked engine's defaults; a
connection that a caller opens and sets stays under the `FULL` readback of `from_connection`.
