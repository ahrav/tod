# A repeat is found by comparing bytes in the engine
Area: Local blob store

`put(compartment, bytes)` hashes the bytes and asks the engine whether a row with that hash holds equal bytes:

```sql
SELECT data = ?2 FROM blob WHERE hash = ?1;
```

An equal row is a repeat: the put takes no write lock, writes nothing and returns the hash. A probe that reads
NULL, from a cell of another type, counts as unequal. A missing or unequal row is written by one upsert inside
one `BEGIN IMMEDIATE` transaction, and the probe runs again inside that transaction before `COMMIT`: a row that
does not hold the bytes then, since an authorizer or a trigger turned the upsert into no operation, fails the
put and quarantines the handle:

```sql
INSERT INTO blob (hash, data) VALUES (?1, ?2) ON CONFLICT (hash) DO UPDATE SET data = excluded.data WHERE blob.data IS NOT excluded.data;
```

A put returns only after `COMMIT` returned and the connection left its transaction, checked by the engine's
autocommit state after `BEGIN` and after `COMMIT`, so an authorizer or a hook that turns either statement into
no operation fails the put; a `COMMIT` that leaves the transaction open is `OutcomeUnknown` and quarantines. The
put therefore returns only for bytes the store can give back, and a put of
the right bytes repairs a row whose bytes were damaged. The handle keeps no memory of what it wrote: a repeat is
what the file holds, so a row removed by another connection is written again. A payload over the engine's
length limit is `Refused` and quarantines nothing, whether its bind at the probe or its row at the upsert meets
the limit. A busy probe or a busy `BEGIN` after the 5-second timeout is `Unavailable` and leaves the handle
usable, since neither has begun a write; every other engine error of the probe, the upsert, the second probe and
`COMMIT` quarantines. This replaces the first round's "a busy probe included", which quarantined a handle for
good on a transient lock before any write.
