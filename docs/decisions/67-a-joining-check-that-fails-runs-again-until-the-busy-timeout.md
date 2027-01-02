# A joining check that fails runs again until the busy timeout
Area: Intake spool

This extends "The spool directory's own lock admits a handle". Under the shared lock the check of an absent or
empty log reads the main file with `immutable=1`, which takes no engine lock and fixes the page count when it
opens; a live handle's append and close checkpoint during that read can make the engine answer a healthy file
as corrupt. `open` therefore treats a `Failed` at the check under the shared lock as it treats a busy one under
the exclusive lock: it releases the directory lock and checks again every 10 ms until the busy timeout, then
answers the last failure. A busy check under the shared lock still adopts, and a named refusal
(`ApplicationId`, `Layout`) still answers at once, since a checkpoint rewrites neither header field of a
healthy file. A normal read transaction for a joiner would trust the shared lock alone, which a holder with no
engine connection can fake, and its connection would make or rebuild the index of a refused file; the retry
keeps every check free of changes. A file that stays damaged beside a shared holder is answered after the busy
timeout in place of at once.
