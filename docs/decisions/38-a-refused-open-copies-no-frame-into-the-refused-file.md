# A refused open copies no frame into the refused file
Area: Local blob store

This entry replaces the release of the close checkpoint where the log reads absent or empty, of "A refused lazy
open keeps the compartment's file and its log", since a seat of the decision panel held the decline of the
first delta round's C64: a peer's commit after that read could still be folded into the refused file at the
close. Every refused connection, of the lazy open and of `adopt`, keeps its close checkpoint held, so its close
copies no frame into the file. Before its first read, the open reads whether a log, an index or a journal
stands beside the file; where none does, the refusal interrupts the connection and gives its close checkpoint
back. The interrupt stays set until a statement starts, and none runs before the close, so the close's
checkpoint stops before it copies a frame's first page: where frames wait in the log, the checkpoint fails and
the close keeps the log and its index, and where none wait and the close is the file's last, which the engine
learns from a lock on the file that no other connection holds, the engine removes both, except on an adopted
connection whose caller set the engine's persistent log (`SQLITE_FCNTL_PERSIST_WAL`), whose close leaves the
log and index the open made (the ninth delta round's C4), and on a connection the engine opened read-only,
whose close leaves the log and index its first read made before the write check refused it (the tenth delta
round's C8). A refused open beside no engine file, on a connection that writes and holds no persistent log,
thus leaves the root's listing as it found it, and one beside a log or index leaves them as they
were. The lead's ruling named a removal by name of an empty log or index; the engine sets the index at 3 bytes
or more when it opens it, and an unlink by name of a log or index that a peer holds open splits that peer from
later openers, so the removal is the engine's own, under its lock. The behaviour rests on the bundled engine's
checkpoint, which reads the interrupt before each page it copies. The unit case
`a_released_close_copies_no_frame_and_removes_only_an_idle_log` commits a peer's frames after the refused
connection read the file and finds the file's bytes and the log unchanged after the close, with a control close
that folds them, and `refused_compartment_files` compares the root's listing after each refused `adopt` and
`get`.
