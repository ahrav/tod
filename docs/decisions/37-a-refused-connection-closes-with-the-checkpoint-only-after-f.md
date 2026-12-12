# A refused connection closes with the checkpoint only after FULL reads back
Area: SQLite record store

This entry replaces the exception of "A refusal closes without the checkpoint from the first check" as "A
refusal for an attachment keeps the close checkpoint off" narrowed it, for `from_connection`. A refused caller
connection took back its close checkpoint setting wherever it had no attachment and the main log read absent
or empty as the refusal returned, also where the refusal came before the adapter read `synchronous=FULL` back
on the main pager. A peer that commits at `FULL` and closes between that read and the refused connection's close
leaves the refused connection last, and its close folded the peer's frames into the main file at the caller's
level (no sync at `OFF`) and removed the log (finding C1 of the record store's delta round). `admit` marks the
point where `FULL` reads back, and a refused connection takes back the caller's setting only past that mark and
beside an absent or empty main log. A refusal before the mark, every check up to and including the `synchronous`
statement among them and a refusal inside a transaction whose `ROLLBACK` left the connection in use, closes with
the checkpoint off. Such a close leaves the empty log and index that the connection's first read opened beside
the file; the next connection that closes last checkpoints the log at its own level and removes both. A refusal
inside a transaction whose `ROLLBACK` left the connection idle runs the checks up to the readback and closes as a
refusal past the mark, as the store file unit's entry "A refusal before `FULL` reads back keeps the close
checkpoint off, and a link at the name is refused" rules it; with the merge of that unit's branch its rule
replaces this entry's first form for that case, which kept the checkpoint off whatever the `ROLLBACK` did. The
attachment check comes before the mark, so the attachment test of the settle step is gone and an attached log
still keeps every frame it holds. `open` and `create` run their own connection, which opens at the engine's compiled
default of `FULL`: in the bundled build `SQLITE_DEFAULT_SYNCHRONOUS` is 2 and `SQLITE_DEFAULT_WAL_SYNCHRONOUS`,
which the engine applies to a pager when it opens the log of a write-ahead-log store, is defined as
`SQLITE_DEFAULT_SYNCHRONOUS`. So their refusals keep the cleanup of a cleanly closed store that
`refuses_malformed` asserts. The unit test `open_file_reads_the_engine_default_synchronous_full_on_a_wal_store`
pins both defaults: on a connection that `open_file` opened on a created write-ahead-log store, with no
statement that sets the level, it reads `synchronous` as 2 first, again after the journal mode reads `wal`, and
again after a read of the `meta` row has loaded the schema and opened the log (finding C18 of the record store's
second delta round). The first read already loads the schema and opens the log: a build with
`LIBSQLITE3_FLAGS=-DSQLITE_DEFAULT_WAL_SYNCHRONOUS=1` fails the test there, and so does a build that lowers
`SQLITE_DEFAULT_SYNCHRONOUS`, from which the WAL default takes its value, unless it sets the WAL default to 2
apart, which leaves a pager with an open log at `FULL`.

The case `a_warm_refusal_before_full_is_verified_keeps_the_empty_log_and_index` of `tests/store_file.rs` refuses
a warm connection at `synchronous=OFF` beside an empty log for the schema repair setting and finds the empty
log and index after the close; it failed before this change. The adopted arm of
`a_refusal_before_full_is_verified_beside_no_log_keeps_an_adopted_connections_empty_log` and the cold and warm
refusals of `from_connection_refuses_schema_repair_mode` find the store file as it was beside the empty log and
index. The unit cases of `admit` read the mark: unset on an active statement, set after a rollback that took
effect.
