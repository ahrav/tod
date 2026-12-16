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
the create flag. The engine's other syncs change their call the same way, these among them:

- of a hot journal and of the main file behind its playback, which no store's open reaches: the record store and the
  spool refuse a rollback journal beside their file before the engine's first read; the blob store's lazy open of a
  compartment refuses one before the engine opens the file, and a caller of `FsBlobStore::adopt` runs that check
  before the engine opens the file, by `adopt`'s contract, since `adopt` loads the schema before it reads the journal
  mode (only the blob store's tests call `adopt`); and the blob store builds each new file under a fresh name;
- of a directory behind a removed journal, which the engine makes at the `EXTRA` level alone, which no store sets;
- of a super-journal, of its directory behind its first sync and of its directory behind its removal, which only the
  commit of write transactions open, with syncs on, on two or more files on disk in a rollback-journal mode makes, on
  a connection whose main file is on disk; no store makes one.

The engine's Unix layer reports a failed `fdatasync` of a file as `SQLITE_IOERR_FSYNC` and of the directory behind a
removed journal or super-journal as `SQLITE_IOERR_DIR_FSYNC`, and ignores a failed sync of the directory behind a
first sync; each as it did with `fsync`, and each layer above it treats that report as it did before. No sync is
removed and no sync level changes: the change sets no level, and the compile options that the case
`the_engine_compiles_full_as_the_ordinary_and_the_write_ahead_log_default` reads stand. The syncs that each adapter,
and the bench's wiring of the two stores, make themselves through `File::sync_all` stay `fsync` calls: on the files
and directories they create, on each store's directory and the directory that holds it, the wiring's shared root and
the directory that holds it among them, and, in the blob store at `Durability::Full`, on a compartment's log before
the first put of each open of it. The setting takes term RT3 of recovery, `fsync` where `fdatasync` suffices, by the
section "PR3" of the specification of issue 213: on the hardware class, rung 3's buffered 4 KiB overwrite inside a
file's size takes 1.04 device writes and 0.364 ms with `fsync` behind it, and 1.00 device write and 0.334 ms with
`fdatasync`.

This entry replaces one clause of `36-rusqlite-with-the-engine-compiled-in-five-crates.md`. In its sentence "With the
lock file's versions and a build environment that sets no variable which links a system library or changes the
engine's compile flags, every build, test and bench host runs the same engine version with the same compile options",
the words "or changes the engine's compile flags" give way to the clause "and sets no variable, besides the entry
`LIBSQLITE3_FLAGS` of the workspace's own configuration, which changes the engine's compile flags": the workspace's
own configuration now sets one such variable. Of that sentence these stand: the lock file's versions, the clause on a
variable that links a system library, and its conclusion, for the builds that the setting reaches, which the
paragraph on cargo's search for configuration below names. The replaced entry keeps its bytes. The sentence of
`97-the-script-crate-xtask-seven-crates.md` that `.cargo/config.toml` holds the one alias `xtask = "run --quiet
--locked --package xtask --"` stands: the file gains a table, and the alias keeps its bytes and stays the file's one
alias.

The entry is plain, with no `force`. Cargo merges the `[env]` tables of the configuration files it loads, and a key
of a nearer file or of a `--config` given to the cargo that builds outranks the same key of a file further up: a
string of an outer file, `$CARGO_HOME/config.toml` included, gives way to this entry, a string of a nearer file or of
such a `--config` replaces it, and a table for the key in any loaded file fails the load of the configuration for
every command that reads it, whatever the environment holds. Cargo hands the merged value to the build scripts, the
compiler and the programs of `cargo run`, `cargo test` and `cargo bench`, `cargo xtask` among them, whose crate
compiles no engine, where its own environment leaves `LIBSQLITE3_FLAGS` unset: a value already in the environment, an
empty one included, wins over it, so engine flags that a builder sets in the environment stay the builder's. A builder
who sets the engine's flags for this workspace sets them in the environment and removes such a table. Cargo starts an
external subcommand, such as `cargo nextest`, without the value and without a `--config` given ahead of the
subcommand's name, and the cargo build that such a tool starts takes the value by its own search: the build of
`cargo --config 'env.LIBSQLITE3_FLAGS=""' nextest run` takes this entry. A `--config` given to the tool itself, as in
`cargo nextest run --config 'env.LIBSQLITE3_FLAGS=""'`, reaches the tool's build and replaces this entry there, and a
value in the tool's environment, which the tool's cargo inherits, wins over it. A cargo that a program of `cargo run`,
`cargo test` or `cargo bench` starts inherits the value that program was given, so a tool that builds another tree for
a comparison removes `LIBSQLITE3_FLAGS` from that cargo's environment, builds the tree where that cargo's search misses
this file, outside the workspace's directory, and reads from the traces of both arms which call each makes.

Cargo loads `.cargo/config.toml` where its search for configuration files reaches it and no file `.cargo/config`, the
older name without the extension, stands in the same directory; where one does, cargo reads that file in its place,
with a warning, and loads no key of this one. A `.cargo/config` in another directory of the search loads beside this
file, as any other file does. A command searches from the directory it starts in through that directory's ancestors,
`cargo install --path` from the given path, and `cargo install` without `--path` from `$CARGO_HOME` through its
ancestors, and a `--config` given to the cargo that builds can name the file. So the setting reaches each such build
with the variable unset: `cargo build`, `cargo test`, `cargo nextest run` and `cargo bench` from any directory of the
workspace, `cargo install --path` with a path in the workspace from any directory, and the
measure gate's runs, which start cargo at the root of a commit's tree with the variable unset. In each such build the
define reaches the engine's compile where the build compiles the bundled engine and its own `CPPFLAGS` and `CFLAGS`,
which the C compiler takes after the build script's flags, leave the define as it is: the build environment of
decision 36's sentence, as this entry amends it, sets no such variable and links no system library. Any other bundled
build on Linux, whose environment sets no other variable that changes the engine's compile flags, compiles an engine
that calls `fsync`, unless flags in its environment define `HAVE_FDATASYNC` to a nonzero value or define `fdatasync`:
a build whose search misses this file, as one that cargo starts outside the workspace's directory with
`--manifest-path`; a build whose search reads a `.cargo/config` that stands beside this file, in this file's place; a
build whose environment, nearer file or `--config` given to the cargo that builds sets `LIBSQLITE3_FLAGS` to words without
`-DHAVE_FDATASYNC=1` that leave the engine's syncs and sync levels as they are, the empty value among them; and a
build of one of the workspace's crates as a dependency of another workspace that cargo starts outside this one. That
engine is as correct and slower: where a log file holds a logged change, a time stamp included, its `fsync` of that
log also forces the file system's log, which narrows the window that the paragraph on the engine's index below names.
Nothing reports the difference: the engine lists `HAVE_FDATASYNC` in no compile option, so `PRAGMA compile_options`
reads the same with the setting and without it. A system-call trace of a run shows which call the engine makes. The
symbols of the built engine archive `libsqlite3.a` of a bundled build on Linux show which call its compile selected:
the archive references `fdatasync` and no `fsync` where the compile selected `fdatasync`, and `fsync` and no
`fdatasync` where it selected `fsync`. A define of `fdatasync` selects the same call as `HAVE_FDATASYNC`, so the
symbols leave open which define selected it.

The setting is valid for Linux, the system of every host that builds, tests and measures the workspace. On Apple's
systems the engine syncs with `fsync` or `F_FULLFSYNC` whatever the flag says.

On the hardware class's file system, XFS, by the source of upstream Linux 6.18 (`xfs_file_fsync`,
`xfs_fsync_flush_log`, `xfs_inode_item_precommit`, `xfs_inode_item_committing`, `xfs_trans_log_inode`,
`xfs_vn_update_time`, `xfs_setattr_nonsize` and `xfs_dir_fsync` of `fs/xfs`), `fdatasync` on a file decides by the
flags with which each transaction logged the file's inode. It forces the file system's log up to the latest pending
transaction that logged the inode with a flag other than the time stamp flag and the change counter flag
(`XFS_ILOG_TIMESTAMP` and `XFS_ILOG_IVERSION`), and forces no log where no such transaction is pending; a later
transaction that logs those two flags alone leaves an earlier pending one in place. On a mount without `lazytime`, the
time stamp update that a write makes logs those two flags alone; the one update that converts an inode to the large
time stamp format of a file system that holds that format logs the inode's core as well. A time stamp set through
`utimensat`, an update of the inode change counter (`i_version`) that a reader has queried, made on a mount with
`lazytime`, and a change of the file's mode bits, owner or group log the inode's core, which `fdatasync` forces. XFS
asks for a flush of the device's cache with that log write, and asks for one by itself where it writes no log buffer;
on a device that reports no volatile write cache, as the hardware class's
volume does, the block layer completes either request with no flush command, and the data writes, the log writes and
the wait for them stay. On a directory both calls force the directory's pending logged changes, its entries among
them; on a mount with `lazytime`, `fsync` first logs a time stamp of the directory that the mount deferred, and so
can force a later part of the file system's log. No store and no path of the engine on Linux reads a file's time
stamp. What the stores and the engine read of a file's metadata is its length, which the call flushes by its
documented contract, since a later read of the data needs it; its mode bits, its link count, its owner and its group,
whose changes that file system logs as changes of the inode's core, which a file's own `fdatasync` forces; the device
and inode numbers that name the file; and its preferred size for I/O (`st_blksize`), which the engine reads only to
grow a file by a set chunk size. No write changes the last two. A deployment on another file system or another kernel
reads this paragraph and the next again (question Q21 of the specification): what `fdatasync` covers there, for a
file and for a directory, is that deployment's to check.

