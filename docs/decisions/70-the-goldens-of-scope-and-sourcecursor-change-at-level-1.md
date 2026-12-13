# The goldens of Scope and SourceCursor change at level 1
Area: Stored form

The stored form stays at level 1 with the goldens of the two records changed, by the rule of "The rules that keep
stored bytes stable" for the time before the first store that outlives a test run. The three added fields stand
ahead of the four common fields, as `Task`'s two facts do, so a store written before this change is discarded: its
`Scope` and `SourceCursor` bodies read with the added fields shifted into the common ones.

What changed in `crates/tod-core/src/records/form/tests.rs`: the four goldens `scope_plain`, `scope_full`,
`source_cursor_plain` and `source_cursor_full` (a plain scope gains the byte `00` after its budget, a full one
`01f403`, `paused_at` at 500 ms; a plain cursor gains `e0d40300` after its bound, a full one `e1d403019203`,
`pending_after_ms` at 60,001 ms, apart from `stale_after_ms`, and `pending_alert_at` at 402 ms); the two hand-written goldens, `scope_golden_by_hand` now with 11 fields and
`source_cursor_golden_by_hand` with 12; `full`, which sets the two new options; `seeded`, which draws the three
fields; `shape`, whose patterns list every field and which counts the two new options; and
`an_option_holding_zero_bytes_stays_set`, whose count of optional fields rises from 8 to 10;
`records_keep_the_largest_numbers`, whose counts rise to 4 for `Scope` and 7 for `SourceCursor`; and
`a_record_whose_fields_hold_one_value_decodes_as_stored`, which sets the two new options. In
`crates/tod-core/src/records/record_tests.rs` the literals of `scope_builds_empty_and_full` and
`source_cursor_builds_empty_and_full` gain the defaults.
