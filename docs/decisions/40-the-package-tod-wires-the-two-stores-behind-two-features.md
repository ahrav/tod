# The package tod wires the two stores behind two features
Area: Workspace

`tod-core` becomes a dependency of the package `tod`'s library, and the two adapter crates are optional
dependencies behind the features `store-sqlite` (`tod-store-sqlite`) and `blob-fs` (`tod-blob-fs`), both on by
default. The modules `stores` and `footprint`, the bench targets `bytes_per_event` and `hot_bytes` (by
`required-features`) and the tests that use them compile only with both features on; `mix`, the budget table and
`measured_line` need neither. The package's `src/` implements no port. `rusqlite` stands under the package's
`[dev-dependencies]` alone, from the workspace's one declaration, for the test that counts a compartment file's
rows through a connection of its own, so the library runs no statement of its own on a store. The lock file gains
no external package. Counted with `cargo tree -p <crate> -e normal` on the aarch64 build host, distinct packages
below each crate and the crate itself left out: `tod-core` has 15, and `tod-store-sqlite` and `tod-blob-fs` have
22 each (`tod-core`'s 15 among them), and `tod -e normal` has 24, so the two adapters together add the
`rusqlite` graph and nothing beside it. These counts use the normal edges alone, where decision 36 counts
`rusqlite` with `-e normal,build`. `cargo deny check` reports advisories, bans, licenses and sources ok at the
head; the unpublished workspace crates carry no license of their own, and the check judges the external packages
below them. The test-only edge to `rusqlite` adds no package to the normal graph.

`stores::create(root)` and `stores::open(root)` each return the two handles or the module's own error, which holds
an adapter's error or the wiring's refusal. Each resolves `root` to an absolute path once and uses that path for
every step, so a change of the working directory during the call pairs no handles of two roots. The record store
stands in `records` and the blob store in `blobs` under the root. Both refuse a root that is a link, another file
or a directory with a group or other write bit (`Root`); the check covers the root's own mode, and the caller
answers for its owner and its ancestors. `create` makes the root with mode 0700 where it is absent; then it reads
the name with no link followed and requires a directory; where that read shows mode 0700 it keeps the root as it
stands, and for another mode (a umask that takes an owner bit) it sets mode 0700 by path and reads the name again
for the same device and inode and a directory. That the directory it finds at the name is
the one it made rests on the caller's duty below, which keeps the root's parent in place and writable by its owner
alone; where the first read finds a regular file or a link, `create` returns `Root(NotADirectory)` and sets no
mode. It refuses a root that holds one store with `OneOfTwo` and a root that holds both with `Records(PathExists)`,
and then syncs the directory that holds the root, opened as the root's `..`, before it makes either store. On a
filesystem and a device that honor directory syncs, that makes the root's
own entry durable; the caller keeps every higher directory durable. The sync goes through a function that `create`
passes as `File::sync_all`, so the unit case `create_stops_at_a_failed_sync_of_the_roots_parent` passes one that
records its handle and fails: it requires `Root(PermissionDenied)`, no store under the root, and the handle of the
directory that holds the root, read before either store, for a plain root and for a root spelled `anchor/..`. The
case holds the barrier's target, order and error, which no reading of the disk shows. The descriptor of the
directory that holds the root closes behind its sync, before either store is made: the unit case
`the_roots_parent_is_closed_before_either_store_is_made` runs alone in a child process, where each open takes the
lowest free descriptor number, and requires the record store's file to hold that descriptor's number after
`create`. `create` makes the blob store with `Full` and
passes the record store the system clock that its crate exports. A root that holds exactly one of the two stores
is refused by both functions with `OneOfTwo`, so the wiring never starts one store empty beside the other's data;
the case `stores_create_and_open_both_and_refuse_one_of_two` reads every file of the lone store with its bytes, a
blob store's marker and a compartment's file or a record store's files, and requires the same behind each refused
call, the footprint's refusal and a last `open` included.
`open` creates neither store, runs no sync of its own and refuses a blob store whose marker names a mode other
than `Full` with `NotFull`; for a root it installed, moved, renamed or restored, the caller makes the root's entry,
the `records` and `blobs` entries and every higher directory it changed durable before it calls `open`, as the
blob store's order for callers states for its own root.

The caller keeps the root, `root/records`, `root/blobs` and every directory above them in place and writable by its
owner alone, and lets only this binary's processes create or replace entries in the two store directories, from
the call of `create` or `open` until both handles are dropped: the blob handle resolves a compartment's path at
the compartment's first use and first put, both engines open their log and index files by name, and the record
handle keeps its open connection, so a replaced directory splits the pair without an error at the next call.

`stores::remove` checks that the root and both store directories, where present, are directories, no links, and
free of group and other write bits, then removes the files the two stores make by name, then the directories, and
fails on a name it did not expect, so a bench or a test removes its scratch directory with no walk and no recursive
removal. Each check covers its path as it stands at the check. `remove` takes no lock: the caller has dropped every
handle on either store, in every process, and keeps other processes off the tree until `remove` returns. The call
is not all or nothing: a store directory that holds an unexpected name fails at its removal after the named files
before it are gone. `stores::claim(dir)` takes an exclusive lock on the file `<dir>.lock` beside `dir` without
waiting, creating the file with mode 0600 or opening an existing regular file after it checks that the file it
opened is the one the name holds; each bench and each on-disk case holds that lock for its whole run, so two runs
of one name fail fast rather than remove each other's files. The lock excludes only runs that take it.
