# The root's namespace and the engine files that travel together
Area: Local blob store

The handle keeps the root's path and resolves it again at each call, and it checks a compartment's file and
its engine files by name before the engine opens the same names. The caller therefore keeps the root and its
ancestors in place, writable by the owner alone, for each call and for the life of a handle, and lets
processes of this binary alone create or replace entries in the root, as the record store asks of its
directory; the crate's documentation states it. A connection handed to `adopt` is checked by the inode number
alone, so the caller also keeps the root, its ancestors, the compartment's file and its engine files in place,
with no mount over any of them, from that connection's open until `adopt` returns. A compartment's file and its log are one unit: the engine ties
a log to its database by nothing but its name, so a log copied beside another compartment's file of the same
page size can replay that compartment's rows under the wrong name. The layout is fixed verbatim by the ticket
and carries no per-row compartment, so the adapter does not detect such a pairing. A copy or restore moves a
compartment's file together with any log beside it, both from one snapshot, since two files copied one after
the other while they change are no consistent pair: the copy is one atomic snapshot of the root, or no
connection of any process is open on the file across both copy steps, from before the file's first byte is
read until the log or its absence has been read, since a checkpoint, the last close of a connection that only
read included, changes both files (the fourth delta round's C24). The copy leaves the log out only where no
log stood beside the file across both steps. A restore goes into a new directory, so that no log, index or
journal of an earlier store stands at the destination, since the engine replays any log it finds under a
file's name (C23). Before a store at the full sync level uses the restored files, the restore syncs each file
it placed, the marker, each compartment's file and any log beside it, and then the root, since the first put
of a handle syncs the root and the log alone, and a repeat acknowledges a row it finds in the file with no
sync of that file (C25); the entry that names the new root is the caller's, as "Two durability modes" states
for the path down to the root. A close leaves the log in
place where it is not the file's last, where its connection keeps the checkpoint on close off, which `adopt`
keeps from the caller, and where a refused connection closes with frames in its log (the third delta round's
C27).
