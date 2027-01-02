# The store files' modes stay the caller's for the span of `open`
Area: SQLite record store

This entry extends "`open` refuses a main file without the owner's write bit for every process", by the delta
step on pull request 45 (finding C13 of the review round that read that change), and adds to the caller duty of
"One host, and the compiled-in engine alone on a live store".

For the span of the call the caller keeps the modes as they stand: the mode of the store directory itself, of
the main file and of each engine file present. A mode that changes inside the call to one that `open` refuses
can be missed by that call; the next `open` refuses such a mode where it is still present when that `open`
reads it, since a clean last close removes the log and the index and the engine can reset the mode of an empty
log or index. `open` reads each mode once, by name, before the engine's open, so a mode that changes after that
read reaches the engine unchecked, in two windows. For a privileged process the engine opens a main file made
0400 writable in that one call, and where the engine creates the log and the index or finds them empty, they
take the main file's mode, 0400. A process that holds the main file read-write when its mode changes keeps
writing through that open file.
