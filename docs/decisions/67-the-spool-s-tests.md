# The spool's tests
Area: Intake spool

The kill harness is one file, `tests/support/kill.rs`, written new after the record store's harness, whose file
imports that store's clock type and scratch module. It and `tests/support/scratch.rs`, which takes its parent
directory as an argument, depend on `std` alone and allow dead code, because the package `tod` includes both
by path for the hand-over's kill case. In the spool crate the one kill site is the return of `append` or of
`ack`, after the child's report. The unit tests' scratch parent is `target/tmp` under the workspace, since
Cargo sets `CARGO_TARGET_TMPDIR` for integration tests alone. The umask case stands in `tests/umask.rs`, apart
from the graded filters, because it needs a child process told its role and the crate's `src/` reads no
environment variable.

A unit test places a peer's commit between two statements of one call through an authorizer on the
connection it hands to the private constructor: the engine runs the authorizer as it prepares each statement.
The cases for `read`'s one snapshot and for `ack`'s second read under its write lock use it. With the
write-ahead log a reader waits for no lock, so the case for a busy lock in a read moves its file to a rollback
journal, where a writer's exclusive lock stops a read. The cases for a base and a source row outside the
layout's rules replace the two tables with ones that carry no CHECK constraint. `tests/relative.rs` creates
and opens a spool by the one-name relative path `file:spool` from a child that sets its own working
directory, since a test process shares its working directory among its threads. `tests/harness.rs` holds the
harness's own rules: a `TOD_SEED` that does not parse fails a case, the draws of a seed are pinned to
SplitMix64's published values so a recorded seed replays its plan, and a draw reaches both ends of its range.
A child acts on its kill role only where `TOD_KILL_PARENT` holds its parent's process id, which
`Child::start` sets, so a test process that inherits the role and directory fails its case instead of
exiting 0 at the end of its standard input; `tests/harness.rs` pins that rule.
Both files stand apart from the graded filters.

Each scratch case owns its tree under a stable parent. When recording a name and again before removing it,
the harness checks that every existing ancestor inside the case is a directory rather than a symlink. Workers
must stop before teardown: pathname validation and removal are separate filesystem operations.

The workspace leaves SQLite's process-wide shared cache off. The adapter explicitly selects a private cache;
the suite does not call unsafe FFI to change the process default for a mutation check. Two
unit tests call private functions for an answer that `open`'s own checks of the names give first: `connect` on a
link to a spool file, which the engine refuses with code 1550, and `sync_dir` on an absent directory.
