# A join waits for the exclusive lock where its log is absent or made anew
Area: Intake spool

This adds to "A failed directory sync takes away the empty log that open made", whose second paragraph has a
first open hold the exclusive lock through its checked sync, and to "The spool directory's own lock admits a
handle", on the open that takes the shared lock beside live handles. A join under the shared lock could also make
the log: where the last live handle closed between the join's lock and its kept connection's first read, that
close removed the log and the read made a new one, under no exclusive lock. A second opener could then join that
log and keep it on its own passed sync, which is no evidence for the name where the maker's sync had failed and
consumed the writeback error.

On both arms of the join, the check that passed and the check that met another connection's lock, the private
`joined` now reads the log's identity, its device, inode and birth time, before the kept connection opens. Where
no log stands it answers `None`, and the opener releases its lock and tries again, so a cold open with no live
handle runs under the exclusive lock. Otherwise it holds the kept connection's close checkpoint, runs the
connection's first read and reads the identity again; where another log stands, it answers `None` the same way. A
`spool.db` other than the one at the start answers `Failed` at the check with code 0, as a base other than the
checked one does. A log removed and made again in that window with the same device, inode and birth time is taken
as the same log; on a file system that keeps no birth time, the same device and inode suffice.

This narrows the window and leaves a limit. The dropped connection holds its close checkpoint, so the empty log
that its first read made stays at the name from that read until the maker's retry. In that window a second opener
under the shared lock can join that log, pass its own sync and take an append; where the second opener's sync
fails instead, the maker's retry then passes its sync on that same log, though the failed sync covered the log's
name. The framed-log probe of the quiescence check is a second place where a log is made under the shared lock:
where the last live handle's close removes the log after the check read its length, the probe's first read makes a
new log, and `joined`, which reads the log's identity after the probe, keeps that log with no retry. The closure is
a lock of the spool's own that validated handles hold, listed for the defect ticket over the three stores.

The case `a_joiner_whose_live_handle_leaves_before_its_first_read_syncs_under_the_exclusive_lock` drops the last
live handle inside the joiner's `connect` and opens a second handle inside the joiner's failing sync. On the
parent the second handle took an append at B + 2; with the change it answers `Failed` at the lock after the busy
timeout, and the log is gone once the joiner returns. The case
`beside_a_shared_holder_a_failed_check_reads_again_until_the_busy_timeout` holds a bare shared lock, which now
needs a log beside it for its last open, so it makes an empty one. The cases show the order of the calls and the
files' names; they are no evidence of a power loss.
