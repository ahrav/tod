# The compiled-in engine is built to call `fdatasync`
Area: Workspace

`.cargo/config.toml` gains one table, `[env]`, with one entry: `LIBSQLITE3_FLAGS = "-DHAVE_FDATASYNC=1"`. The
build script of `libsqlite3-sys`, through which `rusqlite`'s `bundled` feature compiles the engine, reads
`LIBSQLITE3_FLAGS` and passes each `-D` word to the C compiler. With `HAVE_FDATASYNC` defined, the engine's Unix
layer calls `fdatasync` at each point where it called `fsync`. The workspace compiles one engine into every
binary, so the setting reaches all three stores: the record store (`tod-store-sqlite`), the blob store
(`tod-blob-fs`) and the intake spool (`tod-intake-spool`). Every sync the engine makes becomes an `fdatasync`
call, on the same file and in the same number: the sync of a log at a commit and behind the header of a restarted
log; of a log and of its main file at a checkpoint; of a journal and of the main file while a file is built in the
rollback-journal mode; of a directory behind the first sync of a new log or a new journal; and of a directory
behind a removed journal, a sync the engine makes at the `EXTRA` level alone, which no store sets. No sync is
removed and no sync level changes: the change sets no level, and the compile options that the case
`the_engine_compiles_full_as_the_ordinary_and_the_write_ahead_log_default` reads stand. The syncs that each
adapter, and the bench's wiring of the two stores, make themselves through `File::sync_all` on the files and
directories they create stay `fsync` calls. The setting takes term RT3 of recovery, `fsync` where `fdatasync`
suffices, by the section "PR3" of the specification of issue 213: on the hardware class a sync that overwrites
takes 1.04 device writes and 0.364 ms with `fsync`, and 1.00 device write and 0.334 ms with `fdatasync`.

This entry replaces one clause of `36-rusqlite-with-the-engine-compiled-in-five-crates.md`. Its sentence "With the
lock file's versions and a build environment that sets no variable which links a system library or changes the
engine's compile flags, every build, test and bench host runs the same engine version with the same compile
options" loses the words "or changes the engine's compile flags": the workspace's own configuration now sets one
such variable. Of that sentence these stand: the lock file's versions, the clause on a variable that links a
system library, and its conclusion, for the builds that the next paragraph names. The replaced entry keeps its
bytes. The sentence of `97-the-script-crate-xtask-seven-crates.md` that `.cargo/config.toml` holds the one alias
`xtask = "run --quiet --locked --package xtask --"` stands: the file gains a table, and the alias keeps its bytes
and stays the file's one alias.

The entry is plain, with no `force`: cargo hands the value to the build script where cargo's own environment
leaves `LIBSQLITE3_FLAGS` unset, a value already in the environment wins over it, and a builder's own engine
flags stay the builder's. Cargo reads `.cargo/config.toml` for a build that it starts inside the workspace's
directory, so the setting reaches each such build with the variable unset: `cargo build`, `cargo test`,
`cargo nextest run`, `cargo bench` and `cargo xtask` from any directory of the workspace, and the measure gate's
runs, which start cargo at the root of a commit's tree with the variable unset. Any other build compiles an engine
that calls `fsync`: a build that cargo starts outside the workspace's directory, a build whose environment sets
`LIBSQLITE3_FLAGS` to words without `-DHAVE_FDATASYNC=1`, and a build of one of the workspace's crates as a
dependency of another workspace. That engine is as correct and slower, and nothing reports the difference: the
engine lists `HAVE_FDATASYNC` in no compile option, so `PRAGMA compile_options` reads the same with the setting
and without it. A system-call trace of a run, or the symbols of the built engine archive `libsqlite3.a`, which
references `fdatasync` and no `fsync` with the setting and `fsync` and no `fdatasync` without it, show which
engine a build holds.

The setting is valid for Linux, the system of every host that builds, tests and measures the workspace. On
Apple's systems the engine syncs with `fsync` or `F_FULLFSYNC` whatever the flag says.

On the hardware class's file system, XFS, `fdatasync` on a file leaves unsynced a change of the file's time
stamps or of its change counter alone; every other change of the file's metadata is synced with its data, and on
a directory the call forces the same log as `fsync`. No store reads a file's time stamp. What the stores do read
of a file's metadata is its length, which the call flushes by its documented contract, since a later read of the
data needs it; its mode bits and its link count, which that file system's call covers; and the device and inode
numbers that name the file, which no write changes. A deployment on another file system reads this paragraph
again (question Q21 of the specification): what `fdatasync` covers there, for a file and for a directory, is that
deployment's to check.

Recovery reads 397.016 items/s at `3b4e5962`, the commit of this ticket whose code lines are the final head's: the
median of five runs, where its base `9479c911` reads 357.726 items/s in five runs on the same host. Both readings
come from an aarch64 host outside the hardware class; the measure gate's readings on the hardware class stand in
the pull request. Against the derived limit of 3,000 items/s of the entry "Recovery's derived limit is 384 synced
commits", that reading stands at a distance of 7.56. The specification's reading on the hardware class, 362.33
items/s at `ee1c63a`, stands at 8.28, and by rung 3 this change is worth about 2.2 percent of an item there.
Recovery's word stays `owed`: its span holds 768 synced commits, each one sync, where its derived limit counts 384.

The evidence of the change's reach is a system-call trace of each of two benches at both ends, from binaries that
cargo built at the root of each commit's tree with `LIBSQLITE3_FLAGS` unset. A whole run of the recovery bench reads
1,730 `fsync` calls at `9479c911`, and 1,726 `fdatasync` and 4 `fsync` calls at `3b4e5962`; a whole run of the
burst bench reads 4,807 `fsync` calls, and 4,783 `fdatasync` and 24 `fsync` calls. Each file and each directory
holds the same number of syncs at both ends, and each `fsync` call at the head is one that `File::sync_all` makes,
as the same call is at the base.

The terms of recovery that remain, each `owed` but the last, with their sizes from the specification's term
table, read at `ee1c63a` on the hardware class:

- RT1, one sync a claim: 384 of the span's 768 synced commits. It waits on a fencing token that a restart cannot
  grant twice, given under `ask:c24-fencing-token-restart` on five conditions as an increment of its own.
- RT2, a commit writes many pages for few bytes: 58,592 log bytes an item for 393 bytes of record bodies. It waits
  on the page size of new record stores (Q15), which waits with the delivery index's digest for one ticket ahead of
  the first deployment's store, and on a put that leaves an unchanged index entry unwritten, in recovery's
  follow-up.
- RT4, checkpoints inside the span: 15 of the span's 784 syncs, and 1.56 MB written a second time. The
  specification's ruling 7 keeps the checkpoint behavior of both stores, and no ticket takes the term.
- RT5, the processor's share: 0.123 s, 30 statements an item, each compiled at its call. It waits on statements
  kept by each handle, admitted to recovery's follow-up, which shows its gain with the dependency's reason, its
  count and its checks, and in which a quarantined handle drops its kept statements.
- RT6, one durable write at a time runs under the provisioned rate: a factor of 1.035. It reads `infeasible`: no
  rung does better at a depth of one write.

The limits of this entry's evidence: no run cuts power. A trace shows which sync calls were made, on which file
and in which order, for the workload the bench runs, and not that the storage made the bytes durable. No check
observes that no store reads a file's time stamp: that sentence rests on a read of the stores' code at this
ticket's base. No case is added, since the setting changes no answer of any call and no compile option of the
engine records it.
