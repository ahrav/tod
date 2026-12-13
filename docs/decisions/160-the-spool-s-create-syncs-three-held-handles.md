# The spool's create syncs three held handles
Area: Intake spool

This replaces the sync sentences of `docs/decisions/67-sync-the-log-s-name-before-the-layout-commits.md` and of
`docs/decisions/67-create-syncs-a-handle-on-the-parent-that-it-opened-before-th.md`: the syncs of the directory
and of its parent by path, and their sentences that a handle reports no error recorded before its open, which say
more than holds. The order of the log's making and the handles' opens in those entries stands.

`create` runs three directory syncs, each on a held handle, and none by path. The function that runs `create`'s
engine steps takes a sync function over a handle, as the private body of `open` does. It syncs the directory's
handle, which `create` opened before `spool.db` existed, and the parent's handle, which it opened before the
directory existed, ahead of the layout commit, and the directory's handle again behind it. It runs that third
sync itself, before it hands the connection to the function that adopts it, which then runs none. Passing the
third sync to the adopting function would give the same three calls, but after a failed third sync that function
holds the close checkpoint and keeps a log with frames. The third sync covers no new entry: between the first
sync and the layout commit neither the crate nor the engine makes or removes a name in the directory. It reports
errors recorded since the first, and a `create` that answers `Failed` there leaves a laid spool that `open` takes.
On every early return of `create` the connection closes before the directory's lock is released.

Where the sync of the directory's handle fails in the adopting function, the function returns the sync's error
also where the release of the close-checkpoint hold behind it fails; before, the release's error took its place.
The pinned engine cannot fail that release, so no case shows the change.

A directory handle's sync reports each writeback error of the directory recorded since the handle's open, once.
It can also report one recorded before its open that no descriptor had been told of. It never reports one that
another descriptor was told of before this handle opened. The engine's own directory sync is such a descriptor.
The ground is the kernel's error sequence counter (https://www.kernel.org/doc/html/latest/core-api/errseq.html).
The claims rest on a local journaling file system that honors file and directory syncs. The entries above the
spool directory's parent are the caller's to make durable. The unit cases pass recording or failing functions to
the private bodies, or a socket as a handle: they check the order of the calls and the answers, and are no
evidence of a power loss.
