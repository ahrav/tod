# recovery_throughput is measured over the SQLite store; the budget table holds three rows
Area: Measures

This entry replaces in part "Bench targets print budgets, and a budget only tightens", by which a bench target
prints its measure's budget until the ticket that builds the measure's path measures it, and "bytes_per_event and
hot_bytes are measured; the budget table holds four rows". It holds decision 18 of the specification of tasks,
leases and waits (#52), and it keeps decision 12 of the M0 contract (#1): each bench target prints one line
`tod-measure {"measure": "<name>", "value": <number>}`, and a measured value replaces the budget only where it is
no worse than it. The budget of 32 items a second for `recovery_throughput` was an estimate and was never
measured.

The bench target `recovery_throughput` now runs the recovery driver, the public module `recovery` of the package
`tod`'s library, which implements no port. The workload, in order:

1. On a fresh store, one scope that reads its own compartment and one source cursor in it are committed through
   the record store port, each expected absent, so a store that holds either refuses the run; the backlog checks
   of step 6 refuse a listed task that this run did not bind.
2. 512 arrivals with no correlation id are pushed; `intake` stores 512 pending events, each of a delivery the
   driver pushed, and `bind` makes one task for each. The driver requires the intake's `recovery` source to hold
   no unread delivery before the call and to take arrivals from `push` alone during it; it reads the source once,
   before the commit of step 1, and refuses a source that holds an unread delivery, acknowledging nothing. During
   the call only the driver acknowledges the source's deliveries, and both workers reach one store.
3. The first worker claims 256 of the tasks, each claim granting the task it asked for with the successor of the
   initial fencing token, and makes a parking step for the first 128 of them: the task's event,
   read `Pending` and bound to the task just before the step, handled; one new wait whose deadline lies one day of
   store time past the lease's expiry; and a park. Then it stops: the driver calls it no more.
4. The driver checks that 128 tasks stand `Waiting` with their events handled and one open wait each, 128
   `Running` under the first worker's lease with their events pending and no wait, and 256 `Pending` with no
   lease holder, no expiry, the initial fencing token and no wait. Each event stays bound to its task, each
   claimed task's stored expiry and fencing token equal the grant its claim returned, and each wait matches the
   correlation id and deadline its step asked for. The driver compares each event's own store version at three
   points of the run, each outside the timed span and on a read it already makes. At its read after intake,
   each of the 512 events stands at version 1, `Pending` and bound to no task. At the stop, each of the 128
   handled events stands at version 3 and each of the 384 pending events at version 2. After the drain, each
   of the 512 events stands at version 3 and `Handled`. The record store port sets a key's version to the
   count of its puts, and the kernel puts an event three times, in `intake`, in `bind` and in its parking
   step, so a version counts every put of the event from the empty store on and no put stands ahead of a
   comparison. An event put to `Handled` and back to `Pending` behind a claim ends the run at the stop, with
   no clock move, whether its task is then parked, left `Running` or never claimed. The driver names the
   kernel's count of puts for an event: a kernel change that adds a put of an event turns the bench red
   until the three figures are restated here and in the driver. The check trusts the store's versions, which
   the port's conformance suite holds for the in-memory store and the SQLite store.
5. The driver drops the first worker and its ports, then moves the store clock to one millisecond past the
   greatest stored expiry of the 128 `Running` tasks. A lease already expired at the stop or a deadline or
   takeover point past the clock's range is an error. On entry to the timed drain, the successor reads its
   store clock and rejects any reading other than the takeover point before claiming work.
6. The timed drain: a successor with fresh ports and a new worker id loops over `next_work` with a page of 64,
   and a page that lists more than 64 tasks, a task outside the backlog or one task twice is an error before any
   claim from it. For each listed task it calls `claim`, whose grant holds the successor of the token of the
   task's earlier grant or of the initial token, `wake_context`
   (again on `Contended`, at most eight times, counting no item for a `Contended` answer, by the lead's ruling
   for this ticket) and one parking step that handles the context's one pending event and stores one wait. It
   ends at 384 items.
7. The checks: 384 items drained, each claimed after a `next_work` page and given one answered context and one
   step; each context held exactly its task's own pending event, handled by no earlier step, and no operation
   or wait; the successor's id
   differs from the first worker's; and every one of the 512 tasks stands `Waiting` with its event `Handled` and
   bound to it and one open wait of its own, the first 128 under the first worker's lease and the other 384 under
   the successor's. No `settle_wait`, reconcile or `dispatch` runs, and `next_work` offers no due wait.
   `drained_line` checks the counts again: 384 claims, contexts, steps and items, and from 6 polls, 384 over pages
   of 64, to one poll for each claim.

**One item** is one pending event handled in the commit that stores its wait, with no dispatch. The value is 384
over the elapsed host time of the drain. The timed span starts at the successor's call for its ports and ends
after its last parking step, so the lease term of 30 seconds of store time and the first worker's work stand
outside it. A wait's correlation id is minted from the item's ordinal, and each worker takes its own ports from
one family of in-memory ports with the record store replaced by a handle of its own, so the two workers mint
different ids. The driver reads each event at the stop and after the drain. It credits an item for an event
that stood `Pending` at version 2 at the stop and stands `Handled` at version 3 after the drain with the
requested wait present. Each event the first worker handled stands at version 3 at both reads. An in-memory
test checks all 384 applied successor parking transactions: each writes the handled event, the new open wait
and the waiting task together. The store's clock stands still through the timed drain, so
the successor's first commit raises the store's clock mark and the later ones leave it as it stands; a store on a
moving clock raises it in more of its commits. When the span starts, the first worker's handle has closed and the
successor's handle is open over the store the first worker wrote; the page cache is left as the first worker's
work left it.

The bench target's main is one call of `recovery::bench` with the target's temporary directory. `bench` runs
`recovery::on_disk` and reports its result: the line alone on standard output with a success status, or one line
on standard error, nothing on standard output and a failure status. Both compile with the features
`store-sqlite` and `blob-fs`. `on_disk` reads the scratch root with the wiring's `stores::check_private_root`, a directory and
no link that no group and no other user can write, and where the read fails it returns an error that names the
root and makes nothing; it makes the run directory with `stores::Scratch::new`, named by the measure, the process
id, the host time in nanoseconds and a count, by a call that fails where the name exists, and removes what the
run made through `Scratch::remove`, which first reads each directory from a removed path's parent up to the
scratch root, the root included, by the same rule and for the user that owns the run directory, so the rule
reaches from the scratch root down and the directories above it stay the caller's. It reads the new directory's device and inode, restores mode
0700 before opening it so a restrictive umask cannot prevent access, and checks the opened handle against that
identity. It holds the handle through cleanup and makes `store` inside the directory with the adapter's `create`; where `create`
answers `PathExists`, the standing entry stays out of the removal. Where the open of the `store` that `create` made
fails, `on_disk` returns an error that names the failed open before the driver runs, and `store` stays out of the
removal. The successor's handle comes from the
adapter's `open` on that directory before the driver runs. The store's clock is a host-clock function over a
counter that starts at a fixed time and moves only by the driver's `advance`. After the run, whatever its
outcome, `on_disk` checks that the run directory's name still holds the device and inode it made and, where its
own `create` made `store`, that `store` is a directory and no link with the device and inode it opened after
`create`; it then removes the store file, the engine's three files beside it, `store` and the run directory,
each by name, with no walk. An entry of another name keeps its directory and fails the run. The held handles keep
each inode from reuse; the checks read each entry once, at the check, and the removal relies on the caller
keeping `scratch` and every directory above it in place and writable by the owner alone through the call.
Nothing is removed before the run. The bench target reads no environment variable at run time. Where the driver
returns an error, the removal fails or `drained_line` returns `None`, it prints no `tod-measure` line, one line
on standard error that names the failed step (both errors where the run and the removal both fail, with each path
in its escaped form), and exits with a failure. The target takes `required-features = ["store-sqlite", "blob-fs"]`: the blob store, the intake
and the destination stay in memory, and `on_disk` reaches its scratch check through the module `stores`, which the library compiles only with both features, by the lead's ruling for the step that brought the check. Since each run has a name of its own, this target takes no scratch lock,
and no bench target takes one since "Each run of a bench or an on-disk case makes a scratch directory that is
new".

The budget table `BUDGETS` goes from four rows to three; its length stands in its type, and that change is the
one changed public item. `drained_line` stands in the library beside `measured_line`: it returns the line only for
a drain whose counts are the driver's and a value that is finite and positive, and prints the value as Rust's
shortest decimal form of the `f64`. `MEASURED` keeps its two names, and `recovery::MEASURE` names the third
measured target. The unit test `budget_lines_match_decision_12` loses the row of `recovery_throughput`, reads no
budget line for it and gains two known answers for `drained_line` with its refusals; the unit test
`each_measure_has_a_bench_target` compares the manifest's bench targets with the three rows, the two names of
`MEASURED` and `recovery::MEASURE`, and requires both store features on the drain's target.
`tod-kernel` moves from the package's dev-dependencies, where "A model request is a trace entry whose payload is
a manifest blob" put it, to its dependencies. The lock file and the set of 21 external packages under `tod` stay as
they were; `cargo tree -p tod -e normal` now lists 25 packages under `tod`, the four workspace crates `tod-core`,
`tod-kernel`, `tod-store-sqlite` and `tod-blob-fs` beside the 21 external ones, in place of the 24 of "The
package tod wires the two stores behind two features".

The driver's test `recovery::successor_drains_the_backlog` runs the same driver and checks over the in-memory
ports, reads no seed and prints nothing. A `next_work` that lists no task whose lease expired turns it red at the
count of 384 items. Cases of other names drive the driver's refusals through its closures: an unread delivery of
the source `recovery` keyed like an item before the call, a failed read of that source and a standing `recovery`
cursor, each with no push, no acknowledgement and no scope, a clock move one millisecond short and one millisecond
long, each refused with the stop's rows at their versions and its 256 never-claimed tasks `Pending`, a successor
over another store, an event put back to `Pending`, an event left unbound, a parked task's lease
cleared and a wait's deadline moved before the drain, and a store clock near the end of its range. Unit cases run
the run directory's steps with a drain of their own: an entry beside the run directory, a standing store name met
by the adapter's `create` and an entry of another name each keep their files, a failed or refused drain removes its
run, a `create` that fails with an error other than `PathExists` removes its run, with the `store` it made and the
store's file and a sidecar in it, or with nothing made, and names the create in its error, a failed open of the
new `store` ends the run before the drain and keeps `store`, a path with a line break gives a one-line
error, and a replaced run or store directory or a link at the store's name keeps the files behind it. Three cases
run `on_disk` itself: one checks that the run gives its line and leaves its case's directory empty, and two that a
scratch root a group can write and a scratch root that is a link get no run and no entry under them.

The probe stage planted defects in the kernel, the stores and the driver and added a case for each check that no
case turned red for. A record store wrapper under the crate's `tests/` hands a worker's reads and applied commits
to a case's fault. Over it the driver refuses a listed parked task, a listed task this run did not bind and a
task listed twice, each behind a valid prefix, and a page of 65 distinct eligible tasks, each with no successor
claim committed behind the refused page, a due wait, a context with two events, with another task's event, with a wait and with an operation, an event unbound
before its park, a `bind` that answers an earlier task, a stored expiry apart from its grant, a lease expired
before the stop and a parked event put again unchanged before the stop, each of these three with no call of
`advance`, and a takeover that keeps the token. An event put to `Handled` and back to `Pending` behind a claim
ends the run at the stop's version comparison with no call of `advance`, in one case each for a task then
parked, a task left `Running` and a task never claimed. An event put again before its bind, an event read
`Handled` before its bind and an arrival that names a task each end the run at the read after intake. A
first-worker event put again unchanged at the successor's first applied commit ends the run at the version
comparison after the drain. A `wake_context` that
answers `Contended` seven times for one item still drains 384 items and counts 384 contexts, and eight such answers end the run. One case brackets
the driver's elapsed time between readings of its own: it is no shorter than the time from the successor's call
for its ports to its last commit, and no longer than the time from the clock move to the first read after the
drain, and the successor commits 768 times, one claim and one parking step for each item. The driver's test pins
the order of the closure calls and the one clock move of the lease term and one millisecond. Unit cases show
that `bench` writes the line alone or fails with no line, and that the removal takes the store file and its
three engine files.

The measure gate compares the head's reading with its base's. For the change from a budget to a measured drain,
the base reports 32 items per second. The pull request records the host, readings and range. The three remaining
budget rows and the two storage footprint measures are unchanged.
