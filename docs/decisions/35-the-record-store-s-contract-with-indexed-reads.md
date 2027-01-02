# The record store's contract with indexed reads
Area: Ports

This entry replaces in part three entries, because the indexed reads grow the port and its suite. In "The record
store has four methods and one batch commit", the port has eight methods: `now`, `get`, `scan`, `commit` and the
four indexed reads; and `Invalid` has one more cause, a put whose record's `schema_version` is not
`SchemaVersion::INITIAL`. In "A port's suite asserts what the port's own methods can set up", the record store's
suite holds twenty-six rules in two functions: the twelve of `conformance`, the eleven of `conformance_indexed`,
and three in the core's case, the two kill rules and the killed handle's four reads. In "The record store's
contract after review", the sentence "Readings of `now` that do not overlap never decrease, across handles too"
gives way to a promise relative to commits alone: readings on one handle never decrease, and once a commit
applies every reading that starts later, on any handle, is at least every reading the committing handle
took before the commit. The first entry's words that the clock "never goes back" hold on one handle, and across
handles only relative to a commit that applied. A persistent store whose handles keep clocks of their own can
keep that promise through the mark each commit raises, and it cannot keep the earlier one. The first suite
function's rule on `now`, which compares readings of its two handles with no commit between them, stays as it
landed. It is a setup requirement of that suite, and no promise of the port: an adapter passes it when its two
test handles read one nondecreasing clock, such as fresh handles over a fixed or stepped test clock. The second
function's rule carries the promise relative to commits. The rustdoc of
`RecordStore`, of `commit` and of `CommitError::Invalid` states the same.
