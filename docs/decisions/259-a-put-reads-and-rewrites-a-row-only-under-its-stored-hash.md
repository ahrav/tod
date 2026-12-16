# A put reads and rewrites a row only under its stored hash
Area: Local blob store

These two statements of `put` replace the two texts of `38-a-repeat-is-found-by-comparing-bytes-in-the-engine.md`:

```sql
SELECT b.data=?2 FROM blob a, blob b WHERE a.hash=?1 AND b.id=a.id AND +b.hash=?1;
INSERT INTO blob(hash,data) VALUES(?1,?2) ON CONFLICT(hash) DO UPDATE SET data=?2 WHERE hash=excluded.hash AND data IS NOT excluded.data;
```

The probe joins the hash index's entry for the payload's hash (`a`) with the table's row of that entry's id (`b`). For
a row whose stored hash is the payload's, it answers whether the row's bytes equal the payload's. For a row of another
stored hash it loads the `hash` cell alone and answers no row, as it does for a hash the index lacks. The unary plus
keeps the term on `b.hash` from constraining the hash index, so the planner cannot search `b` by that term; it reaches
`b` by its id and reads its `hash` from the table's row. On the engine at 3.54.1 the planner takes that plan without
the plus too, so no case holds the plus. The upsert inserts the payload's row; on a conflict in the hash index, its
update rewrites the bytes of the row that the index names only where that row's stored hash is the payload's and its
bytes differ. The engine reads both cells from the table's row and compares the stored hash first, so a row of another
stored hash has no bytes loaded; that order is the engine's code generator's, no document promises it, and the case of
a row past the length limit holds it.

Three answers change on a file whose hash index names, for the payload's hash, a row of another stored hash. Where
that row holds another payload's bytes, the put rewrote them and answered `Ok`; where it holds the payload's own
bytes, the put answered a repeat; where its bytes pass the connection's length limit, the put answered `Refused` at
the step "probe for the payload" and left the handle usable. In each form a put that reaches its second probe now
answers `Unavailable` and quarantines the handle at the step "check the written payload", its connection changes no
row, and the named row keeps its hash and its bytes. Two states end the put earlier with `Refused`, a usable handle
and the row kept: a `SQL_LENGTH` that admits the probe, not the upsert's 137 bytes, at the step "write the payload",
and the named row's `hash` cell past the length limit, at the step "probe for the payload". The second form fails on
purpose: a row filed under the wrong key is damage, and an `Ok` over it hides it from the caller that could act on it.
`get` of that hash still answers the bytes, since they hash to the key. One more damaged index moves its step. Where
the index's entry for the hash holds an id the table lacks, the put failed at the step "probe for the payload" with
the engine's corruption error; now the probe answers no row and the put, under the write lock, fails at the step
"write the payload" with that error, kind and quarantine, or under such a `SQL_LENGTH` with that `Refused`.

The two landed entries keep their bytes, and these sentences of theirs narrow. In
`38-a-repeat-is-found-by-comparing-bytes-in-the-engine.md`, its two statement texts give way to the two above.
"An equal row is a repeat: the put takes no write lock, writes nothing and returns the hash." and "A missing or
unequal row is written by one upsert inside one `BEGIN IMMEDIATE` transaction" hold for the row that the index
names where that row's stored hash is the payload's. "a row that does not hold the bytes then, since an
authorizer or a trigger turned the upsert into no operation, fails the put and quarantines the handle" gains a
cause: a hash index that names a row of another stored hash. "a put of the right bytes repairs a row whose bytes
were damaged" holds on the same condition. In `38-get-returns-bytes-only-when-their-hash-equals-the-key.md`, "so a
put of the same bytes through the same handle repairs the row" holds on the same condition; where the index names
a row of another stored hash, the put fails and quarantines, and the row stays. The specification's own sentence
"a put of the right bytes repairs a damaged row" (#19) reads on the same condition.

The statements check the row that an index entry names; that the index is whole stays unchecked. An index that
misses a stored hash reads as absence, and the upsert then inserts a second row of that hash. Two entries for one
hash, or a row whose own `hash` cell was rewritten to the payload's, pass as the payload's row, and a put of the
payload rewrites that row's bytes. Each needs damage by a writer outside the store, which no statement of `put` finds.

An adopted connection that ran the earlier statements runs these, as measured on the engine at 3.54.1: the upsert
stands at 137 bytes of text and at 42 instructions by `EXPLAIN`, which fill the engine's first instruction array,
and a connection at `VDBE_OP` 42 ran the store's puts with the lookaside off. No case holds the last figure.
