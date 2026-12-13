# Sync the log's name before the layout commits
Area: Intake spool

This replaces the order of `create`'s steps in "The spool takes six file rules". After the switch to the
write-ahead log `create` reads once, which makes the engine create `spool.db-wal` and `spool.db-shm`; the syncs
of the directory and its parent then cover the log's name, and the layout commits into a log whose name is
already durable on storage that honors a sync, by the passed first sync of the handle on the directory that the
second paragraph names, which `create` opened before the log was made and holds under the exclusive lock. The
last sync of the directory after the commit stays. A sync that fails before the commit leaves a spool that `open`
refuses as `ApplicationId { found: 0 }`. The guarantee covers the log that `create` makes; the engine's unchecked
directory sync for a log it makes again after a clean close stays a rule that waits.

At the first barrier `create` also syncs the handle on the directory that it opened before `spool.db` existed,
after the directory's sync by path and before the parent's, and stops at `Failed` with the directory's step on its
error, before the layout commits. The kernel reports a writeback error to each handle that was open when the
error was recorded, so that handle reports one that the engine's own unchecked sync of the directory, during the
switch to the log, consumed, and a handle opened later by path need not. It reports no error recorded before its
own open. The case `create_syncs_its_kept_directory_handle_before_the_layout_commits` gives `lay` a socket as
that handle, whose sync answers EINVAL while the syncs by path pass; on the parent `create` never synced the
handle and laid the spool, and with the change it stops after the directory's sync by path with no layout, which
`open` refuses as `ApplicationId { found: 0 }`. The case shows the order of the calls and the stop; it is no
evidence of a power loss.
