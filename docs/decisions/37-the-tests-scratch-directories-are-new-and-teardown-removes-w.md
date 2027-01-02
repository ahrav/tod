# The tests' scratch directories are new, and teardown removes what the case made by name
Area: SQLite record store

By the lead's ruling of 2026-12-10 this entry replaces the ticket's line "One directory for each case and seed
under `CARGO_TARGET_TMPDIR`, removed before use and after success", and the mount and link guard that the review
rounds added to its removal before use. A guard that detects mounts and links must be reviewed for every form it
misses, so the tests take a form that needs none. Each case that the record store's unit adds or changes and that
makes a scratch directory makes a new one through `Scratch::new` of `tests/scratch/mod.rs`, which the unit tests
of `src/` share by its path: the name joins the case's name (and seed, for the acceptance cases), the process id,
the time in nanoseconds and a count of the process's cases, and the directory is made, requesting mode 0700, by a
call that fails where the name exists, so nothing is removed before use. A child process of an acceptance case
receives the case's directory on its own command beside its role. The case records by name each directory and
store directory it or `create` makes, and the store file and the engine's three files that can stand in a store
directory. Teardown, after the case's checks pass, unlinks each recorded file, removes each recorded directory,
the last recorded first, and then the case's own directory, each with `remove_dir`, which removes an empty
directory alone. It reads no directory, follows no link, changes no mode and calls no recursive removal. A
recorded entry that never came to stand is passed over; any other failure fails the case with the path, so an
entry the case did not make keeps its directory and fails the teardown by name. A case that fails leaves its
directory in place. The listings that read a closed store's files require each entry to be a regular file before
reading it.
