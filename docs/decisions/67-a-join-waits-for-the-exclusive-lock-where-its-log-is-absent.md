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
no log stands it answers `None`, and the opener releases its lock and tries again, so the cold open runs under the
exclusive lock. Otherwise it holds the kept connection's close checkpoint, runs the connection's first read and
reads the identity again; where another log stands, it answers `None` the same way, and the dropped connection
leaves the empty log it made for the exclusive opener's checked sync. A `spool.db` other than the one at the start
answers `Failed` at the check with code 0, as a base other than the checked one does. A log removed and made again
in that window with the same device, inode and birth time is taken as the same log; on a file system that keeps no
birth time, the same device and inode suffice.

The case `a_joiner_whose_live_handle_leaves_before_its_first_read_syncs_under_the_exclusive_lock` drops the last
live handle inside the joiner's `connect` and opens a second handle inside the joiner's failing sync. On the
parent the second handle took an append at B + 2; with the change it answers `Failed` at the lock after the busy
timeout, and the log is gone once the joiner returns. The case
`beside_a_shared_holder_a_failed_check_reads_again_until_the_busy_timeout` holds a bare shared lock, which now
needs a log beside it for its last open, so it makes an empty one. The cases show the order of the calls and the
files' names; they are no evidence of a power loss.
