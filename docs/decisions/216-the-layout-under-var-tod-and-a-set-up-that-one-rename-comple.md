# The layout under var/tod and a set-up that one rename completes
Area: Service

Every path the service writes stands under `var/tod` of the root: `var/tod/health.json`, a file of mode 0600, its
temporary name `var/tod/health.json.new`, and `var/tod/data/`, a directory of mode 0700 that holds `records/`,
`blobs/`, `spool/` and `sink.jsonl`. `var` and `var/tod` are made with mode 0700 where they are absent; their own entries are not synced, since this increment claims nothing for a power cut. Each write of the health file first removes the temporary name, so the new file takes mode 0600 whatever a stale file held.

The name `data` alone decides what a start does. Where `data` is not found, the start builds: a staging
directory `var/tod/setup-<32 hexadecimal digits of one entropy draw>` by a create that fails on an existing name;
the sink, an empty file of mode 0600 made with create-new and synced with its directory; the two stores and the
spool, whose creation time is the record store clock's reading; the registration; a drop of every handle; and the
rename of the staging directory to `data`. Every start then syncs `var/tod` and opens `data`: the two stores
through `stores::open_on` with the record store's clock, the spool with `IntakeSpool::open` and the sink with the
file destination's `open` as it stands. A standing `data` is opened in place and never rebuilt; a `data` whose
part does not open ends the start `unhealthy` with that part's reason.

A leftover is an entry of `var/tod` other than `data`, `health.json` and `health.json.new`. Leftovers are counted
only where `data` is not found. With 8 or more, the start builds nothing and ends `unhealthy` with the reason
`stores` at status 1. No start opens or removes a leftover, so the eighth cut or failed set-up strands the root
until a person removes one (R6 of issue #209). No listener has opened before the rename, so a leftover holds no
acknowledged event.

The registration runs once, inside the build. It stores the blob of no bytes in the compartment of the new scope,
then commits that scope and the cursor of the source `intake` in one commit, each expected absent. The scope's id
is minted from the host's clock and entropy, its compartment is the id's own, its authority reads that
compartment and publishes to the set the set-up is given (the service gives the empty set), and its budget is the
smallest cap the record admits. The store's own scope row stays the operator's: `pause` is its one writer. This
answers #196's question of where the first deployment's host stores the blob of no bytes: in the compartment of
the scope of `intake`, inside the build.
