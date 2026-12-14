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
processes wrote meets no refusal. A copy of a store directory by hard links, made while a log or an index stands
(a handle is open, or a killed process left them), gives each a second link, and `open` then refuses the store
until the copy's names are removed or, where a handle is open, until the last handle's clean close, which removes
the store's own log and index. The way out keeps the stored bytes: while no handle is open, remove the other
name, or put a copy of the linked file, which has one link, at the engine file's name. The next `open` of a store
whose log or index was linked then reads everything the store acknowledged; a journal with one link is refused at
the journal's step, as before.
