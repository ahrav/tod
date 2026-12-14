# Every source cursor holds the index entry Source
Area: Ports

`IndexEntry` gains the unit variant `Source`, last in the enum, whose record kind is `SourceCursor`, and
`index_entries` gives it to every cursor for the record's life. So `records_with(&IndexEntry::Source, after, limit)`
lists every registered source in key order, which is the byte order of the source's name, and the operator's status
read pages it to its end with no `scan`: paging the entry grows with the count of sources and not with history,
while each source's health read costs what the adapter's pending summary costs. The entry
follows the rule of every other entry for a cursor of another kind: a key of an earlier kind starts at the first
cursor, and one of a later kind returns no record.

The in-memory adapter answers the entry through the walk that answers every entry, which starts a first page, and
the page behind a cursor of an earlier kind, at the least cursor key, the one-byte name `\0`, so the page seeks past
the rows of earlier kinds; the other in-memory entries still walk their whole kind. The SQLite adapter answers it from
the primary key `(kind, key)` of the record table: the rows of the cursor kind with a key past the page's cursor, in
key order, up to the limit. A first page, and the page behind a cursor of an earlier kind, carries no key predicate, so a
damaged key of any length or storage class reaches the row check and reads as damage; the same first form stands
for the correlation read, the open-wait read and every column entry, in place of the zero-length bound that
`37-what-a-read-returns.md` and `56-two-general-indexed-reads-and-eight-index-entries.md` describe for them.
`records_due` keeps its exclusive pair bound for a continuation behind a key of the index's kind alone: its first page
has no bound on the pair, and behind a cursor of another kind the page starts at the first row of the cursor's time, or
of the next millisecond for a later kind, by the time alone, so a stored key of any length at that time reaches the
row check. It gains no column, no index and no layout step, and a put stores no column for the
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

The rule function runs the stopped handle's rule, `stopped_handle_refuses_commits`, once its cursors stand, so the
stopped handle has refused commits before its first read of `Source`; the call leaves the end of `conformance_indexed`
for that place. The stopped handle then pages every cursor before the other handle commits the new cursor and again
after it. The three puts of a changed cursor each change one field of its last version: its position, then its check,
then its failure alone, as a stored intake failure does. After each put, the live and the stopped handle each read the
page that starts at the changed cursor before any walk, the first reader alternating between them, so no sizing scan
of a long walk refreshes a row before it is judged; the stopped handle then walks every page at an intermediate limit
and at the largest, the kernel's. Six more wrong adapters control these checks, each caught under a text of its own: a
live read that keeps each row until a scan, a live read that loses a change of a cursor's failure alone, a stopped
read that keeps each row, a stopped read that ends at its first page, one that ends at its first page at the largest
limit, and one that keeps each page's keys from its first refused commit. The wrong adapter that loses the stopped
handle's new reads leaves `Source` as it stands, so the comparison of every read catches it under its own text, and
the four `Source` comparisons of the stopped handle carry texts that hold none of that comparison's text.

This extends "The record store has four indexed reads" and "Two general indexed reads and eight index entries", the
decisions on index entries.
