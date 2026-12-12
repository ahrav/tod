# `rusqlite` with the engine compiled in; five crates
Area: SQLite record store

This entry replaces "Four crates, each with its layer", whose table names four crates and no more: the
workspace holds five. `crates/tod-store-sqlite` joins the table with layer `adapter`, `publish = false`, and
the role "the SQLite record store: the store file today, the record store port in a later unit". It depends on
`tod-core` and `rusqlite` alone. Every other line of the replaced entry stands.

`rusqlite` 0.43 (resolved 0.43.0) is declared once, in `[workspace.dependencies]`, with its default features off
and `bundled` on, to give the record store a maintained, safe interface to SQLite; a binding of the engine's
C interface would take far more than a hundred lines and its own `unsafe` code. `cargo tree -p rusqlite -e
normal,build` counts 10 crates under it on the aarch64 host: `bitflags`, `fallible-iterator`,
`fallible-streaming-iterator`, `libsqlite3-sys`, `smallvec`, and the build dependencies `cc`,
`find-msvc-tools`, `shlex`, `pkg-config` and `vcpkg`; `cc`, `find-msvc-tools` and `shlex` were in the graph
already under `blake3`, so the lock file gains 8 crates with `rusqlite` itself. Each is licensed MIT, or MIT
or Apache-2.0 (`rusqlite` and `libsqlite3-sys` are MIT); the compiled-in SQLite source is in the public domain.
`cargo deny check` under the campaign's policy reports advisories, bans, licenses and sources ok, and
`cargo machete` finds no unused dependency.

`bundled` compiles SQLite 3.54.1 into the binary. With the lock file's versions and a build environment
that sets no variable which links a system library or changes the engine's compile flags, every build,
test and bench host runs the same engine version with the same compile options, whatever the host's system
library holds, and the store relies on engine behavior that a test pins: the refusal answers by file length
below and the `STRICT` tables. A test asserts that the linked engine is at least 3.51.3 and is not 3.52.0,
and that the version the engine reports at run time equals the version the build compiled in. 3.51.3 is the
first release of its line that fixes the engine's write-ahead-log reset bug, which can corrupt a database;
3.52.0 was withdrawn. The check compares version numbers alone, so a release of another line that carries
the fix as a backport does not meet it. The build host needs a C compiler, which `blake3` already needs.
The default feature `cache` (a prepared-statement cache) stays off until a measured read needs it. The
crate's tests take the `hooks` feature as a dev-dependency, so a test installs an authorizer on a connection it
hands to `from_connection`; the production build keeps `bundled` alone. The specification's C1 (issue 19)
reads "Tests add its `hooks` feature as a dev-dependency." By the campaign lead's ruling of 2026-12-10, the
tests also take `backup`, a feature that "adds no crate", for one case: the target of an unfinished backup
whose handle is leaked holds a write transaction with autocommit on and no busy statement, and on a store that
every other check admits, only the read of the connection's transaction state refuses it. This entry is the
repository's record of that ruling. The tests take `hooks` and `backup` and no other feature, and a build
without tests keeps `bundled` alone. SQLite requires that a backup's destination connection "is not passed to
any other API (by any thread)" from `sqlite3_backup_init()` until `sqlite3_backup_finish()`; it checks no such
use and reports no error code for it, and says that "the operations may malfunction nevertheless" and that
such use "might also cause a mutex deadlock". The test breaks that requirement on one thread to observe what
the compiled-in engine and `from_connection` do with such a connection, which a caller can still hand to
`from_connection`; a pass makes that use neither safe nor supported. The crate root sets
`#![forbid(unsafe_code)]`, which covers the crate's own code; `rusqlite` and the engine hold the unsafe
code of the binding.
