# The engine files stand at 0600 whatever the umask
Area: Local blob store

This entry replaces the two limits of "Two named limits of the owner-only modes" for the blob store, since two
seats of the decision panel held the declines of the second delta round's C28 and C29: a precondition on the
umask narrows C7 of the package 1 specification, "A store directory has mode 0700 and each file in it 0600,
whatever the process's umask." The bundled engine opens a log or index with the create flag and the main
file's mode, 0600, and right after, where the file is empty and its mode differs, sets the mode through its
handle; a umask or a default access list on the root can only take bits from the requested 0600. Before the
engine opens a compartment's file, the lazy open, after every other check of the file and its engine files
passed, takes an empty log or index of one link whose mode lacks an owner bit and holds no group or other bit,
reads its metadata a second time, compares the device, the inode, one link and zero length with the first
read, and sets 0600 by path; a file that meanwhile holds bytes at a mode other than 0600, or another file at the
name, is refused, and a name that vanished between the two reads passes, since the engine creates it again. The
repair opens no descriptor on the file: closing any descriptor of a file releases every POSIX lock the process
holds on it, and the engine holds the locks of the log on the index, so an open and a close there by one handle
would drop the locks of another handle's connection in the same process, and another process could then take
the writer's lock or rebuild the live index. This replaces the repair through a handle that the fourth delta
round's fixes made (the fifth delta round's C1); the change by path needs no read or write permission, so an
empty file at 0000 is repaired too (its C4).
So a process killed between the engine's create and its mode change leaves no file that fails later opens, and
a reopen after a cut creation works. A log or index that holds bytes at a mode without the owner's write bit is
still `Unsupported`, and one with a group or other bit still `ModeBits`, so the changed mode never meets a
file the engine wrote. Two effects remain, and the crate's documentation states them. Between the engine's
create and its mode change, another connection's open of the compartment can fail as `Unavailable`, and a
retry succeeds; a kill there leaves an empty file that the next open repairs. A default access list's named
entries stay on a file, with no permission: setting 0600 sets the access list's mask to the empty group bits.
The store makes no engine file ahead of the engine, since the engine's own create and mode change through its
handle are the same two steps. `modes_are_owner_only` runs children under the umasks 0277 and 0477 that
create, write, reopen and write again, and finds the root at 0700 and every file at 0600;
`refused_compartment_files` plants empty logs and indexes at 0400, 0200 and 0000, which the store brings to
0600 and opens, and ones that hold bytes at 0400, which it refuses. In `src/tests.rs`,
`the_repair_of_a_mode_keeps_the_locks_a_handle_holds_on_the_index` runs the repair while a second handle of
the same process holds the writer's lock through the index, and a peer process finds that lock busy before
the handle commits; `the_repair_of_a_mode_sets_0600_by_path_and_checks_the_file` repairs files at 0000, 0200
and 0400 and passes a vanished name, and refuses bytes at 0400, a replaced file and a second link.
