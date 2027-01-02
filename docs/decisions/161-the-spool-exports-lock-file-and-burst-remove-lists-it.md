# The spool exports LOCK_FILE and burst::remove lists it
Area: Intake spool

`create` makes `spool.lock` in each spool directory it makes, as
`161-an-opener-holds-spool-lock-for-the-length-of-open.md` has it, so a caller that removes such a directory by
name lists that name beside `spool.db` and the engine's three names. The spool crate exports the name as the
public constant `LOCK_FILE`, with the value `spool.lock`, beside `FILE_NAME`. `create` and `open` join the
constant to the directory's path as they did while it was private, and no other item of the crate's surface
changes.

Ticket 161 owns the set of files a spool directory holds, and ticket 69's burst driver follows it. On the tree
that holds both tickets, `burst::remove` without the name left `spool.lock` in place, its removal of the
directory `spool` failed with `DirectoryNotEmpty`, and 13 cases of `crates/tod/tests/burst.rs` failed.

This replaces, in `69-burst-intake-and-oldest-pending-age-are-measured-the-budget.md`, the list of the first of
the three calls of `burst::remove` and the indices that follow from it. The first `Scratch::remove` lists the
spool's file at index 0, its engine names at 1 to 3, the record store's file at 4, the blob store's marker at 5,
the spool's lock file at 6 and then the directory `spool` at 7. A refused `spool` reads `Named(7)` where that
entry has `Named(6)`. The lock file stands last among the listed files: the labels `Named(0)` to `Named(5)` keep
their names, and the call unlinks `spool.lock` after `spool.db`, where `create` makes `spool.lock` first. Every
other sentence of that entry stands: the read of each directory above a listed name before the first unlink, the
labels `Root`, `Run` and `Above`, a listed name that is absent below the run directory as no error, and the
second and third calls.

The cases follow in the same commit. In `crates/tod/tests/burst.rs` the helper `unfill` lists the lock file
with the spool's other names, the two lists of a kept run's files hold it, and the place of the directory
`spool` is `Named(7)`. `Case::names` of `crates/tod/tests/p2/shared.rs` takes `LOCK_FILE` where it held the
literal. The recovery driver, the footprint and the stores' wiring of the package `tod` list no file of a spool
directory, so each stands as it was.
