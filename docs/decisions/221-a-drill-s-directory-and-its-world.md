# A drill's directory and its world
Area: Drills and loads

A drill's directory follows the rule of `220-a-load-s-directory-under-tmpdir-or-var-tmp.md`: `drill::world::run` calls
`load::within` with the parent that `load::parent` reads from `TMPDIR`, or `/var/tmp`, so the directory is
`<parent>/tod-<process id>-<nanoseconds since the Unix epoch>` at mode 0700, made by `DirBuilder::create` beneath
a parent chain that passes that file's rule. The deployment runs the command as the superuser with no directory
argument, and the service's user cannot open the superuser's files, so a drill opens no file of the live root.
The case `each_drill_run_from_a_wired_root_leaves_its_listing_sizes_and_inodes_unchanged` starts the built binary
with a root that the service's wiring set up as its working directory and `TMPDIR` elsewhere, and reads each name
of that root with its size and inode unchanged.

Inside its directory the drill makes one `stores::Scratch` whose name starts with the drill's name, as
`load concurrent` makes one whose name starts `concurrent-`, and its world stands there. The run directory is the
set-up's root because the removal of a `Scratch` refuses a scratch root that a group or others can write, whatever
its sticky bit, as `220-a-load-s-directory-under-tmpdir-or-var-tmp.md` states, and on the deployment the drill's
directory stands under such a parent. The world is the service's set-up and registration,
`serve::setup::set_up`, run over that run directory with the publish set `{test}`
(`drill::world::DESTINATION`), so the registered scope holds a grant to publish to `test`, the destination id of
the sink that the set-up made, `var/tod/data/sink.jsonl`; that is what `--destination test` selects. The record
store reads its clock from an `InMemoryClock` that the drill moves, which starts at `drill::world::START`,
1,767,225,600,000 ms, and the kernel reads the same clock. The set-up's ids, the worker's id and the kernel's mints
draw from the core's `InMemoryEntropy` seeded by the bitwise complement of the drill's seed, a stream apart
from the schedule's, so one seed gives one set of ids.
The kernel is `Kernel` over `serve::wire::service_ports` of the opened root and the fixed peer's in-memory parts,
the ports the service builds.

A drill whose verdict is `pass` drops its handles, removes the run directory's files and directories by name with
`load::removed`, the removal of `load concurrent`, and then writes its line; `load::within` then removes the
drill's directory with `fs::remove_dir`. A drill whose verdict is `fail` or `invalid` writes its line and leaves
its directory with everything in it, at mode 0700. A passing drill whose line could not be written leaves its
drill directory, which its removal by name has emptied. A removal by name that fails turns the verdict to
`invalid` before the line is written. The empty directory's own removal follows the line, so where that removal
fails the directory stands behind a `pass` line. A parent that `load::within` refuses makes nothing, and the drill
prints `invalid`.

One function builds the snapshot that the judge reads, `World::snapshot`. It holds every record of the store, by a
scan of each record kind, at the store's time; the source's log, the keys the drill appended to the spool in
append order, with the stored length counted through the cursor's position and the acknowledged length through
the spool's `acked`; and the log of the destination `test`, whose held writes are the sink's complete lines, each
with its operation id and its receipt, and whose sends are empty. The drill `kill-after-accept` of PR7b calls the
same function and takes its sends from the hooked destination's record.
