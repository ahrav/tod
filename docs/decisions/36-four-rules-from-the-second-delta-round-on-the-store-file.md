# Four rules from the second delta round on the store file
Area: SQLite record store

This entry changes "`from_connection` judges the file before its first read", "A `meta` row with a cell out of
range is refused" and "`create` apart from `open`; the check order; one reason for a damaged file", by the
lead's ruling on the four findings that the second delta round of the review panel confirmed at critical or
high on pull request 45.

A metadata error is no absence. Before the first read, `from_connection` reads the main file's metadata with
`lstat` and refuses an error there as `Failed` at "read the store file's metadata", where the earlier entry
let an error pass its guard: a main file whose name moved away after the caller opened it then reached the
engine, whose first read deleted a committed log beside the 0-byte file. The length check reads a log as
absent on `NotFound` alone and refuses any other error on the log's metadata as `Failed` at "check the store
file's length", where the earlier entry read every error as an absent log. Both checks return for an empty
path (a temporary or in-memory database, and the recheck after the pending steps) before any `lstat`.

A length inside a page is damage, with or without a log. The length check refuses as `Damaged` with the
corrupt code a main file whose length is no whole number of pages, on both constructors and under the write
lock before the pending steps, where the earlier entry stood aside beside any non-empty log. The reason is
this increment's fault model, a killed process: the engine writes the main file in whole pages, so a length
inside a page is damage, and a rule that asks the log to supply the cut page would read the log's frames
before the engine has checked them. Beside an absent or empty log the check still refuses a whole-page file
shorter than its page count; beside a non-empty log a whole-page file shorter than its page count opens, since
under this increment's fault model, a killed process, the log holds the pages past its end. A refusal of a cut beside a non-empty log turns off the close
checkpoint, since that checkpoint would truncate the file up to the log's page count and fill the cut with
zeros, so the next open finds the same cut; a test shows the cut and its refusal standing on a second open.
The deploy increment looks at this rule again under power loss, where a torn write can leave a part page.

A schema cached in repair mode is loaded again. After the refusal of an active repair setting and before
the `synchronous` statement, `from_connection` runs `PRAGMA writable_schema = RESET`, which turns the setting
off and drops every cached schema of the connection without reading the file, so `synchronous` loads the
schema again with its errors reported. The earlier entry let a schema load that the caller ran before
adoption stand: a caller could load a damaged schema with repair mode on, turn the setting off and pass the
connection, and every check then read the cached schema. A test passes such a warm connection, holding an
index whose root page lies past the file, and sees it refused as `Damaged`, as a fresh connection is. A
recovery that the caller ran before adoption still stands, and so does a cached schema where the caller's
authorizer ignores the reset; the write oracle of the tests counts the reset as a setting, since it writes
nothing to the file.

`open` states its precondition on writable files. Its rustdoc now says what `from_connection`'s says: the
caller gives a store whose files the engine can write. `open` reads the owner's write bit of each engine file
and the main file's access, so a store whose log or index is read-only for a cause the owner bit does not
show (an immutable attribute, a read-only mount) opens, since the engine opens such a file read-only, and the
engine refuses the handle's first write. The earlier entry's refusals of an engine file without the owner's
write bit and of a handle the engine opened read-only stand; they cover what the mode bits and the main file
show. `open` runs no probe write for the rest, since a probe at open writes to a store that a caller may
have opened only to read. The handle of this unit makes no write after `open`, so no test of this unit
shows that first write refused; the record store's commit, a later unit, is the first such write.
