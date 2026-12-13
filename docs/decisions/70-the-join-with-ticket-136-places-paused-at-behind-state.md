# The join with ticket 136 places `paused_at` behind `state`
Area: Stored form

This entry corrects two entries of this ticket where they give the place of `paused_at` and the bytes of `Scope`:
"Scope and SourceCursor gain three fields with defaults"
(`70-scope-and-sourcecursor-gain-three-fields-with-defaults.md`) and "The goldens of Scope and SourceCursor change
at level 1" (`70-the-goldens-of-scope-and-sourcecursor-change-at-level-1.md`). Both were written on this ticket's
own base, where `Scope` ended its own fields with `budget`. The default branch then took "`Scope` gains four
fields in its level 1 shape" (`136-scope-gains-four-fields-in-its-level-1-shape.md`), and this ticket's branch
joined it by a merge, so this ticket lands on a default branch whose `Scope` ends its own fields with `state`.
The place rule stands as both tickets give it: a field added before the first deployment stands behind the last
field of the record's own that the default branch holds, and ahead of the four common fields. The values below
are the joined tree's and replace the ones the two entries give for `Scope`. Every other sentence of the two
entries stands, among them all they say of `SourceCursor`.

- **The place.** `paused_at` stands behind `state`. `Scope`'s own fields are `id`, `parent`, `goal_version`,
  `authority`, `budget`, `name`, `aliases`, `purpose`, `state` and `paused_at`, ahead of `scope`, `compartment`,
  `created_at` and `schema_version`. The first entry gives the place as after `budget`. The row of `Scope` in the
  pinned field list of `crates/tod-core/tests/records.rs` ends `state: ScopeState; paused_at: Option<Timestamp>`.
- **The goldens.** In `crates/tod-core/src/records/form/tests.rs`, `scope_plain` gains the byte `00` and
  `scope_full` the bytes `01f403` (`paused_at` at 500 ms) behind the state byte of ticket 136's goldens, ahead
  of the common fields. The second entry gives the place of the plain scope's byte as after its budget.
- **The golden written by hand.** `scope_golden_by_hand` holds 15 fields, with `&[1, 0xf4, 0x03]` behind the
  state's `&[1]`. The second entry gives 11; ticket 136's golden held 14.
- **The count of optional fields.** `an_option_holding_zero_bytes_stays_set` counts 11. The second entry gives a
  rise from 8 to 10. Ticket 136 counted 9 with the scope's purpose, and this ticket's two options, `paused_at`
  and `pending_alert_at`, make 11.
- **The seeded builder.** `seeded` draws `paused_at` from bit 2 of the seed. A kind's optional fields take the
  seed's bits in field order, so `parent` holds bit 0, `purpose` bit 1 and `paused_at` bit 2.

A store whose `Scope` bodies were written in an earlier order of these fields is discarded, by the rule of "The
rules that keep stored bytes stable" for the time before the first store that outlives a test run.
