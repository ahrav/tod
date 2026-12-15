# Scope and SourceCursor gain three fields with defaults
Area: Records

`Scope` gains `paused_at: Option<Timestamp>`, the store's time of the pause the scope holds, `None` by default.
`SourceCursor` gains `pending_after_ms: u64`, the old-work threshold in milliseconds, which takes `PENDING_AFTER_MS`
(60,000) by default, and `pending_alert_at: Option<Timestamp>`, the old-work onset that `raise_alerts` last stored,
`None` by default. `raise_alerts` sets it at the evaluation that finds old work beginning and empties it at the
first evaluation that finds no old work, so the field stays set after a backlog drains until that evaluation runs.
Each existing constructor keeps its parameter list and assigns the defaults, so the sealed files,
which build scopes and cursors through their constructors alone, see no change, and no existing field text changes.

Where each field stands: a field that a ticket adds before the first deployment stands behind the last field of the
record's own that the default branch holds at that ticket's base, and ahead of the four common fields. On this
ticket's base `Scope` ends its own fields with `budget`, so `paused_at` stands after `budget`; `SourceCursor` ends
them with `stale_after_ms`, so the two cursor fields stand after it in that order. The row of `Scope` in the pinned
field list of `crates/tod-core/tests/records.rs` gains `; paused_at: Option<Timestamp>`; the list holds no row of
`SourceCursor`.

Every commit of `intake` loads a cursor and puts it back, so both cursor fields ride through it unchanged. The
stale-intake bound `stale_after_ms` keeps its meaning for `intake_health` and is also the stale-intake alert's
bound, judged from the last good check; the doc comment on `SourceCursor` says so.

This adds to "Two auxiliary records and `Key`", whose list of the cursor's fields gains the two, and to "The nine
records keep one plain form, frozen at the seal", whose `Scope` row gains `paused_at` by addition alone.
