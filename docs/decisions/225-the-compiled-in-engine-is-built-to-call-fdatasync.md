# The compiled-in engine is built to call `fdatasync`
Area: Workspace

`.cargo/config.toml` gains one table, `[env]`, with one entry: `LIBSQLITE3_FLAGS = "-DHAVE_FDATASYNC=1"`. The build
script of `libsqlite3-sys`, through which `rusqlite`'s `bundled` feature compiles the engine, reads
`LIBSQLITE3_FLAGS` and passes each `-D` word to the C compiler. With `HAVE_FDATASYNC` defined to a nonzero value, the
engine's Unix layer calls `fdatasync` at each point where it called `fsync`: on Linux every sync of that layer goes
through one routine, `full_fsync`, whose call this macro chooses. The workspace declares `rusqlite` once and
`Cargo.lock` holds one `libsqlite3-sys`, so every binary that links a store holds the one engine, and the setting
reaches all three stores: the record store (`tod-store-sqlite`), the blob store (`tod-blob-fs`) and the intake spool
(`tod-intake-spool`). Every sync the engine makes becomes an `fdatasync` call, on the same file and in the same
number. The kinds that the stores make: the sync of a log at a commit and behind the header of a new or restarted
log; of a log and of its main file at a checkpoint; of a journal and of the main file while a file is built in the
rollback-journal mode; and of a directory behind the first sync of each log or journal that a connection opens with
the create flag. The engine's other syncs change their call the same way: of a hot journal and of the main file
behind its playback, which no store's open reaches, since the record store and the spool refuse a rollback journal
beside their file before the engine's first read, the blob store's open of a compartment refuses one, and the blob
store builds each new file under a fresh name; of a directory behind a removed journal, which the engine makes at the
`EXTRA` level alone, which no store sets; and of a super-journal, of its directory behind its first sync and of its
directory behind its removal, which only a transaction that writes, with syncs on, two or more files on disk in a
rollback-journal mode makes, on a connection whose main file is on disk, and which no store makes. The engine's Unix
layer reports a failed `fdatasync` of a file as `SQLITE_IOERR_FSYNC` and of the directory behind a removed journal or
super-journal as `SQLITE_IOERR_DIR_FSYNC`, and ignores a failed sync of the directory behind a first sync; each as it
did with `fsync`, and each layer above it treats that report as it did before. No sync is removed and no sync level
changes: the change sets no level, and the compile options that the case
`the_engine_compiles_full_as_the_ordinary_and_the_write_ahead_log_default` reads stand. The syncs that each adapter,
and the bench's wiring of the two stores, make themselves through `File::sync_all` stay `fsync` calls: on the files
and directories they create, on the directory that holds a store or the blob store's root, and, in the blob store at
`Durability::Full`, on a compartment's log before the first put of each open of it. The setting takes term RT3 of
recovery, `fsync` where `fdatasync` suffices, by the section "PR3" of the specification of issue 213: on the hardware
class a sync that overwrites takes 1.04 device writes and 0.364 ms with `fsync`, and 1.00 device write and 0.334 ms
with `fdatasync`.

This entry replaces one clause of `36-rusqlite-with-the-engine-compiled-in-five-crates.md`. In its sentence "With the
lock file's versions and a build environment that sets no variable which links a system library or changes the
engine's compile flags, every build, test and bench host runs the same engine version with the same compile options",
the words "or changes the engine's compile flags" give way to the clause "and sets no variable, besides the entry
`LIBSQLITE3_FLAGS` of the workspace's own configuration, which changes the engine's compile flags": the workspace's
own configuration now sets one such variable. Of that sentence these stand: the lock file's versions, the clause on a
variable that links a system library, and its conclusion, for the builds that the setting reaches, which the
paragraph after this one names. The replaced entry keeps its bytes. The sentence of
`97-the-script-crate-xtask-seven-crates.md` that `.cargo/config.toml` holds the one alias `xtask = "run --quiet
--locked --package xtask --"` stands: the file gains a table, and the alias keeps its bytes and stays the file's one
alias.

