# A compartment's file is checked as the record store's file is
Area: Local blob store

`adopt(compartment, connection)` is the public seam that runs the checks on a connection the caller opened and
installs it as the compartment's connection; the lazy open is an engine open without the create flag, with a
busy timeout of 5 seconds, followed by the same checks. The checks follow decision 3 of the package 1 specification (see "`create` apart from `open`; the check order;
one reason for a damaged file"), in its order, with a `meta` row that names this compartment as the last: before the engine opens the file, by the lazy
open, engine files beside no file (`Unsupported`, for `put` and `get` alike, after a second look at the file's
name so a builder that published it meanwhile is found), a path or an engine file beside it (the log, its
shared-memory index, a rollback journal) that holds no regular file (`NotRegularFile`), a group or other mode
bit on any of them (`ModeBits`), a file of 0 or 1 bytes (`ApplicationId { found: 0 }`), a file longer than
2^41 - 512 bytes (`Length`, below), a rollback journal, a
file or engine file without its owner's write bit, and a log or index with a second hard link (each
`Unsupported`), as the record store's `open` checks its engine files; the compartment's file may have a second
link, which a builder killed between steps 5 and 6 leaves. Then a file the engine reads as damaged or as no database (`Damaged`), a foreign or absent application
id, no layout (`user_version` 0 or negative), a layout above 1, a journal mode other than the write-ahead log,
a schema that differs from the layout's, and a `meta` row that is missing or names another compartment
(`Meta`), so a file copied under another compartment's name is refused. The first check reads the schema table
in `(type, name)` order, which reads every row, so damage anywhere in it is `Damaged` before any other reason;
it keeps at most one row more than a scratch build of the layout holds, and a cell longer than 1,024 bytes
counts as a mismatch with no copy of its text; the bound limits the adapter's copy, and the engine itself loads
the whole catalog at the first statement that needs the schema. The `meta` check requires exactly one row. The checks run in one read transaction, which must start, and
write nothing. `adopt` first turns off the connection's checkpoint on close through the engine's connection
configuration, which no authorizer can block, and restores the caller's setting only once every check passed,
so a refused connection, which `adopt` drops, leaves its log as it was whatever its synchronous level. This
replaces the rollback and level raise of the review panel's first round, which an authorizer could turn into no
operation. It then refuses, in this order, a compartment the handle already holds open (`AlreadyOpen`), a
connection inside a transaction or with an active statement (`InTransaction`), a connection with an attached
database (`Unsupported`, any answer for the third schema slot but "no such slot", read from the connection
with no statement, so that every connection a later refusal releases holds the main file alone; the ninth
delta round's C5), and a connection whose main
database is a file other than the compartment's file under this root (`OtherFile`): the engine's moved-file
check runs first and refuses, before any statement, a connection whose file name now names another file or
whose check fails, as on a memory database; then the name the engine holds is compared by the resolved
directory and the file name, so another root's file and a second hard link are refused. The name is the
engine's own file name of the connection (`Connection::path`), and for a name that is no UTF-8 the bytes of
`PRAGMA database_list`, which loads no schema and which no table of the same name shadows; such a pragma
answer that decodes as UTF-8 is refused as `OtherFile`, since the engine converts the text of a connection
whose encoding is UTF-16 and gives a byte that does not decode back as a character's UTF-8 spelling, so two
roots whose names differ by that byte would compare equal. A connection set to UTF-16 before its schema loads
therefore adopts under a root whose name is UTF-8 and is refused under any other. The
moved-file check compares the inode number at the name with the open file's and leaves the device out, so a
replacement on another file system whose file has the same inode number passes it; the caller keeps the root,
its ancestors, the compartment's file and its engine files in place, and mounts nothing over any of them, from
the connection's open until `adopt` returns (the second delta round's C17). Then it refuses a compartment's
file of 0 or 1 bytes, by its metadata and with no statement, as `ApplicationId { found: 0 }`, as the lazy open
does: the first statement that loads the schema deletes the log beside a file the engine reads as empty, and
the unix file system of the bundled engine reads a file of 1 byte as empty (the third delta round's C12). By
the same route, the lazy open and `adopt` refuse by metadata, before any engine call, a compartment's file
longer than 2^41 - 512 bytes, just under 2 TiB, as `Length { found }` with the file's length (the fourth
delta round's C18): the engine counts a file's pages in 32 bits, rounding the length up to whole pages, so a
sparse file within a page of 2^32 pages counts 0 pages and reads as empty, and the first schema load deletes
its log. 2^32 - 1 pages of 512 bytes, the smallest page size the engine takes, is the longest length that
counts no 0 at any page size; the lead's ruling named 2^41 bytes, and the bound sits 511 bytes lower because
the count rounds up, so a length from 2^41 - 511 bytes on wraps at 512-byte pages. A compartment's file of
1,024-byte pages reaches that length at about 2^31 pages, far past any store this unit serves. Puts through
the store's own connections stop under that bound, so no acknowledged put through a connection the store
opened or adopted carries a file past what a later open accepts (the fifth delta round's C8, corrected by the
sixth and seventh delta rounds' C1 and C3 in "The cleared chunk size and the page cap hold the length
bound"): the lazy open and `adopt` refuse an attached database before every other statement, and ahead of the
first check whose refusal gives the close checkpoint back they clear the main file's chunk size and set
`mmap_size` to 0 (the eighth delta round's C5); after the checks they read the file's page size, refuse as
`Length` a file whose length, rounded up to whole pages of that size, counts more than 2^31 pages (the ninth
delta round's C19), read the connection's own `max_page_count`, and set the engine's `max_page_count` to
the page cap, the byte limb in whole pages of the file's page size or the page limb less one page, whichever
is lower, 2^31 - 1 at 512-byte and at 1,024-byte pages, or to the connection's own limit where that is lower,
and read the engine's answer. A put that would grow the file past the cap fails at the upsert, ahead of its commit, with the
engine's full error, which is `Unavailable` of class full and quarantines the handle, as every engine error
of the upsert does; a new handle opens the compartment and reads the earlier payloads. The cap is computed
after the checks because the bound in pages depends on the file's page size, which a statement that loads
the schema reads, and the checks keep every such statement behind the length check. The guarantee covers the log as `adopt` receives it; a schema read the caller made before `adopt` has already run
that deletion, and the caller hands the connection over unused. A statement that loads the schema, such as
`PRAGMA cache_size` or `PRAGMA synchronous`, is such a read, so a caller that configures its connection with
one before `adopt`, as the kill rule's cache size is, checks the file's length first: the length check stands
among the caller's duties ahead of such configuration (the fourth delta round's C16). These run before any setting, so a refused
connection on another root's file keeps its pager's settings. Then it sets `synchronous` from the marker and `read_uncommitted` to 0 and reads both back, so a
connection on a shared cache reads no other connection's uncommitted row; then it refuses, each as
`Unsupported` with the check's name, a setting read back other than it was set, a read-only or `query_only`
connection, a main locking mode
other than normal, and a connection whose `temp` schema holds an object, since the fixed statement texts name
`blob` without a schema and a `temp` table or trigger would take their writes; and a check transaction that does
not start or does not end. The caller of `adopt` opens the connection on a private cache and the engine's
default file system, finalizes its statements, runs the lazy open's name and length checks itself, hands over a
connection that owns its native handle, hands it over configured and unused, and hands over a connection with
no authorizer of its own; `adopt` states these duties, because a peer on a shared cache can lower the pager's
level later, a file system that holds the file locked reads as locking mode normal, an unfinalized statement
keeps a closed connection's transaction alive, a wrapper from `Connection::from_handle` releases no transaction
when the handle closes it, a write or a checkpoint made through the connection before `adopt` at a lower
`synchronous` level can leave rows in the file that no sync covers (the sync before a handle's first put covers
the log alone; every other connection that writes or checkpoints the file keeps the store's level, as "Two
durability modes" states), and an authorizer that ignores a read of any column reads that column as NULL and one that
ignores a `SELECT` makes the statement return no row. Under an ignored `SELECT` or an ignored read of
`blob.hash`, `get` answers none for a stored payload; under an ignored read of `blob.hash` the engine refuses
the upsert, whose conflict target names that column, so a put fails at the step "write the payload" inside its
transaction and quarantines the handle, which the authorizer case of `tests/adopt.rs` asserts (the second
delta round's C34, C15 and C14). Configuration such as the cache size, a busy timeout, hooks and limits stays
the caller's, as the kill rule's cache size before `adopt` is. `adopt` keeps the busy timeout, hooks, limits, cache size and checkpoint
settings of the connection it is given. Through `put` and `get` the same refusal is a `PortError` of kind
`Refused`, whose detail holds the reason's name, for that compartment alone; a `Failed` step there is
`Unavailable`. The engine creates a compartment's log and index under the process's umask and then sets their
modes, and the lazy open gives 0600 to an empty log or index that a kill between those steps left, as "The
engine files stand at 0600 whatever the umask" states. The record store reports these connection refusals as a `Failed` step; the blob store gives
them a variant of their own because through the port a refusal of one compartment's file is `Refused`, and a
refusal that a retry cannot cure belongs there. Measured on the compiled-in SQLite 3.54.1 with
1,024-byte pages: a file of 0 bytes reads as an absent application id; random bytes, and a compartment file cut
to 2 to 23 bytes, give "not a database" (code 26); a cut of 24 bytes up to the first page gives "corrupt"
(code 11). These equal the boundaries the specification measured on SQLite 3.40.0. The open checks, the layout
transaction, the engine's error classes and the quarantine are written in each of the two adapter crates:
adapters share code through the core alone, and the core holds no engine code.
