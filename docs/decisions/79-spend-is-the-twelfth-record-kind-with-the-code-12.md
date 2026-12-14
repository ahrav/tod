# Spend is the twelfth record kind, with the code 12
Area: Stored form

By the decision panel's ruling `ask:c8-spend-record`, the host stores a scope's spend in a record kind of its own.
`Spend` (in `crates/tod-core/src/records/spend.rs`) holds `settled: Cost`, the sum of the charges of settled
requests, and `holds: Vec<Hold>`, the reservations of requests in flight, followed by the four common fields
(`scope`, `compartment`, `created_at`, `schema_version`). A `Hold` holds `correlation: CorrelationId`,
`amount: Cost` and `reserved_at: Timestamp`, the store's time of the plan that reserved it. `Spend::new` gives
`settled` zero and no hold. There is one row for each scope: the record's key is its `scope` field,
`Key::Spend(ScopeId)`, and its key bytes are the scope id's 16 bytes, most significant first. `Key::Spend`,
`Record::Spend` and `RecordKind::Spend` are each the last variant, so the order of the existing kinds stays as it
is, and `RecordKind::ALL` holds twelve kinds.

This adds to three entries of ticket 34's and ticket 36's stored form: `RecordKind::code` gives `Spend` the code
12, the next unused code (`34-kind-codes-key-bytes-and-delivery-bytes.md`); `Key` gains its twelfth variant, whose
serde variant index is 11 (`0b`) (`34-ids-hashes-and-keys-inside-a-body.md`); and the SQLite store's one table
holds the twelfth kind under its code with no layout step, since the layout names no kind code
(`36-one-table-for-all-kinds-with-index-columns.md`). The stored form stays at level 1: a new kind adds bodies and
changes no byte of an existing body, so the 21 earlier goldens stand and `spend_plain` and `spend_full` make 23.
The level stays 1 under the clause of `34-the-rules-that-keep-stored-bytes-stable.md` that holds the level at 1
until the first deployment. The new kind also widens the values an existing body accepts: a `Note`'s `sources`
may now hold `Key` variant 11, so a reader built before this change fails to decode a note that cites
`Key::Spend`, as it fails to decode a `Spend` row. A store that holds either is not safe to read with a binary
built before `Spend`. After the first deployment, the same widening takes a level raise.
`index_entries` gives a `Spend` row no entry, so no indexed read matches it.

A row's `compartment` is the scope row's, and its `created_at` is the store's time of the plan that creates it. A
reservation appends its hold and a settle removes one in place, so the holds stand in the order their
reservations committed. Every sum goes through `Cost::checked_add`, an inherent method written in `spend.rs`.
`decode` checks no rule across the holds, as `34-what-decode-checks-across-fields.md` has it for every kind: the
distinct correlation ids are kept by `Spend::admit`, which judges a held id first.

The cap rests on a premise of the specification's open question OQ4: an answer costs at most its quote, the
amount its reservation held. A charge above its hold is recorded whole, so a sum can stand above the cap after
such a settle. A reservation is admitted while the sum plus its amount stands at most the current cap, so above
the cap every request is refused, a zero amount included. A settle below its hold lowers the sum only while holds
remain to settle, and a settle never lowers `settled`: once `settled` alone stands above the cap, only the owner's
raise of the cap admits a reservation. A hold whose run died stays a hold and counts against the cap; a rule
that clears a dead run's hold is OQ5's and a later ticket's.
