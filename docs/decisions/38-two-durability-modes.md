# Two durability modes
Area: Local blob store

The marker fixes the mode at `create`, and `durability()` gives it back, which the wiring of a later unit reads.
`Full` sets `synchronous=FULL` on every connection of the handle: the engine syncs the log at each commit, one
log sync for each new payload, beside the header syncs of a log restart and the syncs of each checkpoint. The
promise of a durable put rests on a local journaling filesystem whose file and directory syncs and device
flushes are honoured, and on storage whose writes are powersafe: the engine opens its log with its
powersafe-overwrite default, under which it assumes that a power loss during a write changes no byte outside the
bytes written and pads no log frame to a sector boundary. The promise needs the path down to the root durable
before the store is used: the caller makes durable the entries that name the root's parent and every directory
above it, the ancestors it made, renamed or linked among them, and the root's own entry too where it installed
a store and passes it to `open`, since `create` syncs the root's parent and the root, and `open` runs no sync
(the fourth delta round's C12, which the second and third delta rounds raised as C32 and C22). In both modes,
a restore copies one snapshot of the root into a new directory, places the marker last, so that a restore
cut off before the marker leaves a root that `open` refuses, and closes every descriptor it opened on a
restored file before any connection opens that file (the ninth delta round's C3). Under `Full` the restore
first syncs each
compartment's file and any log beside it, and the root; then it writes the marker under a private name and
syncs it, renames it to `LAYOUT` last and syncs the root again; it leaves no marker where a sync failed before
the rename; and every sync
succeeds before any connection opens a restored file, by `open`, by `adopt` or by any other program, and a
destination whose last root sync failed is not used (the tenth delta round's C2), as "A
restore places the marker last, behind the syncs" states. The crate's documentation states both parts beside
the path sentence, and `open` and `adopt` point to them; the syncs alone are a duty of `Full` (the fifth delta
round's C5, split by the sixth delta round's C6, with its C2 and C3, and ordered by the seventh delta round's
C1). The crate's tests kill processes, and a kill leaves the page cache in place, so they
observe no power loss, no missing sync and no damage beside a write. Before a handle's first put into a compartment returns, the handle
syncs the root and then, under `Full` alone, the compartment's log through a descriptor of its own, so a row that recovery of a
killed writer's log made visible, and that no sync covered, rests on a completed sync before a repeat
acknowledges it while it stands in the log; a failed sync there quarantines. The log is the one engine file the adapter opens beside the
engine, since the engine holds its locks on the database file and the shared-memory index, and closing any
descriptor of a file releases every POSIX lock the process holds on it; the repair of a log's or an index's
mode at open works by path, as "The engine files stand at 0600 whatever the umask" states. Beyond those
conditions three limits stay, and the crate's documentation states each beside the order for callers. First,
where an earlier sync of that log failed, the kernel can have marked its pages clean, and a new sync then
covers nothing; a checkpoint that rewrites the recovered frames would take a write lock on every first repeat.
Second, a checkpoint pass that ends before the log's live end, because it stopped at a reader's mark or
because another connection committed while it ran, advances the log's backfill mark with no sync of the
compartment's file; where writeback of that pass's pages then failed, as a later failed sync of the file
reports, the kernel can have marked them clean: a later checkpoint copies only the frames past that mark, and
the engine then reuses the log, so those pages never reach the disk (the second delta round's C35, widened to
a pass a writer overtook by the third delta round's C21). The adapter observes no result of the engine's automatic checkpoint and runs none of its own, since
issue 38 has `adopt` set no checkpoint pragma and an adopted connection keeps its checkpoint settings. Third, a
write or a checkpoint made through a connection before its adoption at a lower `synchronous` level can leave
rows in the compartment's file that no sync covers; that is the caller's duty, since `adopt` takes a connection
configured and unused (the second delta round's C34). The promise also needs every connection that writes or
checkpoints a compartment's file to run at the store's `synchronous` level: a peer that no handle holds, lazy or
adopted handles of other processes, and the checkpoint at the last close of a connection that only read, since
the engine checkpoints and removes the log at that close; a write or a checkpoint at a lower level can leave
acknowledged rows, those of earlier puts included, in pages that no sync covers (the third delta round's C20).
Configuration before `adopt`, such as the cache size, a busy timeout, hooks and limits, stays the caller's. The
crate's tests kill processes and observe none of the three limits and not this condition. `NoSync` skips
the log sync, since it promises nothing after a power loss, and sets `synchronous=NORMAL`, under which the engine syncs at checkpoints and when the
log starts or restarts, and skips the sync at each commit; it exists for a bench of single puts, and the wiring of the package 1 specification's decision 11 refuses a store that is not `Full`.
Each connection's setting is set and read back when its compartment's file opens. Under `NoSync` an
acknowledged put survives a process kill and can be lost to an operating system crash or a power loss, so the
order for callers holds under `Full` alone.
