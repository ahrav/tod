# A drill's directory and its world
Area: Drills and loads

A drill's directory follows the rule of `220-a-load-s-directory-under-tmpdir-or-var-tmp.md`: `drill::world::run` calls
`load::within` with the parent that `load::parent` reads from `TMPDIR`, or `/var/tmp`, so the directory is
`<parent>/tod-<process id>-<nanoseconds since the Unix epoch>` at mode 0700, made by `DirBuilder::create` beneath
a parent chain that passes that file's rule. The deployment runs the command as the superuser with no directory
argument, and the service's user cannot open the superuser's files, so a drill opens no file of the live root.
The case `each_drill_run_from_a_wired_root_leaves_its_listing_sizes_and_inodes_unchanged` starts the built binary
with the service's stores and health file in its working directory and `TMPDIR` elsewhere, and reads each name
of that root with its size and inode unchanged.

Inside its directory the drill makes one `stores::Scratch` whose name starts with the drill's name, as
`load concurrent` makes one whose name starts `concurrent-`, and its world stands there. `World::build` takes a
directory only where `load::private`, the check of `load concurrent`'s directory, accepts it: a directory, no link,
that the run's user owns and that no group and no other can write, beneath a chain that passes the rule of
`220-a-load-s-directory-under-tmpdir-or-var-tmp.md`; any other directory reads as a world that was not built and
gains no entry. The check reads paths, so the caller keeps the chain in place while the world stands. The run
directory is the
set-up's root because the removal of a `Scratch` refuses a scratch root that a group or others can write, whatever
its sticky bit, as `220-a-load-s-directory-under-tmpdir-or-var-tmp.md` states, and on the deployment the drill's
directory stands under such a parent. The world is the service's set-up and registration,
`serve::setup::set_up`, run over that run directory with the publish set `{test}`
(`drill::DESTINATION`), so the registered scope holds a grant to publish to `test`, the destination id of
the sink that the set-up made, `var/tod/data/sink.jsonl`; that is what `--destination test` selects. The world
stands only where the service's own check of a registration, `serve::wire::registered`, accepts the opened stores
with that publish set: the one source `intake`, its scope, its compartment, the read grant, a publish set equal
to `{test}` and the stored empty blob; the service passes the empty set. The record
store reads its clock from an `InMemoryClock` that the drill moves, which starts at `drill::world::START`,
1,767,225,600,000 ms, and the kernel reads the same clock. The set-up's ids, the worker's id and the kernel's mints
draw from the core's `InMemoryEntropy` seeded by the bitwise complement of the drill's seed, a stream apart
from the schedule's, so one seed gives one set of ids.
The kernel is `Kernel` over `serve::wire::service_ports` of the opened root and the fixed peer's in-memory parts,
the ports the service builds. A world closes in one order, in `World::remove` and where it is dropped whole: the
kernel with its clones of the set-up's four handles, then the set-up's handles with the lease on the data
directory last of them, then the descriptor the world keeps on the sink; the declaration order of `World` holds
that order for a world dropped whole.

A drill's stores stand beneath its directory, and on the deployment that directory stands under `/var/tmp`.
`220-a-load-s-directory-under-tmpdir-or-var-tmp.md` ends the following requirements for loads. This decision
ends them for the record store, blob store and spool inside a drill's `Scratch`:

- "keeps the store directory and its ancestors in place, writable by the owner alone, for the life of the
  handle" of `36-one-host-and-the-compiled-in-engine-alone-on-a-live-store.md`;
- "The caller therefore keeps the root and its ancestors in place, writable by the owner alone, for each call and
  for the life of a handle" of `38-the-root-s-namespace-and-the-engine-files-that-travel-togeth.md`;
- "The caller keeps the root, `root/records`, `root/blobs` and every directory above them in place and writable by
  its owner alone" of `40-the-package-tod-wires-the-two-stores-behind-two-features.md`;
- "the removal relies on the caller keeping `scratch` and every directory above it in place and writable by the
  owner alone through the call" of `60-recovery-throughput-is-measured-over-the-sqlite-store-the-bu.md`;
- "the caller keeps the spool directory and its ancestors in place and writable by the owner alone for each call
  and for each handle's life" of `67-one-host-one-user-the-three-stores-restore-as-one-unit.md`;
- "The caller of `burst::on_disk` keeps the run directory and every directory above it in place and writable by
  the owner alone until `burst::remove` returns" of `69-burst-intake-and-oldest-pending-age-are-measured-the-budget.md`.

The caller's duty holds for the directory that `load::within` made and checked at mode 0700, and for a directory
that a caller of `World::build`, `play` or `judge` passes and `load::private` accepts: that directory
and every directory beneath it stay in place and writable by their owner alone, each directory above it is owned
by the run's user or by user 0 and writable by a group or others only where its sticky bit is set, and each path
stays in place from its create or open until every handle drops and the last removal by name has run.

