# The kept connection's guards, the frame bound and the committed page count
Area: Intake spool

This replaces the frame-count and log-header sentences of "Both size guards run before the check's first read,
whatever the log holds", and extends "The kept connection checks the file again" and "A delivery outside its
source's `(acked, last]` is damage in every call". Before the kept connection's first read, `open` reads
`spool.db`, its rollback journal and its log by name again and runs both size guards on that connection, after
a passed check and on a busy join alike, since that first read of an empty or page-wrapped file deletes its log
and the held checkpoint covers only the close. These guards resolve names as the check's do, so they bind the
lengths and not the file, under the one-user rule. A log name that holds no regular file is refused with
`Failed` at its own step and code 0, at once under either lock and before anything opens it. The frame guard
counts whole frames at the engine's smallest frame, a 512-byte page and its 24-byte header, whatever page size
the log header names, and refuses more than `u32::MAX - 4096`: the pinned engine finds a frame's hash page as
`(frame + 33) / 4096` in 32 bits, so a log of 2^32 - 33 frames or more recovers only its first 4,062 frames.
The guard reads no byte of the log, so no error of a read reaches the check's step, where code 5 reads as busy;
a log of 4,096-byte pages is refused past about 2.3 TB. `check` reads `PRAGMA max_page_count` after the base in
its read transaction: the pager raises that limit to the page count that the log's last commit names, and a
count past 0xFFFF_FFFE is refused with `Failed` at the check and code 0 before a checkpoint can extend the main
file to it. `range`'s statement also seeks the index for a delivery of the source with no position, which is
damage in every call; a position stored as a real number is refused when `read`'s window reaches it. `read`
bounds its query by the window's last position and reads one row past its count, so a repeated position
anywhere in the window is damage.