The entry is plain, with no `force`. Cargo merges the `[env]` tables of the configuration files it reads, and hands
the entry's value to each process it starts where its own environment leaves `LIBSQLITE3_FLAGS` unset: a value
already in the environment, an empty one included, wins over it, so engine flags that a builder sets in the
environment stay the builder's. An entry `LIBSQLITE3_FLAGS` under `[env]` of a configuration file above the
workspace's directory, `$CARGO_HOME/config.toml` included, gives way to this entry where it is a string; where it is
a table, every cargo command in the workspace fails to load its configuration, whatever the environment holds. A
builder who sets the engine's flags for this workspace sets them in the environment and removes such a table. Cargo
reads `.cargo/config.toml` where its search for configuration files reaches it: a command searches from the directory
it starts in through that directory's ancestors, `cargo install --path` from the given path, and `cargo install`
without `--path` from `$CARGO_HOME` alone, and `--config` can name a file of its own. So the setting reaches each
such build with the variable unset: `cargo build`, `cargo test`, `cargo nextest run` and `cargo bench` from any
directory of the workspace, `cargo install --path` with a path in the workspace from any directory, and the measure
gate's runs, which start cargo at the root of a commit's tree with the variable unset. Cargo also sets the entry in
the environment of the processes it starts: the build scripts, the compiler, and the programs of `cargo run`, `cargo
test` and `cargo bench`, `cargo xtask` among them, whose crate compiles no engine. A cargo that one of those
processes starts inherits the variable and builds with the setting in any tree, so a tool that builds another tree
for a comparison removes `LIBSQLITE3_FLAGS` from that cargo's environment. Any other bundled build on Linux, whose
environment sets no other variable that changes the engine's compile flags, compiles an engine that calls `fsync`,
unless flags in its environment define `HAVE_FDATASYNC` to a nonzero value or define `fdatasync`: a build whose
search misses this file, as one that cargo starts outside the workspace's directory with `--manifest-path`, a build
whose environment sets `LIBSQLITE3_FLAGS` to words without `-DHAVE_FDATASYNC=1`, and a build of one of the
workspace's crates as a dependency of another workspace that cargo starts outside this one. That engine is as correct
and slower, and its `fsync` of a log also forces the file system's log, which narrows the window that the paragraph
on metadata below names. Nothing reports the difference: the engine lists `HAVE_FDATASYNC` in no compile option, so
`PRAGMA compile_options` reads the same with the setting and without it. A system-call trace of a run, or the symbols
of the built engine archive `libsqlite3.a`, which references `fdatasync` and no `fsync` with the setting and `fsync`
and no `fdatasync` without it, show which engine a build holds.

The setting is valid for Linux, the system of every host that builds, tests and measures the workspace. On Apple's
systems the engine syncs with `fsync` or `F_FULLFSYNC` whatever the flag says.

On the hardware class's file system, XFS, by the source of upstream Linux 6.18 (`xfs_file_fsync`,
`xfs_fsync_flush_log`, `xfs_inode_item_committing` and `xfs_dir_fsync` of `fs/xfs`), `fdatasync` on a file need not
sync a change of the file's time stamps or of its inode change counter (`i_version`) alone. It forces the file
system's log for every other change of the file's metadata. XFS asks for a flush of the device's cache with that log
write, and asks for one by itself where it writes no log buffer; on a device that reports no volatile write cache, as
the hardware class's volume does, the block layer completes either request with no flush command, and the data
writes, the log writes and the wait for them stay. On a directory it forces the same log as `fsync`, apart from a
time stamp that a mount with `lazytime` defers, which `fsync` logs first and `fdatasync` leaves. No store and no path
of the engine on Linux reads a file's time stamp. What the stores and the engine read of a file's metadata is its
length, which the call flushes by its documented contract, since a later read of the data needs it; its mode bits,
its link count, its owner and its group, whose changes that file system logs as changes of the inode's core, which a
file's own `fdatasync` forces; the device and inode numbers that name the file; and its preferred size for I/O
(`st_blksize`), which the engine reads only to grow a file by a set chunk size. No write changes the last two. No
call syncs the engine's index (`-shm`), at either end, and the record store's and the blob store's opens read its
mode. Under a umask that clears the owner's permission bits, the engine creates the index and then sets its mode in a
second change. Where the file system writes its log to the disk between the two, the mode change waits for a later
write of that log. At the base the `fsync` of a later commit forced the file system's log up to the latest logged
change of the synced file, a time stamp included, and so carried the mode change wherever that change came after it;
an `fdatasync` that overwrites an engine log forces no log of the file system. Until that later write a power loss
can leave the index at its masked mode beside a log whose commits survive: the record store's open then refuses the
store and the spool's open fails until the index's mode is repaired, and the blob store's open repairs the mode of an
empty engine file itself. A deployment on another file system or another kernel reads this paragraph again (question
Q21 of the specification): what `fdatasync` covers there, for a file and for a directory, is that deployment's to
check.

