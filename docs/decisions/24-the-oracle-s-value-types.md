# The oracle's value types
Area: Invariant tests

The module's public structs take names other than the nine record names (`Snapshot`, `SourceLog`,
`DestinationLog`, `HeldWrite`, `RecordDiff`, `ExpectedWork`, `PlannedTask`, `Row`, `Tally`, `Violation`), since
the grader reads every `pub struct` of the core. `HeldWrite` stands beside the destination port's `Write`, whose
fields a caller outside the port cannot set, so a test builds a held write by hand. The unit tests stand in the
module's files and build every fixture by hand from the records' constructors; none runs the kernel.

The plain values (`SourceLog`, `HeldWrite`, `DestinationLog`, `Row`, `PlannedTask`, `ExpectedWork`,
`Violation`, `Tally`) keep public fields beside a constructor, in the records' own style, so the snapshot
builder and an integration test that edits a snapshot reach every part. `Snapshot` keeps its maps private, so
each record stands under its own key, and reads them through accessors and one method a record kind for the
records of the kind (`events`, `tasks`, `waits`, `operations`, `cursors`) and one for a lookup by key.
