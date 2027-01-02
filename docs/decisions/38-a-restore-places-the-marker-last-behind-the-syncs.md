# A restore places the marker last, behind the syncs
Area: Local blob store

This entry replaces the restore rule of "The root's namespace and the engine files that travel together", the
sentence that begins "Before a store at the full sync level uses the restored files", which listed the marker
first among the syncs and bounded them by the store's use of the files alone (the seventh delta round's C1 and
C2). A marker placed before the syncs of the files it covers can stand after a power loss over a compartment's
file, a log or a root entry that no sync covered, and `open` reads the marker alone, so `get` could answer
none for a payload that a committed record names. Every other line of the replaced entry stands: one snapshot,
a compartment's file moved with any log beside it, and a new directory.

In both modes a restore copies one snapshot of the root into a new directory and places the marker last, so
that a restore cut off before the marker leaves a root that `open` refuses. Under the full sync level the
restore first syncs each compartment's file it placed, any log beside it, and the root; then it writes the
marker under a private name and syncs it, renames it to `LAYOUT` last and syncs the root again, as `create`
publishes its own marker from a private name, so that a marker a power loss leaves rests on synced files,
logs, entries and marker bytes. The restore leaves no marker where a sync failed before the rename (the eighth
delta round's C1; the text before placed the marker and then synced it, and promised no marker for any failed
sync). A failed sync of the root after the rename is a failed restore that leaves a marker `open` accepts, and
a power loss can erase the rename (the ninth delta round's C1), so a destination whose last root sync failed
is not used. Every sync succeeds, and the restore closes its descriptors of the restored files, before any connection of any
program opens a restored file, by `open`, by `adopt` or otherwise, a connection the caller opens and
configures before `adopt` included, since closing a descriptor of a file releases every POSIX lock the process
holds on it. The first put of a handle syncs the root and the log alone, and a repeat acknowledges a row it
finds in the file with no sync of that file (C25 of the fourth delta round), so the restore's syncs are what
cover the restored rows. Under `NoSync` the restore runs no sync. The entry that names the new root is the
caller's, as "Two durability modes" states for the path down to the root. The crate's documentation states the
order, and `open` and `adopt` point to it.
