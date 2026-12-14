# `open` refuses a log, an index or a journal with a second hard link
Area: SQLite record store

This adds one check to the first group of checks of
`36-create-apart-from-open-the-check-order-one-reason-for-a-dama.md`, the checks that `open` runs by itself
before the engine opens the file. For each engine file's name in turn (the log, its shared-memory index, the
rollback journal), `open` reads the entry's metadata with no link followed and reads the link count from that
metadata where it judges the kind: a regular file with more than one hard link is refused as `NotRegularFile`,
the answer that an engine file of another kind gets at that point. The refusal stands ahead of the mode check and
ahead of the call's first engine call, so a refused `open` opens no connection and changes no file. The engine
writes the log and the index through their names, and the first connection to a quiescent store truncates the
index, so a second link at either name would hand a file outside the store directory to the engine. A linked
journal is refused here, as `NotRegularFile`, where it was refused later, as `Failed` at "refuse a rollback
journal beside the store file"; a journal with one link keeps that answer. A read that races the engine's unlink
of the log or the index at another connection's last close reports 0 links, and the check admits that count.

`NotRegularFile` stands for both states because both name an entry at an engine file's name in a state that
neither the store nor the engine leaves there, and a caller acts on both in one way: the store stays unopened and
the directory is put right by hand. A variant of its own, or `Failed` at a step of its own (the nearest form to
the blob store's `Unsupported` at "refuse a linked engine file"), would each add an answer value for a difference
that no caller acts on, so the variant's text and its rustdoc name the cause instead. Either form enters once a
caller must tell the two states apart. The blob store judges the count behind its mode, length, journal and
write-bit refusals; here the count is judged where the kind is judged, so the loop over the engine files gains
one refusal and no flag.

Neither store and no engine call makes a second link of an engine file, so a store that only this binary's
processes wrote meets no refusal. A second name arises where a file outside the store directory is linked at an
engine file's name, or where the store directory is copied by hard links while a log or an index stands (a handle
is open, or a killed process left them). `open` refuses the store while the name of its log, index or journal has
a second link, and the refusal ends once each such name is gone or has one link, which the next `open` reads. The
last handle's close can end it, since the close checkpoint and the engine's unlinks remove the store's own log and
index: a failed checkpoint keeps both, a failed unlink keeps its file, and the close of a connection that came to
`from_connection` with its close checkpoint held or with a persistent log keeps both.

The way out keeps the stored bytes, and each of its steps runs while no handle is open and no process retries
`open`. Where it is unknown whose file the linked inode is, its bytes are first copied to a new file outside the
store directory, so neither removal below loses them. Where it is the store's own engine file, which a copy of the
directory by hard links gives, the way that is safe at every point removes the names outside the store directory,
every name of the copy, which changes no byte of the store. Where another file is linked at the engine file's name,
removing the engine file's name leaves that file whole at its own name; where that link replaced the store's own
log, the frames that log held went with the replaced name, and the store opens as of its main file. Where a name of
the copy must stay, the store directory's handle is opened first; the store's own engine file, the one beside its
main file since the store's last commit, is copied under a new name in the store directory at mode 0600, read back
against it and synced, and renamed over the engine file's name, and that handle is synced. The second name keeps
the original bytes through every step, and on any failure the store stays unopened. `open` admits an absent or
short log and reads the store as of the last whole commit in it, so a log put in place in another order can lose
acknowledged records; the promise below holds on storage that keeps a synced file and a synced directory. A log or
a main file that an outside write truncated, or that a replaced log left part-way through a checkpoint, is a
damaged store and stays outside this way out: the engine's tools can make it open again, and a record that only the
cut bytes held stays lost.

A copy of the directory by hard links also shares the main file with the store, and no way out above makes it a
second store: the engine ties a log to its main file by name alone, so an `open` of the copy can pair the copy's
older log with the store's newer main file and checkpoint older pages into it. The copy is not opened: every name
of it is removed, the main file's included, or an independent copy of the main file and its log is made from one
state while no handle is open. The next `open` of the original store then reads everything the store
acknowledged; a journal with one link is refused at the journal's step, as before.
