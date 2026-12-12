# What a refusal leaves unchanged
Area: SQLite record store

A refusal of `open` runs no SQL statement that writes. A store that was closed cleanly with no engine
file beside it keeps its directory's names, lengths and bytes through a refusal while no other
connection has it open, which the acceptance case asserts for
every fixture; refused opens that overlap can leave the engine's empty log and index, which the next close
by a sole connection removes. A store that a killed writer left with a log may have that log folded
into the file when the refusing connection closes; its records, layout and header fields stay. A store
closed with the engine's persistent log option keeps its log and shared-memory files at close, and a refusal
may fold that log into the file and remove both: the promise of unchanged bytes covers stores with no engine
file beside them. While a connection is open, the adapter opens no store
file through the standard library, since closing such a descriptor drops the process's locks on that file.