No call syncs the engine's index (`-shm`), at either end, and the record store's `open` and the blob store's lazy open
of a compartment read its mode. Under a umask that clears the owner's permission bits, the engine creates the index and
then sets its mode in a second change; in a process that runs as root, it hands a new index to the main file's owner
and group in a further change, whatever the umask. Where the file system writes its log to the disk between the create
and a later change, that change waits for a later write of the log. At the base, the `fsync` of a later commit forced
the file system's log up to the synced log file's latest logged change, a time stamp included, and so carried the
index's later changes wherever they stood in the log at or before the log file's change; an `fdatasync` of a log file
whose pending transactions logged its inode with the time stamp flag and the change counter flag alone forces no log of
the file system. Until that later write, a power loss can leave the index at its masked mode, owned by root at mode
0600, or owned by root at its masked mode, beside a log whose commits survive: no committed byte is lost, and what
fails is an open or a first write. Owned by the main file's owner at a masked mode: where the owner's write bit is
clear, the record store's `open` refuses the store, by the first limit of
`38-two-named-limits-of-the-owner-only-modes.md`, which the setting widens from a process killed in the masked moment
to a power loss behind acknowledged commits, and where the write bit stands and the read bit is clear, the store passes
that check and the engine's open of the index fails, as that limit states; the spool's engine cannot open the index
for writing, so the spool's open or its first write fails, and where the owner's read bit stands, the engine's
read-only open of the empty index sets its mode back, so that a later open writes; and the blob store's lazy open of a
compartment repairs the mode of an empty engine file of one link, as
`38-the-engine-files-stand-at-0600-whatever-the-umask.md` rules. Owned by root at mode 0600, the index passes every
store's check, and the engine's open of it fails in a process of the owner, in each store. Owned by root at a masked
mode, the engine's open of it fails in a process of the owner as well, and no store sets its mode back: the record
store's `open` refuses the store where that mode clears the owner's write bit, and otherwise the engine's open fails;
the blob store's lazy open fails at its repair of the mode, since a change of a file's mode takes the file's owner or a
process with the privilege to change any file's mode; and the spool's engine can open the index neither for writing nor
for reading, so no read-only open sets its mode. By the ruling `ask:pr234-c18-index-mode-repair`, the repair of the
index's mode in the record store and the spool is a ticket of its own, ahead of the ticket that deploys Tod. By the
lead's ruling of 16 December 2026 on finding C10 of the review round of pull request 258, that ticket widens to the
index's mode and its owner, in the record store, the spool and the blob store: its repair changes or rebuilds the
index's ownership only where no live connection uses the index and keeps the log's frames, and its case plants an index
owned by root at mode 0600 beside a log with frames and reads the committed data as the owner. Until that ticket lands,
the first deployment keeps the condition that every process that opens a store runs as the owner of the store's main
file, so that no engine hands a new index to another user. Both entries of ticket 38 keep their bytes.

