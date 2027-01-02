# A put's schema version follows its kind's level
Area: Ports

This entry corrects two sentences of "A store keeps only the schema version its binary knows"
(`35-a-store-keeps-only-the-schema-version-its-binary-knows.md`): that the suite's helper that changes a record before
the puts under `Version(1)` "now leaves `schema_version` at `SchemaVersion::INITIAL`", and that both adapters refuse a
put whose record's `schema_version` "is not the constant the record constructors stamp". It corrects one sentence of
each of "The record store's contract with indexed reads" (`35-the-record-store-s-contract-with-indexed-reads.md`),
"The record store has four indexed reads" (`35-the-record-store-has-four-indexed-reads.md`) and "One contract
transaction is one SQL transaction" (`37-one-contract-transaction-is-one-sql-transaction.md`), each of which names a
put whose record's `schema_version` "is not `SchemaVersion::INITIAL`", or is "other than" it, as `Invalid`. The rest
of each entry stands.

On an available handle, a put is `Invalid` where its record's `schema_version` differs from its kind's level,
`RecordKind::level`: 2 for `Event` and `TraceEntry`, 1 for every other kind; a stopped in-memory handle and a
quarantined SQLite handle answer `Unavailable` first, as the port states. The level is what the record constructors stamp. Both adapters judge
it through the serializer `encode` runs (`Record::validate_body` in memory, `encode` in the SQLite store), so neither
holds a comparison of its own, and each applies nothing of a transaction that holds such a put. The suite's helper that
changes a record before those puts leaves `schema_version` at the kind's level.

The suite's rule on a put's version follows the kind's level on both adapters: for each kind, a put at each level below
its own, at its level plus one, at its level with bit 32 set and at the largest version is `Invalid`, alone and beside a
guard that would fail, and applies nothing; so is a changed put of a held record at each of those versions. The planted
store `NormalizesSchema` sets each put's version to the kind's level before it judges the put, so its control fails at
that rule, with the text "is invalid, also beside a guard", and at no earlier rule.

The full fixtures of `Event` and `TraceEntry` set every new field and read back equal on both adapters. Neighbouring
fields of one type hold different values, so a store that moves a value between them changes the record: `started_at`
and `ended_at` hold `u64::MAX - 1` and `u64::MAX` milliseconds, the component's name and version are different labels
at the label bound, and `cause` and the two `inputs` are three keys of two kinds (a trace entry cause, then as inputs a
second trace entry and an event, in descending `Key` order, so a store that sorts the list changes the record). The
event's `delivered_by` names a connection label at the label bound, and the trace
entry's outcome is `Failed` with the class `InternalFault` and a code at the label bound.
