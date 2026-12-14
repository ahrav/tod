# The spool's create syncs three held handles
Area: Intake spool

This replaces the sync sentences of `docs/decisions/67-sync-the-log-s-name-before-the-layout-commits.md` and of
`docs/decisions/67-create-syncs-a-handle-on-the-parent-that-it-opened-before-th.md`: the syncs of the directory
and of its parent by path, and their sentences that a handle reports no error recorded before its open, which say
more than holds. The order of the log's making and the handles' opens in those entries stands. Two cases those
entries name left with this change. `create_syncs_its_kept_directory_handle_before_the_layout_commits`, which
`docs/decisions/67-sync-the-log-s-name-before-the-layout-commits.md` names, left because its obligation is held
by `create_syncs_the_directory_and_its_parent_between_the_log_switch_and_the_layout_commit`, which compares each
sync's descriptor, and by `a_failed_sync_stops_create_and_open_takes_the_spool_only_after_the_layout_commit`. The
unit test on `sync_dir` on an absent directory, which `docs/decisions/67-the-spool-s-tests.md` names, left with
that function.

`create` runs three directory syncs, each on a held handle, and none by path. The function that runs `create`'s
engine steps takes a sync function over a handle, as the private body of `open` does. It syncs the directory's
handle, which `create` opened before `spool.db` existed, and the parent's handle, which it opened before the
directory existed, ahead of the layout commit, and the directory's handle again behind it. It runs that third
sync itself, before it hands the connection to the function that adopts it, which then runs none. Passing the
third sync to the adopting function would give the same three calls, but after a failed third sync that function
holds the close checkpoint and keeps a log with frames. The third sync covers no new entry: between the first
sync and the layout commit neither the crate nor the engine makes or removes a name in the directory. It reports
errors recorded since the first, and a `create` that answers `Failed` there leaves a laid spool that `open` takes.
That `open` takes it lifts no part of the duty after a failed directory sync: the caller removes the spool only
where that call made it, no producer has had its path and the caller has had exclusive access since, and creates
again; a spool that a producer may have had stays. The rule that the operator removes a directory only where
`open` rejects it holds for every other failure. The rustdoc of `create` keeps its earlier two sentences by the
lead's ruling for this ticket, and this file sets the two rules apart.
On every early return of `create` the connection closes before the directory's lock is released.

Where the sync of the directory's handle fails in the adopting function, the function returns the sync's error
also where the release of the close-checkpoint hold behind it fails; before, the release's error took its place.
The pinned engine cannot fail that release, so no case shows the change.

On a file system whose directory sync checks the kernel's writeback error counter of the directory, as the
local journaling file systems these claims rest on do, a directory handle's sync fails where a writeback error of
the directory was recorded since the handle last checked, its open being the first check, and reports that error once; where several were recorded between two
checks, it reports the latest one's code. It can also report one recorded before its open that no descriptor had
been told of. It never reports one that another descriptor was told of before this handle opened; the engine's own
directory sync is such a descriptor. An error recorded after the handle opened reaches this handle whatever another
descriptor was told. The rustdoc keeps the clause in the ticket's words, "reports each writeback error of the
directory recorded since the handle's open, once", by the lead's ruling for this ticket; this paragraph narrows
it: the counter keeps one error between two checks, and a file system whose sync checks no such counter can
report less.
The ground is the kernel's error sequence counter (https://www.kernel.org/doc/html/latest/core-api/errseq.html).
The claims rest on a local journaling file system that honors file and directory syncs. The entries above the
spool directory's parent are the caller's to make durable. The unit cases pass recording or failing functions to
the private bodies, or a socket as a handle: they check the order of the calls and the answers, and are no
evidence of a power loss.

`enter`'s body stands in a private function, `enter_then`, that takes one more function: the loop calls it behind
each failed check whose answer it keeps, behind the release of the directory's lock and ahead of the check of the
busy timeout and the sleep. `enter` passes a function that does nothing, so `open` runs as before. The case
`beside_a_shared_holder_a_failed_check_reads_again_until_the_busy_timeout` passes a function that writes the torn
page back in place between two checks of one `open`. Before, a thread slept and then rewrote the whole file, which
truncated it, so a check that read the file's length inside that gap answered `ApplicationId { found: 0 }`, and the
case's pass rested on the thread's schedule.
