# A `meta` row with a cell out of range is refused
Area: SQLite record store

This entry adds to "`create` apart from `open`; the check order; one reason for a damaged file", whose last
reason of `from_connection` reads "a missing `meta` row or one whose layout differs from `user_version`". The
`Meta` reason now also covers a `meta` row whose form level is no integer of at least 1 or whose clock mark is
no integer of at least 0, the bounds the layout's own `CHECK` constraints state. The check reads the three
cells of the one row it read before, so its work is unchanged. Every other line of that entry stands.

The reason is a measurement on the compiled-in SQLite 3.54.1. The engine counts a part page at the end of a
file as a page and reads its missing bytes as zeros, with no error. The `meta` row stands at the end of the
last page of a created store, so a store file that lost its last byte or its last two bytes kept its layout
cell, read its clock mark, or its form level and its clock mark, as `NULL`, and opened; every `now` on that
handle then returned `Unavailable`. With the wider check, every cut of a created store's file is refused: 0
or 1 bytes as an absent application id, 2 to 23 bytes as "not a database", 24 bytes up to the start of the
last page as "corrupt", and, since the entry "`from_connection` judges the file before its first read", a
cut inside the last page as "corrupt" by the length check. A test pins these boundaries. The length check
finds a cut; a zeroed page that keeps the file's length and leaves the header, the schema table and the
`meta` row whole decodes as stored.
