# A refusal before `FULL` reads back keeps the close checkpoint off, and a link at the name is refused
Area: SQLite record store

This entry changes "A refusal closes without the checkpoint from the first check", "A refused connection must
not checkpoint at an unverified sync level", "`from_connection` judges the file before its first read" and
"`from_connection` takes a connection opened on the file at the path", by the campaign lead's ruling on the
delta round of pull request 45 (its findings C3 and C16).

A refused connection takes back its caller's close checkpoint setting beside a log that reads absent or empty
as the refusal returns only where the refusal comes after `synchronous=FULL` reads back on that connection.
`admit` records that readback, also for `InTransaction` after a rollback that took effect, where the checks
run up to the readback. A refusal before it (a write-protected connection, an attachment, a name that is no
UTF-8, every preflight reason, a moved file, exclusive locking, the repair setting, a failed or vetoed
`synchronous` statement, and `InTransaction` where the rollback left the connection in use) closes without
the checkpoint whatever the log's length, and leaves the empty log and index that the connection's first read
opened, which the next close by a sole connection at `FULL` removes. The entry this one changes took back the
caller's setting beside an empty log on every refusal; a caller's connection at `synchronous=OFF` then ran its
close checkpoint at `OFF`, and frames that a peer commits and leaves between the refusal's read of the log and
the close were folded into the main file with no sync, which "A refused connection must not checkpoint at an
unverified sync level" forbids. `open`'s own connection opens at the engine's default sync level, `FULL`, so
its refusals take back the setting beside an absent or empty log as before, and the acceptance case
`refuses_malformed` keeps every fixture's directory as it was. The unit test
`open_file_reads_the_engine_default_synchronous_full_on_a_wal_store` pins that default: it reopens a store in
write-ahead-log mode through `open_file` and reads `synchronous` as 2 before any statement of the adapter sets it.
A test hands over a warm connection at `OFF`
with the close checkpoint on, refuses it at the attachment check and at the repair setting, and finds the
empty log and index after it closed as the sole connection; the test of a refusal at the `synchronous`
statement finds them beside its adopted connection again, and the cold and warm refusals of a schema cached
in repair mode find them too.

The preflight refuses as `NotRegularFile` an entry at the main file's name that is no regular file, as `open`
refuses one, before the length test. The `unix` VFS follows a symbolic link at the name, so a link to the
connection's own 0-byte file, moved away, passed the length test, which reads the link, and the moved-file
check, which compares the inode behind the link; the engine's first read then found no page and deleted the
log at the name. A test puts such a link beside a committed log and finds the refusal, the log byte for byte
as it was and the moved file still empty. The moved-file check still compares inodes at the moment of the
check, so a replacement after it reaches the engine and the precondition stays the caller's.
