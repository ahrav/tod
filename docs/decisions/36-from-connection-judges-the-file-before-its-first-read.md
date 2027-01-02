# `from_connection` judges the file before its first read
Area: SQLite record store

This entry adds to "`create` apart from `open`; the check order; one reason for a damaged file", "A refused
connection must not checkpoint at an unverified sync level" and "A `meta` row with a cell out of range is
refused". The engine acts on the file at a connection's first read: it replays a rollback journal, deletes a
log beside a main file of no page, and loads a schema with its errors suppressed where the repair setting
(`writable_schema`) is on. `from_connection` therefore judges, before the `synchronous` statement, the
statements that read nothing of the file: the main file's name, read through `Connection::path`, which reads
a name that is no UTF-8 as no name, so such a connection is refused as `Failed` at "read the store file's
name" and its caller passes the path to `open`, which keeps the path's bytes; a main file of 0 or 1 bytes,
refused as an absent application id as `open` refuses it, read with `lstat` alone; the rollback journal; the
locking mode; and the repair setting, refused as `Failed` at "check the schema repair setting". The checks
read the connection as it stands at adoption: a recovery or a schema load that the caller ran before it
stands.

`query_only` is judged after `synchronous=FULL` reads back, so a connection that already read the store and
is refused for it closes with the engine's checkpoint at `FULL` and leaves a store closed cleanly as it was,
unless the caller set it to skip the close checkpoint or to keep its log.
A refusal before that readback keeps the option that stops the checkpoint at close, so a refused connection
whose sync level is unknown folds no other writer's frames into the file. Such a refusal of a connection
that read the file, and a refusal at the `synchronous` statement itself (a damaged file, a busy lock, a
vetoed setting), leave the engine's empty log and index beside the file, which the next close by a sole
connection at `FULL` removes. This departs from issue 36's line under Context that the option is not used;
the reason is the committed frames of another writer.

After the schema read, and where the log beside the main file is absent or empty, the main file holds every
page of the store: a file shorter than its page count times its page size lost its tail (the engine counts a
part page at the end of a file as a page) and is refused as `Damaged` with the corrupt code. Beside a non-empty log the check stands
aside, since under this increment's fault model, a killed process, the log holds the pages past the main file's
end and recovery stays open. The check reads the length with
`lstat` and runs in the read transaction and under the write lock before the pending steps run. After the
read transaction, a store that the engine marks read-only (the header's write version above 2) is refused as
`Failed` at "check that the store file writes", on both constructors.

The caller of `from_connection` opens the connection on SQLite's default `unix` VFS, on a private cache,
without `readonly_shm` and with writable engine files. These stand as the caller's to keep: the locking
check reads the pager's mode, which a VFS that locks the file itself
(`unix-excl`) leaves normal, and the read-only checks read the main file's access, which a read-only log
index leaves writable. The journal-mode check judges the mode the engine opened the file in: a rollback-mode
file beside a non-empty log opens in write-ahead-log mode, and the next open after a close removed the log
refuses it as `JournalMode`. A test pins that answer.
