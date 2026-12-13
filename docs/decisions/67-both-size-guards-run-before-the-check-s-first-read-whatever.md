# Both size guards run before the check's first read, whatever the log holds
Area: Intake spool

This replaces the page-count sentence of "The spool directory's own lock admits a handle". The check refuses,
by the general reason and before the first read on its connection, a main file whose page count by `PRAGMA
page_size` passes 0xFFFF_FFFE, and a log whose count of whole frames, `(length - 32) / (page size + 24)` by
the log header's page size, passes `u32::MAX`. Both guards run in both branches, the locked one for a log with
frames and the `immutable=1` one for an absent or empty log, so a file that one append and a kill would later
refuse is refused at admission. The engine numbers pages and frames in 32 bits: past the bound it reads such a
file as empty and deletes its log, or reads such a log as holding none of its committed frames. The engine
reports neither count without a read, and in the locked branch that read is what deletes the log, so both
guards stay bounds computed from the lengths and the headers, with the engine's own arithmetic. A log header
whose page size the engine refuses makes the engine ignore the log; the guard counts its frames at 512 bytes.
