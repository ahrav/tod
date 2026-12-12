# What the spool defends
Area: Intake spool

This states once what the entries above add up to. At admission `open` refuses a directory or `spool.db` that is
missing, no directory or no regular file, or carries a group or other mode bit; a file of zero or one byte; a
rollback journal; a log that is no regular file; an application id or a layout number other than the spool's; a
base that is no positive multiple of 2^20; a main file past 0xFFFF_FFFE pages, a log past `u32::MAX - 4096` frames
of 536 bytes whose header the engine refuses or names a page size other than the main file's, a longer log past
`u32::MAX - 4096` frames of the main file's pages and their 24-byte headers, or a log whose last commit names more
than 0xFFFF_FFFE pages; any engine error of the check's read, such as a page the engine finds corrupt; a kept
connection whose file fails these entry and size checks before its first read, or whose base differs from the
checked one; and a `synchronous` setting that does not read back as FULL. `open`
opens a handle on the spool directory before its first engine connection and syncs that handle,
with the close checkpoint held, after the kept connection's first read, which makes the log again after a clean
close while the engine discards the result of its own directory sync; a failed open or sync of the handle answers
`Failed` at its step with no handle left open, which replaces the last sentence of "Sync the log's name before the
layout commits". The removal of the empty log behind a failed directory sync is best effort, which qualifies "A
failed directory sync takes away the empty log that open made": the engine's removal of the log at the last
connection's close is unchecked, and a later successful `open` proves neither that the earlier log was removed
nor that its directory entry was durable. In every call (`last`, `acked`, `read`, `ack`, `append`) it answers as
damage, with `Unavailable`, the
handle closed and nothing written: a source row outside `B <= acked <= last` and `B < last <= min(B + 2^20, 2^63 -
1)` or with a counter that is no integer; a delivery of the source at or below `acked`, past `last` or with no
position, or of a source with no row; and in `read`, a missing or repeated position inside the window, a stored
text or id that the core's constructors refuse, and a row past the size bounds. It detects no change that leaves
no contradiction in the file: a counter moved with no delivery beside it, a lost row whose deliveries were all
pruned, or payload bytes changed within their bounds. A writer that is no spool handle keeps these duties: it
closes before the first handle opens and stays off the file while a handle lives, since `open` takes an engine
connection beside live handles for theirs; it writes no row outside the rules above and changes no counter,
delivery, id, layout number, base or schema object, triggers and foreign keys included; it keeps the directory and
its entries in place, owner-only, unaliased by links or mounts, and free of other advisory locks; it replaces,
truncates or removes no file, log or index by name; and it restores the spool only with the other two stores, as
one unit. A spool writer that keeps these duties cannot carry the log past the frame bound of `open` between that
check and the engine's recovery: `append` and the advancing `ack` refuse with `LOG_FULL`, under the write lock and
before their first write, a write after which the log with the file's page count and 8,192 frames more would pass
`u32::MAX - 4096` frames. The margin covers the pages one write changes, its commit frame and its sector padding,
as "The spool's writes keep the log within the frame bound" derives it.