On the hardware class recovery reads 399.580 items/s at `0cbc4c39` and 359.974 items/s at its base `6a9d755f`: the
medians of the measure gate's five runs a side. The head stands at a distance of 7.51 from the derived limit of 3,000
items/s of the entry "Recovery's derived limit is 384 synced commits", and the base at a distance of 8.33. The gate's
figures are those of commit `0cbc4c39`. The commits `0cbc4c39`, `db8644d7` and `3b4e5962` that this entry names are
commits of the branch `tod/tod-1/225-engine-fdatasync`, whose head `cf3667a8` differs from `0cbc4c39` in this entry
alone. The first commit of the branch `tod/tod-1/225-engine-fdatasync-r`, `ea314961`, holds the tree of `cf3667a8`,
and the commit of that branch that corrects this entry changes this entry alone, so both hold the build lines of
`0cbc4c39`. On one aarch64 host outside the hardware class recovery read 397.831 items/s
at `db8644d7` and 358.722 items/s at its base `f11809ee`, the medians of five runs a side, and neither of those two
readings gives a distance from that limit. The specification's reading on the hardware class, 362.33 items/s at
`ee1c63a`, stands at a distance of 8.28, and rung 3's per-sync figures put this change's worth there at about 2.2
percent of an item. The gate's head reading is 11.0 percent above its base reading, which is larger than rung 3's
estimate, and this ticket does not attribute the difference. Recovery's word stays `owed`: its span holds 768 synced
commits, each one sync, where its derived limit counts 384.

