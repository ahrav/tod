# The spool directory's own lock admits a handle
Area: Intake spool

This replaces the admission paragraph of "Validate the first handle without changing a refused directory"
and its sentence on the `unix-excl` VFS. `create` and `open` take no lock on the parent. `create` holds the new
spool directory's advisory lock exclusively from before `spool.db` exists to the last directory sync, then
turns it shared; an opener cannot reach the lock before the file holds a header, which `create` writes under
that lock. `open` takes the exclusive lock where no handle is live and the shared lock beside live handles, and
retries every 10 ms until the busy timeout while another opener or a creator holds it exclusively. Under
either lock it checks the file without changing it, as below. Where that check meets an engine connection on
the file under the shared lock, the connection is a live handle's, and `open` checks on its own operational
connection, which shares the live handles' index; under the exclusive lock the connection is another
client's, and `open` retries. A lock that every live handle holds with an engine connection open is the
evidence that a live handle checked the file, so a joining opener never trusts the lock alone. One race stays:
where three or more openers meet a refused file with no live handle, one opener's check under the shared lock
can meet another opener's check and take it for a live handle, and its operational connection can then create
or rebuild the file's index before its own check refuses the file. The engine's lock states that would tell
the two apart stand outside the crate's reach, and no delivery of a refused file is touched. A join by the host's
table of file locks, `/proc/locks`, was built and taken out: it reads another file system's inode of the same
number as a live handle, and it hides the locks of a process in another pid namespace, so two such processes could
not both open a healthy spool. The closure that needs no host table is a lock of the spool's own that validated
handles hold, a change of the spool's layout, listed for the store audit. A lock turned from exclusive to shared
while no connection of the opener is open needs no atomic conversion. The first handle's check of a log with
frames runs on the default VFS with `locking_mode=EXCLUSIVE` set before its first read and a busy timeout of
zero: the pager takes the file's exclusive lock through the process's own lock records and rebuilds the log's
index in heap memory, so the check creates, rebuilds and removes no sidecar, and an idle connection of the same
process keeps the file-backed index for the handles after it. Another client that holds the file answers the
engine's busy code, and `open` retries until the busy timeout and then answers `Failed` at the check with
code 5, changing nothing. Before that first read the check reads the page size that the engine took from the
header and refuses, by the general reason, a file whose page count passes the engine's 32-bit range, since the
engine would read such a file as empty and delete its log. A parent that is a FIFO, unreadable or locked by
another process no longer touches a spool's admission.
