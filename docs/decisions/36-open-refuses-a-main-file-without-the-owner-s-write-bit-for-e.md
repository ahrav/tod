# `open` refuses a main file without the owner's write bit for every process
Area: SQLite record store

This entry changes "`create` apart from `open`; the check order; one reason for a damaged file", "`open` states its
precondition on writable files" of "Four rules from the second delta round on the store file" and the C7 item of
"The third closing round's declines", by the delta step on pull request 45 (its finding C7).

`open` refuses a main file without the owner's write bit as `Failed` at "open the store file", at the step
where it refuses an engine file without that bit: after the mode bits, the 0 or 1 byte length and the rollback
journal, and before the engine opens the file. The refusal holds for a privileged process too. Such a process
writes a mode 0400 file, so the engine opened the store read-write, and the `unix` VFS gives a log and an index
that it creates the main file's mode (`findCreateFileMode` and `unixOpenSharedMemory` in the bundled
`sqlite3.c`). A second `open` beside the live handle, or after a kill, then met a 0400 log and was refused. The
C7 decline rested on the checks running as an unprivileged user; a test that asserted admission for a
privileged process made the defect the rule. `open_refuses_a_write_protected_store_file` and the
`read_only_store_file` row of the refusal table now expect the refusal under any privilege, and both failed when
run as root before this change. `from_connection` still judges the access of the connection it is handed: the
row's adoption half hands over a connection opened with the read-only flag and expects the refusal at "check
that the connection writes".
