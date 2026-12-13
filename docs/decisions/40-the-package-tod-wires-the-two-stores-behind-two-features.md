# The package tod wires the two stores behind two features
Area: Workspace

`tod-core` becomes a dependency of the package `tod`'s library, and the two adapter crates are optional
dependencies behind the features `store-sqlite` (`tod-store-sqlite`) and `blob-fs` (`tod-blob-fs`), both on by
default. The modules `stores` and `footprint`, the bench targets `bytes_per_event` and `hot_bytes` (by
`required-features`) and the tests that use them compile only with both features on; `mix`, the budget table and
`measured_line` need neither. The package's `src/` implements no port. `rusqlite` stands under the package's
`[dev-dependencies]` alone, from the workspace's one declaration, for the test that counts a compartment file's
rows through a connection of its own, so the library runs no statement of its own on a store. The lock file gains
no external package. `cargo tree -p tod -e normal` lists 24 packages under `tod` on the aarch64 build host: the
three workspace crates `tod-core`, `tod-store-sqlite` and `tod-blob-fs` and the 21 external packages those crates
already bring, whose counts and licenses for `rusqlite` and the graph under it stand in "`rusqlite` with the
engine compiled in; five crates" and "`tod-blob-fs`; six crates". `cargo deny check` reports advisories, bans, licenses and sources ok at the head; the
unpublished workspace crates carry no license of their own, and the check judges the external packages below
them. The test-only edge to `rusqlite` adds no package to that graph.

`stores::create(root)` and `stores::open(root)` each return the two handles or the module's own error, which holds
an adapter's error or the wiring's refusal. Each resolves `root` to an absolute path once and uses that path for
every step, so a change of the working directory during the call pairs no handles of two roots. The record store
stands in `records` and the blob store in `blobs` under the root. `create` makes the root with mode 0700 where it
is absent and syncs the directory that holds the root before it makes either store, so the root's entry is
durable; the caller keeps every higher directory durable. Both refuse a root that is a link, another file or a
directory with a group or other write bit (`Root`). `create` makes the blob store with `Full` and passes the
record store the system clock that its crate exports. A root that holds exactly one of the two stores is refused
by both functions with `OneOfTwo`, so the wiring never starts one store empty beside the other's data. `open`
creates neither store and refuses a blob store whose marker names a mode other than `Full` with `NotFull`. The
caller keeps the root and every directory above it in place and writable by its owner alone until both handles
are dropped, since each adapter's handle keeps its path and resolves it again at each call. `stores::remove`
checks that the root and both store directories, where present, are directories and no links, removes the files
the two stores make by name, then the directories, and fails on a name it did not expect, so a bench or a test
removes its scratch directory with no walk and no recursive removal. Each bench and each on-disk case holds an
exclusive lock on a file beside its directory for its whole run, so two runs of one name fail fast rather than
remove each other's files.
