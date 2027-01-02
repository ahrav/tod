# The schema repair case reopens beside the kept log
Area: SQLite record store

This entry adds to "A refused connection closes with the checkpoint only after FULL reads back". The shared
check `assert_held_empty_log` replaced, in `from_connection_refuses_schema_repair_mode`, a check that also ran a
refused `open` beside the kept empty log and index and compared the directory, its mode among it, with the
listing before the first refusal (finding C14 of the record store's third delta round). After each of the cold
and the warm adoption refusals the case now checks the kept files with `assert_held_empty_log` and then requires
`open` to refuse the store as `Damaged { code: 11 }` and leave the directory as that listing holds it, so the warm
arm starts beside the main file alone. `assert_held_empty_log` also requires the directory at mode 0700 and the
index as a regular file. With `open` handing `settle` no `FULL` mark, the case passed before this change and
fails after it.
