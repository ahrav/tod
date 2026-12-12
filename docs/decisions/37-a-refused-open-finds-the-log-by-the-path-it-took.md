# A refused `open` finds the log by the path it took
Area: SQLite record store

This entry adds to "A refused connection closes with the checkpoint only after FULL reads back". `settle` found
the main file's log through the connection's own name, which the engine's binding reads as no name where the path
is no UTF-8, so a refusal by `open` after its first read, beneath a directory whose name holds such a byte, kept
the close checkpoint off and left the empty log and index that the first read opened, where the same refusal
beneath a UTF-8 name removes both. Decision 3 of issue 19 has a refusal create nothing. `open` and `create` now
hand `settle` the main file's path as they took it, and `settle` reads the log's length by that path; a caller's
connection hands none, and `settle` reads the connection's name as before, since `admit` refuses a name that is
no UTF-8 before the first read. The case `a_refused_open_beneath_a_directory_whose_name_is_no_utf8_creates_nothing`
of `tests/store_file.rs` refuses a cleanly closed store with a foreign application id beneath a UTF-8 name and
beneath a name with the byte 0xff and finds the main file alone, byte for byte, after each close; it failed before
this change (finding C12 of the record store's second delta round, C2 of the first, by the lead's ruling).
