# A refused commit or put enters no mutex of the engine on the case's thread
Area: SQLite record store

Decision 6 of the specification has every later commit on a quarantined handle return `Unavailable` without an
engine call, and the blob store's form has every later put, into any compartment, do the same. The cases count a
progress handler's callbacks across each refused commit or put, and an engine call such as
`sqlite3_get_autocommit`, the read of the connection's transaction state, fires none. The bundled engine enters the
connection's mutex in that read and in every prepare and step, where the connection was opened with a mutex.

The module `crates/tod-store-sqlite/tests/acceptance/engine_mutex.rs` counts the calling thread's calls to the
engine's `xMutexEnter` method. A function that the loader runs ahead of `main`, through a pointer in the ELF section
`.init_array`, starts the engine and shuts it down so that the engine's configuration holds its own mutex methods,
reads them with `SQLITE_CONFIG_GETMUTEX`, keeps them for the life of the process, and sets with
`SQLITE_CONFIG_MUTEX` a copy whose enter method adds one to a thread-local count and calls the engine's own. The
cases of one test binary run on threads of their own and any of them may start the engine first, so the installer
runs ahead of `main`. The record store's acceptance target mounts the module, and the blob store's acceptance target
mounts the same file by a path line. The module holds the only unsafe lines of the change, each with its reason;
the crates' `src/` forbid unsafe code.

`quarantines_failed_writer` opens the connection it hands to the store with `SQLITE_OPEN_FULL_MUTEX`; the blob
store's three quarantine cases adopt connections opened with the engine's default threading mode, which gives each
connection a mutex. As a control ahead of the first refusal, each case asserts that the count rises across a read of
the transaction state of each counted connection, beside the landed control that the same read fires no progress
callback. Across every refused commit (the refusal helper, ahead of the handle's reads and behind them, and the
damaged reader's next commit) and every refused put of both loops, the case asserts that the count is unchanged,
beside the landed assertion on the progress callbacks.

What the count holds: across a refused commit or put, the case's thread entered no mutex of the engine, which
covers every engine function that enters the connection's mutex on the handle's connection. The control fails by
name where a later engine leaves the mutex out of the read of the transaction state, and where the installer did
not run. The count does not see a function that enters no mutex (the engine's interrupt and its reader are two),
nor engine work on another thread, nor a connection that a refusal path would open anew without a mutex and without
touching a file.

The installer and the count stand under `cfg(target_os = "linux")`, and so does the control's assertion. On every
other target `entries()` returns `None`, and each of the four cases runs `engine_count!`, the arm `engine-count` of
`244-an-arm-the-host-cannot-run-fails-its-case-unless-tod-p1-waiv.md`: where `TOD_P1_WAIVED_ARMS` lists
`engine-count`, the case writes one line, `passed over: <the case's name>: the count of the engine's mutex entries:
the count stands on Linux targets alone`, as one literal in one write, and goes on with its other assertions;
otherwise it fails with a message that names the variable, the key and the arm. The acceptance targets of both
crates build on every target they built on before, and no target passes the check over in silence.

A count inside the store of its own reaches of the connection would change production code, add a public item and
rest on the adapter's own word; a link-time wrap of one engine function needs a build script, a wrapper in every test
target of the crate and a list of functions kept by hand. The count of the thread needs no raw handle of the
connection, and the cases call the store on their own thread, so a case that runs beside it cannot move it.
