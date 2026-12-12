# A body is at most 1 MiB
Area: Stored form

`MAX_BODY_LEN` is 1,048,576 bytes. `decode` refuses longer bytes at the current level after it reads the tag and
before it reads any field, and `encode` writes through a `postcard` output that fails at the first byte past the
bound, so a record whose body would be longer gives `TooLarge`, and every body `encode` writes is one `decode`
reads. That output grows by doubling with each request capped at the bound, so the buffer it asks for never
passes 1 MiB; the allocator may round a request up. A record is metadata: it holds no payload bytes, only a
reference to them, a blob's hash or a locator with the hash a fetch is checked against, and the longest single
text of a record is 4,096 bytes, so the bound holds some 250 texts at their longest or some 60,000 ids in one
list.

The bound limits what one decode builds, and the heap that build takes is an estimate, not a ceiling the code
enforces. The extreme is a list of one-byte aliases: a body at the bound holds about 524,000 of them, two stored
bytes each. On a 64-bit target whose allocator gives at least 32 bytes for each allocation, as glibc's does, each
becomes a 24-byte `String` in the list's buffer and a 32-byte allocation, and the buffer grows by doubling from
the first capacity `serde` reserves from the stored count, at most 1 MiB, to about 700,000 members, so after the
decode the list holds about 17 MiB of buffer and 17 MiB of strings. While the buffer regrows, the old and the new
buffer stand together, and the canonical check then re-encodes a body of up to 1 MiB, so the peak stands some MiB
above that figure; other allocators give other figures.

The bound is part of the stored form. Lowering it would leave stored bodies unreadable, so it never falls. Raising
it changes the values the stored form accepts, so once the stability rules bind it is a level change, and the
first raise designs its rollout as a level raise does: it splits the bound `decode` reads from the bound `encode`
writes, and the release that reads the higher bound ships before the release that writes it. Until then a reader
of the lower bound refuses a longer body at its own level with `TooLarge`, and a body at a newer level with
`NewerThanReader`.
