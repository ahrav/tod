# Pause reserves versions within the store limit
Area: Operator commands

This replaces the version bound for `pause` in `71-the-command-line-its-exit-statuses-and-its-lines.md`.
SQLite stores versions in a signed integer column. Checking only the range of a Rust `u64` would let a pause
commit the last SQLite version and leave its resume unable to commit.

Before writing the alert blob or either record, a new pause checks that the record store guarantees room for
two more versions: one for pause and one for resume. SQLite reports `i64::MAX`; the in-memory store reports
`u64::MAX`. A store that advertises no range cannot admit a new pause, even on an absent scope. Reading an
existing pause needs no new version.

`RecordStore::max_version` is a required method with no default body, so every store and every wrapper states
its range, and one that leaves the method out fails to build. Under a default body of 0 a wrapper that stated
nothing refused every new pause with a clean build, the silence for which
`56-two-general-indexed-reads-and-eight-index-entries.md` turned a default body down. The suite function
`conformance_max_version` holds each adapter to the bound it states: the adapter's fixture route plants a row
one under the bound, since no run of commits in a test reaches it, the put that stores the bound lands, and
the put past the bound answers `Conflict` with nothing stored.
