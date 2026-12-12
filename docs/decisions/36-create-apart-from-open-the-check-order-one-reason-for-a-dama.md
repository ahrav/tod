# `create` apart from `open`; the check order; one reason for a damaged file
Area: SQLite record store

`create(dir, clock)` makes a store and refuses a path that exists; `open(dir, clock)` opens the store file
read-write without the engine's create flag, so `open` never creates and a damaged or foreign file is never
mistaken for an empty store. `from_connection(connection, clock)` runs the checks that follow the engine's
open on a connection the caller opened, which lets a test reach the engine's hooks and page limit with no
test feature in `src/`; the checks of the path, its modes and its engine files and the busy timeout stay
with `open` or with the caller, which chose the file. All three constructors return `OpenError`, one
variant for each reason, checked in this order. By `open` itself, before the engine opens the file: no
regular store file, where the store directory is absent, a symbolic link or no directory, where `store.db` is absent or is no regular file (a symbolic link included) or where
the log, its shared-memory index or a rollback journal beside it exists as no regular file; a group or
other mode bit on the directory, the store file or one of those engine files; a store file of 0 or 1 bytes,
refused as an absent application id, the answer the engine gives such a file, before the engine's close can
remove a log or journal beside it. Then `open` refuses, each as `Failed` at a named step, a rollback journal
beside the store file (a store in write-ahead-log mode keeps none at rest, and the engine would replay and
delete a journal before any check could refuse the store) and an engine file without the owner's write bit;
it opens the file read-write on a private cache and refuses a handle that the engine opened read-only, as it
does for a write-protected file under the read-write flag. Then, by `from_connection`: a damaged file or no
database; a foreign or absent application id; no layout (`user_version` 0, or a negative value, which names
no layout); a layout above the binary's; a journal mode other than the write-ahead log; a schema that
differs from the layout's own; a missing `meta` row or one whose layout differs from `user_version`. One
variant each covers a path that exists (`create`) and a connection inside a transaction or with an active
statement, and one covers any other engine or filesystem error, with its class (busy, full, I/O, other: from
the engine's primary code, or full where a filesystem call finds no space or quota) and its code (the
engine's extended code, or the operating system's error number for a filesystem call). The engine's answers
"not a database" and "corrupt" at any step of any constructor give `Damaged`, so `Failed` never carries the
corrupt class. No variant holds a path or the engine's message text. `OpenError` and `ErrorClass` are both
`#[non_exhaustive]`, so a later reason or class compiles in a caller that matches with a fallback arm.

Before its checks, `from_connection` refuses a connection inside a transaction or with an active statement
(`InTransaction`). Before the connection's first read of the file it refuses a read-only connection, an
attachment, a main file whose name is no UTF-8, a main file of 0 or 1 bytes, a rollback journal beside the
main file, exclusive locking mode and the schema repair setting; the entry "`from_connection` judges the file
before its first read" gives the reasons. An attachment is absent only when SQLite reports that the database
index does not exist. Exclusive mode lets one idle WAL handle lock out all other workers. It then sets and
reads back `synchronous=FULL`, refuses a `query_only` connection, and sets and reads back
`read_uncommitted=OFF` (a connection of a shared cache would otherwise read another connection's uncommitted
rows); the `synchronous` statement makes the engine's first read of the file, so an engine error there names
that step. On a shared cache every connection shares one pager and its sync level, and a peer can lower it
while this connection's readback reports `FULL`, so the promise of `synchronous=FULL` holds for a connection
on a private cache, which `open` always uses and a caller of `from_connection` supplies. It then refuses, as
`Failed` at the step "check the temporary schema", a connection whose `temp` schema holds an object, since a
`temp` table would take the place of a store table of the same name in a layout step and a `temp` trigger
fires on writes to a store table; the adapter's own statements name `main` as well.

The first check reads the schema table through its last row without collecting the rows in Rust. SQLite
loads its own in-memory catalog before the application id check, so engine memory use grows with the schema.
The engine's answers "not a database" and "corrupt" from any check give the same refusal reason.
Measured on the compiled-in SQLite 3.54.1: a file of 0 or 1
bytes reads as application id 0 with no engine error and is refused as an absent application id, never
filled; zero bytes and random bytes of 2 bytes or more, and a cut store of 2 to 23 bytes, give "not a
database" (extended code 26); a cut store of 24 bytes or more inside its first page gives "corrupt" (11), and
so does a store whose `meta` page holds zeros. They equal the boundaries the specification measured on
SQLite 3.40.0. The schema check compares the rows `(type, name, tbl_name, sql)` of the schema table, in
`(type, name)` order, with a scratch in-memory build of the layout steps up to the store's own layout number, reading at most
one row more than that build holds,
so a store that holds a statistics table is refused, and the adapter runs no `ANALYZE`, `PRAGMA optimize` or
`VACUUM`. The comparison reads each value's storage class and its bytes, so schema text in any encoding
reaches the application id check first. The checks read the header, the schema table and one row, so their
work stays the same as history grows for a store closed cleanly at this binary's layout. The first open after
a killed writer also reads the log it left, which the engine's automatic checkpoint keeps near 1,000 pages
while no reader holds it back; beside a reader that holds the log back, an open reads a log that grows with
the commits since that reader began, which the commit unit's checkpoint rule bounds. A pending layout step
is work of its own (below). The checks run in one
read transaction, so they judge one committed state of the file, and `from_connection` sets
`synchronous=FULL` before them, so a log that a refused connection folds into the file at close is synced as
any checkpoint is.
