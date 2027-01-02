# The scratch helper takes single names and checks each directory before it goes in
Area: SQLite record store

This entry replaces the teardown sentences of "The tests' scratch directories are new, and teardown removes what
the case made by name", whose promise that teardown follows no link held for the last component of each removal
alone: a case or store directory replaced by a link sent the unlinks into the link's target, and a recorded path
could be absolute or lie outside the case. Each call of `tests/scratch/mod.rs` that records an entry for teardown
takes a single name: one normal component, with no separator, no parent or current component and no root. A
store or directory is recorded inside the case's own directory or inside a directory the case recorded before,
and the helper joins the name to that directory's path. A name that fails the check fails the case with the path.

Teardown starts at the case's directory and goes one level in at a time. Before it touches an entry inside a
directory, it reads that directory's metadata with `symlink_metadata`, which follows no link, and requires a
directory; the case's directory must also keep the device and inode that `Scratch::new` found. Inside a directory
that passes, it unlinks each recorded file by its name and removes each recorded directory inside it the same
way, the last recorded first, and removes the directory itself with `remove_dir`. A recorded entry that never came
to stand is passed over; an entry that stands as no directory where the case recorded one fails the case with the
path. The check and the removal are separate calls, so the guarantee covers each directory as it stood at its
check. The unit tests of `src/` and the transactions cases keep the `Scratch` that `fresh` made until `remove`
ends the case, so no teardown rebuilds a case from a path. The cases of `tests::teardown` plant a link at a
recorded store directory, at a recorded directory above it and at the case's directory, each beside an outside
sentinel store file, and show that teardown fails with the path and the sentinel stands; they also show that a
name of more than one component fails the case.
