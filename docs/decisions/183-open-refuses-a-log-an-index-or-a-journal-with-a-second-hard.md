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

`create` and `open` resolve the store directory once to its canonical path and hand that path to every check by
name of an entry in the directory, to the engine's open, which carries the engine's flag that refuses a symbolic
link in the name, and to the cleanup at a refused handle's close, so the count above is read in the directory the
engine opens; `36-one-host-and-the-compiled-in-engine-alone-on-a-live-store.md` had the checks and the engine each
read the caller's path. Ahead of those checks, `open` behind its read of the directory's own entry and `create`
once it has made the directory, the call reads the metadata of the canonical path and of the caller's path, links
followed, and returns `NotRegularFile` where either names no directory, where their device and inode numbers
differ or where the canonical path names no entry, `open` with no file changed and `create` with the empty
directory it made left in place; where the resolution of the canonical path fails for another cause, the call
answers `Failed` at "resolve the store directory" at once, and where a metadata read of the comparison fails for
another cause, `create` answers the same at once and `open` runs its checks by name, whose refusals keep their
answers, and then answers the same. A metadata read
needs the search bit of the path's ancestors alone and returns at once for an entry of any kind, a named pipe
included, so the rule of `160-the-record-store-syncs-its-directory-at-open-and-quarantines.md` stands: for a sound
store in a directory that the process cannot open for reading, `open` returns the handle quarantined at the
directory's sync, and its reads answer. The comparison covers the directory alone,
at its own moment: an entry that a mount covers in one view of the directory and not in the other is read as the
canonical path shows it, and a directory on the canonical path that is replaced between the comparison and the
engine's open stays the caller's duty, as that entry states it, where the engine's flag refuses a symbolic link
put at one of the path's names and no other replacement.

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

The way out runs while no handle is open and no process retries `open`, and the store stays unopened until it is
done. Before any name is removed or replaced, every name of the linked inode is found by its inode number, its
bytes are copied into a directory only the owner can enter, to a file created with mode 0600 and set to that mode
before its first byte, the copy is read back, synced and its directory synced, and each directory made for the
copy has its entry synced in its parent, up to a directory that stood before; the copy is kept until the store
has opened with its own log verified at the log's name, or with no log where its main file holds every commit.

If a link displaced a log, preserve the main file and every candidate log before changing any name. A later log
can contain only uncommitted frames while the displaced log still holds acknowledged records. Keep the store closed
unless there is evidence that the main file alone, or the main file together with one identified log, contains every
acknowledged commit. Write order and a successful open do not establish this. Restore the verified log, if needed,
before removing any other name of it. Each preserved main file and candidate log is copied as the linked inode is
copied above; a verified log is put back at the log's name as a lone second name is below (the store directory's
handle opened first, a copy under a new name at mode 0600, read back and synced, renamed over the log's name, the
handle synced) before any other name of it is removed; a failed copy, read-back or sync makes no further change,
keeps every copy and keeps the store closed, and where it follows the rename the log's name is read again before
any open. If recovery requires two logs, or the linked inode's owner is unknown, keep the store closed and retain
the copies.

Where the linked inode is the store's own engine file, as a copy of the directory by hard links gives, every name
of the copy is removed. Remove a foreign file's link only if the name still refers to that file, no store handle
wrote through it, and recovery requires no log at that name. Each directory that
lost a name is synced, and a failed removal or sync keeps the store unopened. Where a lone second name of the
store's own engine file must stay, the store directory's handle is opened first, the store's own engine file is
copied under a new name in the store directory at mode 0600, read back and synced, and renamed over the engine
file's name, and that handle is synced. `open` admits an absent or short log and reads the store as of the last
whole commit in it, so a log put in place in another order, or a log of another main file, can lose acknowledged
records; a log or a main file that an outside write cut is damaged in the same way. Each step holds on storage that
keeps a synced file and a synced directory.

A copy of the directory by hard links also shares the main file with the store, and no way out above makes it a
second store: the engine ties a log to its main file by name alone, so an `open` of the copy can pair the copy's
older log with the store's newer main file and checkpoint older pages into it. The copy is not opened, and every
name of it is removed, the main file's included. An independent copy is made from the original store alone, its
main file and its own log read while no handle is open, and the copy's older log goes with no main file; an
original with no log gives a copy with no log. The next `open` of the original store reads everything the store
acknowledged where its own log stands at the log's name and no log of it was replaced, or where its main file holds
every acknowledged commit; a journal with one link is refused at the journal's step, as before.