The evidence of the change's reach is a system-call trace of each of two benches at both ends, from binaries that
cargo built at the root of each commit's tree with `LIBSQLITE3_FLAGS` unset. A whole run of the recovery bench reads
1,730 `fsync` calls at `f11809ee`, and 1,726 `fdatasync` and 4 `fsync` calls at `db8644d7`; a whole run of the burst
bench reads 4,807 `fsync` calls, and 4,783 `fdatasync` and 24 `fsync` calls. The ticket's first base `9479c911` and
its first code head `3b4e5962` read the same counts on every file. Each file and each directory holds the same number
of syncs at both ends, and each `fsync` call at the head is one that `File::sync_all` makes, as the same call is at
the base. Every sync call of the four traces returned 0.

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
and of the engine's source at this ticket's base. The record store's `open_refuses_an_engine_file_without_the_owners_write_bit`
plants an empty index at `0400` and checks that open refuses it. The blob store's `refused_compartment_files` plants
an empty index at `0400`, `0200` and `0000`; in each case the read returns the stored payload and the mode becomes `0600`.
These cases test the record store's and the blob store's responses to an empty index at those modes, and neither
plants the index beside a log that holds committed frames. Neither produces the index by cutting power or tests its
ownership after a root opener. No case plants a masked index beside the spool, and no case plants an index that
another user owns: the spool's outcome at a masked mode, its read-only open where the owner's read bit stands among
it, the record store's outcome where the owner's write bit stands and the read bit is clear, and each store's outcome
for an index owned by root rest on a read of the stores' code and of the engine's source at this ticket's base. No run
checks what XFS's `fdatasync` syncs: the paragraph on XFS rests on a read of the source of upstream Linux 6.18, which
no record of this entry ties to the kernel of the hardware class's hosts. No case is added: on a host that keeps
running, the setting changes no answer of any call, and no compile option of the engine records it; an open or first
write can fail behind a power loss inside the window of the paragraph on the engine's index, which no run makes.