Recovery reads 397.016 items/s at `3b4e5962`, the commit of this ticket whose code lines are the final head's, and
357.726 items/s at its base `9479c911`: the medians of five runs a side on one aarch64 host outside the hardware
class, so neither reading gives a distance from the derived limit of 3,000 items/s of the entry "Recovery's derived
limit is 384 synced commits". The distance at the head is that limit over the measure gate's median for the head on
the hardware class, which the pull request's description states once the gate has run there. The specification's
reading on the hardware class, 362.33 items/s at `ee1c63a`, stands at a distance of 8.28, and rung 3's per-sync
figures put this change's worth there at about 2.2 percent of an item, an estimate that no run on the hardware class
has measured. Recovery's word stays `owed`: its span holds 768 synced commits, each one sync, where its derived limit
counts 384.

The evidence of the change's reach is a system-call trace of each of two benches at both ends, from binaries that
cargo built at the root of each commit's tree with `LIBSQLITE3_FLAGS` unset. A whole run of the recovery bench reads
1,730 `fsync` calls at `9479c911`, and 1,726 `fdatasync` and 4 `fsync` calls at `3b4e5962`; a whole run of the burst
bench reads 4,807 `fsync` calls, and 4,783 `fdatasync` and 24 `fsync` calls. Each file and each directory holds the
same number of syncs at both ends, and each `fsync` call at the head is one that `File::sync_all` makes, as the same
call is at the base. Every sync call of the four traces returned 0.

The terms of recovery that remain, each `owed` but the last, with their sizes from the specification's term table,
read at `ee1c63a` on the hardware class:

- RT1, one sync a claim: 384 of the span's 768 synced commits. It waits on a fencing token that a restart cannot
  grant twice, given under `ask:c24-fencing-token-restart` on five conditions as an increment of its own.
- RT2, a commit writes many pages for few bytes: 58,592 log bytes an item for 393 bytes of record bodies. It waits on
  the page size of new record stores (Q15), which waits with the delivery index's digest for one ticket ahead of the
  first deployment's store, and on a put that leaves an unchanged index entry unwritten, in recovery's follow-up.
- RT4, checkpoints inside the span: 15 of the span's 784 syncs, and 1.56 MB written a second time. The
  specification's ruling 7 keeps the checkpoint behavior of both stores, and no ticket takes the term.
- RT5, the processor's share: 0.123 s, 30 statements an item, each compiled at its call. It waits on statements kept
  by each handle, admitted to recovery's follow-up, which shows its gain with the dependency's reason, its count and
  its checks, and in which a quarantined handle drops its kept statements.
- RT6, one durable write at a time runs under the provisioned rate: a factor of 1.035. It reads `infeasible`: no rung
  does better at a depth of one write.

The limits of this entry's evidence: no run cuts power. A trace shows which sync calls were made, on which file and
in which order, for the workload the bench runs, and what each returned, and not that the storage made the bytes
durable. No check observes that no store reads a file's time stamp: that sentence rests on a read of the stores' code
and of the engine's source at this ticket's base. No run checks what XFS's `fdatasync` syncs: that paragraph rests on
a read of the source of upstream Linux 6.18, which no record of this entry ties to the kernel of the hardware class's
hosts. No case is added, since the setting changes no answer of any call and no compile option of the engine records
it.
