# Validate the first handle without changing a refused directory
Area: Intake spool

This replaces the fresh-sidecar cleanup rule and the validation order in "The spool takes six file rules".
The first handle verifies the headers and base before opening the spool for normal use. For an absent or
empty WAL, SQLite reads the main file with `immutable=1`. For a nonempty WAL the bundled `unix-excl` VFS
reads the committed overlay using a heap index. The validation connection has checkpoints on close disabled
when it reads a WAL. Neither path needs to create, rebuild or remove the candidate's sidecars. Files of zero
or one byte are refused before opening SQLite. A filesystem metadata failure retains its OS error code.

`create` and `open` serialize admission with a lock on the parent directory. A shared lock on the spool
directory lasts through SQLite connection teardown. With admissions serialized, an exclusive lock on the
spool directory identifies a first handle; an existing live handle has already checked the candidate.
Appends, reads and acknowledgements take neither admission step. A first open reuses the base checked under
exclusive admission. An additional handle checks the headers and base on its own connection. Both set and
verify `synchronous=FULL` on the operational connection before returning it.
The directory locks are advisory. Spool owners must use these constructors and keep paths stable;
other SQLite clients must close before the first handle opens. Each spool has one physical parent; keep
spools separate rather than nesting one inside another or reaching one through multiple bind mounts. Sibling
spools share the short admission critical section. No other application may take advisory locks on the spool
directory or its parent. Stop old processes before upgrading. Byte preservation covers rejected candidates;
after successful validation, an operational I/O error can leave SQLite's normal sidecars in place.
A killed process releases its locks through the kernel; the next first handle validates again.
