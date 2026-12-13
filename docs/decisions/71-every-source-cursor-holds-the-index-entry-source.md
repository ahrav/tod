# Every source cursor holds the index entry Source
Area: Ports

`IndexEntry` gains the unit variant `Source`, last in the enum, whose record kind is `SourceCursor`, and
`index_entries` gives it to every cursor for the record's life. So `records_with(&IndexEntry::Source, after, limit)`
lists every registered source in key order, which is the byte order of the source's name, and the operator's status
read pages it to its end with no `scan`: its work grows with the count of sources and not with history. The entry
follows the rule of every other entry for a cursor of another kind: a key of an earlier kind starts at the first
cursor, and one of a later kind returns no record.

The in-memory adapter answers the entry through the walk that answers every entry, which starts a first page, and
the page behind a cursor of an earlier kind, at the least cursor key, the one-byte name `\0`, so the page seeks past
the rows of earlier kinds; the other in-memory entries still walk their whole kind. The SQLite adapter answers it from
the primary key `(kind, key)` of the record table: the rows of the cursor kind with a key past the page's cursor, in
key order, up to the limit; a first page takes every key of the kind, a zero-length one included, so a damaged key
reads as damage. It gains no column, no index and no layout step, and a put stores no column for the
entry; the statement binds the same five values as a column's read, the first of them unused.

The record store's public suite gains one rule function for the entry, since a read of `Source` returns every cursor
of the store and the suite's other rule functions compare a read with one fixture's rows. Its fixture puts 68 cursors
out of key order, every third with a stored failure. Every page at limits 1, 33 and 64 equals the same slice of a
filter of the cursor kind's scan through `index_entries` over the whole store, so no record of another kind is
returned; a cursor of an earlier kind starts at the first cursor and one of a later kind returns nothing; a cursor
that the other handle commits past the last key between two pages stands in the continuation; and a put that changes
a cursor's position, check or failure keeps it in the read at its new version. The comparison of every read of the
stopped handle with the live one gains the first page of `Source`, and the test of which entries each record kind
holds expects `Source` on both cursor rows. Two wrong adapters control the rule, and the suite fails each: a read that
ignores the page's cursor, and a read that drops a cursor that holds a stored failure. The suite's other rule
functions keep their text.

This extends "The record store has four indexed reads" and "Two general indexed reads and eight index entries", the
decisions on index entries.
