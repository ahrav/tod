# A refused commit or put enters no mutex of the engine on the case's thread
Area: SQLite record store

Decision 6 of the specification has every later commit on a quarantined handle return `Unavailable` without an
engine call, and the blob store's form has every later put, into any compartment, do the same. The cases count a
progress handler's callbacks across each refused commit or put, and an engine call such as
`sqlite3_get_autocommit`, the read of the connection's transaction state, fires none. The bundled engine enters the
connection's mutex in that read and in every prepare and step, where the connection was opened with a mutex.

The module `crates/tod-store-sqlite/tests/acceptance/engine_mutex.rs`, which both stores' acceptance targets mount,
counts the calling thread's calls to the engine's `xMutexEnter`: an installer in `.init_array` replaces that
method ahead of `main`, since the cases of one test binary run on threads of their own and any of them may start
the engine first. The module holds the change's only unsafe lines, each with its reason.

The installer needs the engine to itself from its first configuration call to its last. Beside it, the
`.init_array` of both acceptance binaries holds the entries of the C runtime, of the compiler's builtins and of the
standard library's capture of the arguments, as `readelf -x .init_array` and the symbol table of each binary show,
and none of them starts a thread or calls the engine; the dependency trees of both crates hold no crate that
registers a constructor. A later constructor that reaches the engine ahead of `main` breaks that condition.

`quarantines_failed_writer` opens the connection it hands to the store, and the blob store's three quarantine
cases open the two connections they adopt, with `SQLITE_OPEN_FULL_MUTEX`. Ahead of the first refusal each case
asserts, as a control, that the count rises across a read of the transaction state of each counted connection; in
the record store's case the landed control that the same read fires no progress callback stands beside it. Across
every refused commit of the record store's case the count is unchanged: the refusal helper, ahead of the handle's
reads and behind them, and the damaged reader assert it beside the landed assertion on the progress callbacks, and
the damaged scan's reader, which keeps no probe, asserts it beside the refusal's result. Across every refused put
of both loops of the blob store's cases the count is unchanged, beside the landed assertion on the progress
callbacks. Those puts name four compartments: the two adopted ones, one without a file, and one whose file the
handle opens only behind both loops, where a get from it raises the count; so the count sees a refused put that
opens a compartment's file.

What the count holds: across a refused commit or put, the case's thread made no call to the engine's
`xMutexEnter`. That covers every engine function that enters the connection's mutex on a counted connection, and
every allocation and free through the engine's general allocator on the thread, since this build keeps the
engine's memory statistics (its default) under a mutex; so a connection that a refusal path opens anew counts too,
since its open allocates through the general allocator. The control fails by name where a later engine leaves the
mutex out of the read of the transaction state, and where the installer did not run. The count does not see an
engine call that enters no mutex through `xMutexEnter` and allocates nothing through the general allocator: the
engine's interrupt and its reader, the read of the transaction state on a connection without a mutex, work that a
connection without a mutex serves from its lookaside slots, and a mutex taken through `xMutexTry`, which the count
leaves out. Nor does it see engine work on another thread.

The installer and the count stand under `cfg(target_os = "linux")`. On every other target `entries()` returns
`None`, the control passes the count over, and `engine_count!`, which each of the four cases runs, takes the arm
`engine-count` of `244-an-arm-the-host-cannot-run-fails-its-case-unless-tod-p1-waiv.md` wherever `entries()`
returns `None`: where `TOD_P1_WAIVED_ARMS` lists `engine-count`, the case writes one line, `passed over: <the
case's name>: the count of the engine's mutex entries: the count stands on Linux targets alone`, as one literal in
one write, and goes on with its other assertions; otherwise it fails with a message that names the variable, the
key and the arm. The acceptance targets of both crates build on every target they built on before, and no target
passes the check over in silence.

A count inside the store of its own reaches of the connection would change production code and rest on the
adapter's own word; a link-time wrap of one engine function needs a build script, a wrapper in every test target
and a list of functions kept by hand. The count of the thread needs no raw handle of the connection, and the cases
call the store on their own thread, so a case that runs beside it cannot move it.
