# A failed directory sync takes away the empty log that open made
Area: Intake spool

This adds to the sentence of "What the spool defends" on the directory handle's sync. Where that sync fails, a later
sync of the directory can succeed though the entry that the failed one covered never reached storage, so a retried
open that finds the log in place has no evidence that the log's name is durable. `adopt` therefore releases the
close checkpoint when the sync fails and the log holds no bytes: where that close is the last connection's, it
removes the log, and the next open makes its name again under the exclusive lock and syncs the directory under its
own checked sync, on the handle it opened before that open made the log. Where another opener's connection shares
the log at that close, as a joiner's retry can in the window that "A join waits for the exclusive lock where its
log is absent or made anew" names, the log stays and that opener passes its own sync on it, which is no evidence
for the log's name. A log that holds frames keeps its bytes and its held checkpoint, so a refused open changes neither the
file nor its log, and a log that another connection shares stays, since the engine removes a log only at the last
connection's close. The case `a_failed_sync_on_a_first_open_takes_the_log_it_made_away` failed on the parent, where
the empty log stood after the refusal. It checks the order of the calls and the files' names and bytes; it is no
evidence of a power loss. `adopt` finds the log by the native path of `spool.db` that `open` and `create` pass it,
since the engine's text name of the file is none where a component of the path is no UTF-8; the case's row beneath a
directory whose name holds the byte 0xff failed while the log was found through the engine's name.

A first open keeps the directory's lock exclusive from its check through the kept connection's first read, which
makes the log, and through the checked sync, and `adopt` turns the lock shared only once that sync has passed;
`create` turns it shared at the same point. On a failed sync the connection closes before the directory handle
drops and releases the lock. An opener that meets the lock retries until the busy timeout, and after the release
it finds no log from the refused open: it cannot join the log of a first open whose sync failed, keep it, and
take an append into it. The case `a_second_opener_gets_no_handle_on_the_log_of_a_first_open_whose_sync_fails`
opens a second handle from inside the first open's failing sync; on the parent that handle took an append at
B + 2 into that log, and with the change it answers `Failed` at the lock after the busy timeout and the log is
gone once the first open returns. A join beside a live handle syncs its own handle under the shared lock as
before, and a refused join still releases the close checkpoint for a log that one sample finds empty, so a peer
that commits and closes between that sample and the refused connection's close has its frames folded into the
file by that close, which then removes the log.
