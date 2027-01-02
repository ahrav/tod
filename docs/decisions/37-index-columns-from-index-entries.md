# Index columns from `index_entries`
Area: SQLite record store

Every put writes all five index columns, set or null: `delivery`, `pending_source`, `pending_correlation` and
`open_wait_task` from `index_entries` of the record, and `pending_since` from the event's `created_at` beside
its source entry, so a record enters and leaves an index in the commit that changes it. The bytes are the
delivery id's stored form, the source's text, and the 16 bytes of the correlation id and of the task id.
`pending_since` holds a `created_at` that fits a signed 64-bit value as itself and a later one as its
two's-complement value, since the column is `INTEGER` in a `STRICT` table. The summary therefore reads
`min(CASE WHEN pending_since >= 0 THEN pending_since END)` and `min(pending_since)` in its one statement and
takes the first where it is set, which is the least time compared as an unsigned value. By the lead's ruling
of 2026-12-10 this replaces, for `pending_since` alone, the specification's resolved question that made a
`pending_since` past `i64::MAX` a commit `Unavailable`: the second suite function of the indexed reads stores
pending events at 2^63 ms and more and compares their times as unsigned values, every adapter of the port passes
that suite, and two adapters that differ on a value the port's types allow would be the difference the suite
rules out. Every real time is stored as itself. The summary is the one statement that orders or bounds by
`pending_since`, and a unit test reads it at the boundary: times of 0, `i64::MAX`, 2^63 and `u64::MAX`. The
handle's clock mark keeps the resolved question's rule: a last reading above `i64::MAX` makes the commit
`Unavailable` before `BEGIN`, so a store on a real clock writes no such time by itself.