A drill whose verdict is `pass` drops its handles, removes the run directory's files and directories by name with
`load::removed`, the removal of `load concurrent`, and then writes its line; `load::within` then removes the
drill's directory with `fs::remove_dir`. A drill whose script reads `fail` or `invalid`, or whose world was not
built inside the directory that `load::within` made, starts no removal, writes
its line and leaves its directory with everything in it, at mode 0700. A passing drill whose line could not be
written leaves its drill directory, which its removal by name has emptied. A removal by name that fails turns the
verdict to `invalid` before the line is written: `load::removed` runs three passes, the spool's files and its
directory, then the two stores' files and directories, then the layout's directories and the run directory, each
unlinking its files before its directories; it stops at its first error and restores nothing, so the directory then
holds what the removal had not reached. The case
`a_passing_world_whose_removal_fails_reads_invalid_and_keeps_its_directory` plants an unlisted file in the run
directory and reads `invalid` with that file in place. The empty directory's own removal follows the line, so
where that removal fails the empty directory stands behind a `pass` line. A parent that `load::within` refuses
makes nothing, and the drill prints `invalid`.

One function builds the snapshot that the judge reads, `World::snapshot`. It reads the record store, the spool and
the sink one after another, so it holds one state of the world where no write runs during the call, as the
scripts ensure: each observes between its own steps, and no thread of the kernel, the stores or the serve wiring
writes behind them. It makes that read twice in a row and answers the state that both reads found. Two reads that
differ show a write during the call, and the snapshot then fails as a step's error, so the judge reads no state
joined from the rows of one state and the cursor, the acknowledgement or the sink of another; the case
`a_commit_between_the_scan_and_the_spools_read_fails_the_snapshot` places a take-in between the scan of the
records and the read of the spool acknowledgement. The scan must contain exactly one source cursor, for `intake`.
The snapshot holds every record of the store, by a scan of each record kind, at the store's time; the
source's log, the keys the drill appended to the spool in append order, with the stored and acknowledged lengths
the cursor's position and the spool's `acked` less the spool's base, the spool's creation time
`drill::world::START` in milliseconds times 2^20, which `World::build` takes only where the source's last and
acknowledged positions both stand at it, so a spool that holds an append or an acknowledgement builds no world; a
position past the last append keeps its own count and `Position::START` reads 0, while a position
below the base fails the snapshot; and the log of the destination `test`, whose held writes are the sink's
complete lines in file order, each with its operation id and its receipt, and whose sends are empty. A complete
line is a held write only where it equals, byte for byte, the line the file destination writes for its key, the
destination `test`, its payload, the payload's hash and the receipt `line-<n>` of its ordinal among the complete
lines; a line that differs, or a second line of one key, fails the snapshot, and a torn last line is left out.
The drill `kill-after-accept` of PR7b calls the same function and takes its sends from the hooked destination's
record.

The snapshot reads the sink it pinned, within a bound. `World::build` opens the sink once `set_up` has returned,
when the set-up has the sink under its final name, and the world keeps that descriptor beside the one the file
destination writes through. Each read of a snapshot takes the sink's bytes through the kept descriptor from the
file's start, at most `SINK_BOUND`, 1 MiB. A sink longer than the bound fails the snapshot as a step's error, and
so does a descriptor of anything but a regular file and a sink path that, read without following a link, names
another device or inode than the descriptor's. The cases `a_sink_whose_path_names_another_file_fails_the_snapshot` and
`a_sink_longer_than_the_bound_fails_the_snapshot` hold the two rules. The comparison detects replacement after
the world opens its descriptor. Between the destination's open and the world's open, identity depends on the
caller keeping the name in place under the rule of `220-a-load-s-directory-under-tmpdir-or-var-tmp.md`.
The drill `kill-after-accept` of PR7b reads the sink through the hooked
destination's own descriptor in the place of the world's, with the same bound and the same comparison.

A byte budget stands ahead of the snapshot's scan. Before a read of a snapshot calls the record store, it reads
by name the lengths of the store's file and of its log, `store.db` and `store.db-wal` under
`var/tod/data/records`, and fails as a step's error where their sum stands above `STORE_BUDGET` or where a length
cannot be read. The budget refuses a store and cuts none: a snapshot that reads holds every row of every kind, as
before, and the record store's adapter is unchanged. `STORE_BUDGET` is 8 MiB, about 43 times the 193,312 bytes
that the two files held behind the largest of the played runs of the two drills at the seeds 0 to 11. The case
`a_store_past_the_byte_budget_fails_the_snapshot_ahead_of_any_scan` lengthens the log until the sum stands at the
budget, where the snapshot reads every row, and one byte past it, where both reads of the snapshot end ahead of
the hook that follows their scans. The lengths are read by name while the scan reads through the adapter's own
descriptors; beneath the drill's directory the run's user and user 0 alone can put another file under either name.
