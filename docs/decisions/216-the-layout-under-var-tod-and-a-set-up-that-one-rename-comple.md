# The layout under var/tod and a set-up that one rename completes
Area: Service

Every path the service writes stands under `var/tod` of the root: `var/tod/health.json`, a file of mode 0600, its
temporary name `var/tod/health.json.new`, and `var/tod/data/`, a directory of mode 0700 that holds `records/`,
`blobs/`, `spool/` and `sink.jsonl`. `Layout::new` is the one constructor of the layout, so each path is a child of
one `var/tod`. `Layout::make` makes `var` and then `var/tod` one at a time, each with mode 0700 where it is absent
and with mode 0700 restored where the umask took an owner bit, and reads each with no link followed: a link, an
entry that is no directory, a directory of another user and a directory that a group or others can write are
refused, ahead of the health file's first write and of any entry the set-up makes. So a link at `var` that moves
the tree elsewhere is refused too. The root and each directory above it stay the caller's duty, as the wiring of
the two stores states. The entries of `var` and `var/tod` are not synced, since this increment claims nothing for
a power cut.

Each write of the health file removes a stale file at the temporary name, then makes the name by a create that
fails where the name exists, sets mode 0600 through the new file's handle, writes the line whole with no sync and
renames it over `health.json`. So the new file takes mode 0600 whatever a stale file or the umask held, and an
entry that appears at the name between the removal and the create fails the write instead of being followed. The
statuses of one start follow one order: `starting` first, then `healthy` or `unhealthy`, and after `unhealthy`
only `unhealthy` with another reason; a status out of that order is refused before any file is touched, and a
repeated status and reason writes nothing.

The name `data` alone decides what a start does. Where `data` is not found, the start builds: a staging
directory `var/tod/setup-<32 hexadecimal digits of one entropy draw>` by a create that fails on an existing name,
with mode 0700 restored where the umask took an owner bit; the sink, an empty file made with create-new, set to
mode 0600 through its handle and synced with its directory; the two stores and the spool, whose creation time is
the record store clock's reading; the registration; a drop of every handle; a read of the staging directory's
`records/`, `spool/` and `blobs/`, where an engine file (a name ending in `-wal`, `-shm` or `-journal`) left
beside a closed store ends the build with `stores` and leaves the staging directory as it stands; and the rename
of the staging directory to `data`. Every start then syncs `var/tod` and opens `data`: the two stores through
`stores::open_on` with the record store's clock, with the blob store's root opened once more, since the adapter
answers a root that does not open at the first put alone; the spool with `IntakeSpool::open`, behind a read of
its main file that requires the owner's write bit, since the engine opens a file without it for reading alone;
and the sink with the file destination's `open` as it stands, behind a read with no link followed that requires
a regular file with one name and no bit for a group or others. A standing `data` is opened in place and never
rebuilt; a `data` whose part does not open ends the start `unhealthy` with that part's reason.

A leftover is an entry of `var/tod` other than `data`, `health.json` and `health.json.new`. Leftovers are counted
only where `data` is not found. With 8 or more, the start builds nothing and ends `unhealthy` with the reason
`stores` at status 1. No start opens or removes a leftover, so the eighth cut or failed set-up strands the root
until a person removes one (R6 of issue #209). No listener has opened before the rename, so a leftover holds no
acknowledged event.

The registration runs once, inside the build. It stores the blob of no bytes in the compartment of the new scope,
then commits that scope and the cursor of the source `intake` in one commit, each expected absent. The scope's id
is minted from the host's clock and entropy, its compartment is the id's own, its authority reads that
compartment and publishes to the set the set-up is given (the service gives the empty set), and its budget is the
smallest cap the record admits. An id equal to the store's own scope id, which the id clock's last millisecond
and a draw whose low 80 bits are all set would mint, ends the build with `stores` before the put. The store's own
scope row stays the operator's: `pause` is its one writer. This answers #196's question of where the first
deployment's host stores the blob of no bytes: in the compartment of the scope of `intake`, inside the build.
