# Pause reserves versions within the store limit
Area: Operator commands

This replaces the version bound for `pause` in `71-the-command-line-its-exit-statuses-and-its-lines.md`.
SQLite stores versions in a signed integer column. Checking only the range of a Rust `u64` would let a pause
commit the last SQLite version and leave its resume unable to commit.

Before writing the alert blob or either record, a new pause checks that the record store guarantees room for
two more versions: one for pause and one for resume. SQLite reports `i64::MAX`; the in-memory store reports
`u64::MAX`. A store that advertises no range cannot admit a new pause, even on an absent scope. Reading an
existing pause needs no new version.
