# The form level at `open`
Area: SQLite record store

`from_connection` ends its checks with the last refusal of the store file's order: a `meta` row whose form level
is above the binary's, `SchemaVersion::INITIAL`, is refused as `NewerFormLevel` with both numbers. It reads the
level in the same statement as the `meta` row's layout, after the check of that row, and the handle keeps the
level it found for step 3 of every commit. A form level below 1, or one of another storage class, is a
malformed `meta` row and is refused as `Meta`, whatever the layout cell holds. The crate's form level is now the core's constant, which replaces the
private constant of "One table for all kinds, with index columns". Raising a lower level at `open` arrives with
the first level 2. The store file's unit tests used a form level of 9 as a marker that a layout step keeps the
`meta` row's other columns; that marker is now refused, so they use the clock mark alone as the marker.
