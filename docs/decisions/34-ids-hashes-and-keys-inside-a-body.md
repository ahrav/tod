# Ids, hashes and keys inside a body
Area: Stored form

A minted id is its 16 bytes, most significant byte first, with no length; a hash and an operation id are their 32
bytes with no length. `postcard` would write a 128-bit integer as a varint, which takes up to 19 bytes for an id
whose top bits hold a time, and the 16 bytes are also what the SQLite adapter's index columns hold. A `Key` inside a
body, as in `Note.sources`, is written by the derive: its variant's number in declaration order, then its identity,
which the variant goldens pin. The kind codes serve a store's own column and stand in no body.
