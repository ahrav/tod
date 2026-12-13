# The package tod wires the two stores behind two features
Area: Workspace

`tod-core` becomes a dependency of the package `tod`'s library, and the two adapter crates are optional
dependencies behind the features `store-sqlite` (`tod-store-sqlite`) and `blob-fs` (`tod-blob-fs`), both on by
default. The modules `stores` and `footprint`, the bench targets `bytes_per_event` and `hot_bytes` (by
`required-features`) and the tests that use them compile only with both features on; `mix`, the budget table and
`measured_line` need neither. The package's `src/` implements no port. `rusqlite` stands under the package's
`[dev-dependencies]` alone, from the workspace's one declaration, for the test that counts a compartment file's
rows through a connection of its own, so the library runs no statement of its own on a store. The lock file gains
no external package.

`stores::create(root)` and `stores::open(root)` each return the two handles or the module's own error, which holds
an adapter's error or the wiring's refusal. The record store stands in `records` and the blob store in `blobs`
under the root. `create` makes the root with mode 0700 where it is absent, makes the blob store with `Full` and
passes the record store the system clock that its crate exports. A root that holds exactly one of the two stores
is refused by both functions with `OneOfTwo`, so the wiring never starts one store empty beside the other's data.
`open` creates neither store and refuses a blob store whose marker names a mode other than `Full` with `NotFull`.
`stores::remove` removes the files the two stores make by name, then the directories, and fails on a name it did
not expect, so a bench or a test removes its scratch directory with no walk and no recursive removal.
