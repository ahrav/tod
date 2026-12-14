# burst_intake and oldest_pending_age are measured; the budget table holds one row
Area: Measures

This entry replaces in part "Bench targets print budgets, and a budget only tightens", "No entry loosens a
budget" and "bytes_per_event and hot_bytes are measured; the budget table holds four rows": this ticket takes the
rows `burst_intake` and `oldest_pending_age` out of the budget table `BUDGETS` and its unit test, and those two
bench targets print a measurement of the burst driver, the module `burst` of the package `tod`. Ticket 60 takes
the row `recovery_throughput` out by its entry "recovery_throughput is measured over the SQLite store; the budget
table holds three rows". Joined with ticket 60, the table holds one row, `cost_per_accepted_report`, whose bench
target still prints its budget. The constant `burst::MEASURES` names the two targets. The unit test
`each_measure_has_a_bench_target` compares the manifest's bench targets with that row, `MEASURED`,
`recovery::MEASURE` and `burst::MEASURES`, each once; it requires `store-sqlite` and `blob-fs` on the footprint
targets and on the drain's target, those two and `intake-spool` on the burst targets and no required feature on
the budget row's target, and checks that the default features hold all three. Every other line of the replaced
entries stands, and a budget still only tightens.

It also replaces in part the dependency line of "A model request is a trace entry whose payload is a manifest
blob": `tod-kernel` becomes a normal dependency of the package `tod` for the driver, and `tod-intake-spool` an
optional normal dependency behind `intake-spool`; `tod-core` was already a normal dependency. The burst's bench
targets and its on-disk cases make and remove their directories through `stores::Scratch`, by the rule of
`40-each-run-of-a-bench-or-an-on-disk-case-makes-a-scratch-direc.md`, and hold no lock.

| Measure | Budget it replaces, never measured | Median of five runs | Least | Greatest |
|---|---|---|---|---|
| `burst_intake` | 32 events/s | 531.763 events/s | 474.943 | 532.851 |
| `oldest_pending_age` | 60 s | 3.538 s | 3.531 | 3.540 |

The runs stood on the aarch64 build host (32 cores, `CARGO_TARGET_TMPDIR` on a local XFS file system on NVMe),
by `cargo bench -p tod --bench <measure>`, at commit 0ffee94 of ticket 69's branch over the start branch that holds
tickets 11 and 40. That base holds the sibling's indexed reads: `intake` looks up each distinct delivery key of a
chunk through `event_by_delivery`.

## The workload "bundle burst v1"

`burst::Workload::new(seed)` builds it in integer arithmetic over the stream functions of `mix`; both benches take
seed 0. Its figures are estimates, which the first deployment's readings replace (OQ3).

- Eight sources, `burst-source-0` to `burst-source-7`; source `s` lies in compartment `s / 2`. Each source has 320
  slots, 240 distinct bundles and 80 duplicates, so a burst holds 2,560 deliveries, 1,920 distinct. The delivery
  list holds source 0's slots in order, then source 1's, and so on. Each cursor's `stale_after_ms` is 3,600,000.
- The four scopes are `ScopeId::mint` at 1,800,000,000,000 ms with the draws of `Stream::keyed(seed, SCOPE_TAG,
  0)`, two 64-bit draws a scope, high half first.
- Which slot is a duplicate: selection sampling over slots 1 to 319 with `Stream::keyed(seed, SLOT_TAG, s)`. Slot 0
  is always distinct and takes no draw; slot `j` is a duplicate where the draw modulo `320 - j` is below the count
  of duplicates still to place, so each source gets exactly 80.
- Which original a duplicate repeats: the `n`-th duplicate of a source (from 1) draws, from the same stream, a
  distinct slot of its own chunk of 30 for an odd `n` and of an earlier chunk for an even `n`; where that group
  is empty it draws from the other. A duplicate repeats its original's key and bytes. At seed 0 every source holds
  both kinds, which the test pins.
- A distinct bundle draws from `Stream::keyed(seed, BUNDLE_TAG, 320 s + slot)`, in this order: two draws for the
  delivery key in the 8-4-4-4-12 form of `mix::delivery_key`; three for the build, as 16, 16 and the high 8
  hexadecimal digits; one for the bundle's seed; one for the invariant, modulo 6 over the labels `invariant-1` to
  `invariant-6`; one for the artifact count, 2 plus the draw modulo 4; then for each artifact one draw for its
  length, 60 plus the draw modulo 61, and as many draws as its text needs: `artifacts/burst-source-<s>/<slot>/<n>/`
  and then 16 hexadecimal digits a draw, cut at the length. The payload is the bundle's form 1 and the arrival is
  `FailureBundle::arrival`.
- The tags are the ASCII texts `burstsco`, `burstslo` and `burstbnd` as 64-bit integers.
- The test pins the BLAKE3 digest `163479542a1439f33cd670e368ba2d45e0e24ccaa15815d6a5a905d730c515de` over the
  delivery list (each delivery as its source byte, its key behind a 16-bit little-endian length and its payload
  behind a 32-bit one), and the payloads' sum, 980,945 bytes, a mean of 383 bytes. It also pins the four scope ids
  of seed 0, and shows that seed 1 shares no key and no scope with seed 0.

## The driver and the two figures

`burst::drive` takes the ports, the workload, the push as `&dyn Fn(&SourceId, &Arrival) -> Result<Position,
PortError>` (the spool's `append`) and the host's monotonic clock as `&dyn Fn() -> Duration`. Before the first push
it refuses a workload whose first delivery is not source 0's, or an empty one (`Error::Start`), and a delivery whose
source index is `SOURCES` or above (`Error::Source`), and a source slot whose id repeats an earlier slot's
(`Error::Alias`), so a hand-built workload makes no push and no panic. The workload's sources start fresh: the
record store holds no cursor and no event of theirs and the intake no arrival of theirs beyond the pushes, and no
other writer or reader touches them until `drive` returns. It pushes every
delivery in list order and keeps each source's last position; a failed push ends the run with `Error::Push`, and
nothing is retried. It commits the eight cursors, builds the kernel, reads `h0`, takes source 0 in with `max` 30,
reads `h1`, takes source 0 and then each further source in with `max` at `usize::MAX` (each ends with one empty
chunk), reads the store's `now` in the first statement after the last `intake`, then `h2`, and asks
`intake_health` of each source. The record store holds none of the workload's cursors at the start, since the
cursors commit as new. A reading exists only after these checks, each a named error: the host's readings run in
order and `h2` stands above `h0` (`Error::Interval`); the outcomes sum
to the workload's distinct and duplicate counts; each source's last outcome stands at its last pushed position,
and `read(source, Position::START, 1)` returns no arrival and that position; a source with no delivery stored and
counted nothing and reads no arrival; each source's health answer counts as many pending events as its take-in
stored, source 0's first chunk included (`Error::Pending`), so an event of the source from before the run gives
no reading; an oldest pending time exists and the store's `now` stands at or above it
(`Error::Behind`); and the age lies between `h2 - h1` and `h2 - h0`, each widened by 2 ms for the store's whole
milliseconds, with the upper bound saturating (`Error::Age`, which carries the age and both bounds). A source
with no delivery is valid, so a prefix of the list gives a reading; the lower bound rests on source 0's first chunk
storing the oldest event, which the rule on the first delivery gives every non-empty prefix. Each error leaves in
the ports what ran before it.

At `h0` the record store holds only the eight cursors and the blob store no compartment file: in the on-disk bench
both stores are made new in the same process, so the take-in between `h0` and `h2` builds the four compartment
files. Each bench takes the burst in once, with no warm-up, and the page cache's contents are left as the
appends and the stores' creation leave them.

- `burst_intake` is the stored count, 1,920, divided by `h2 - h0` in seconds. It leaves out the time of the
  appends, which run before `h0`.
- `oldest_pending_age` is the store's `now` after the last `intake` less the least `oldest_pending_at` of the eight
  answers, in whole milliseconds over 1,000. Its interval runs from the stamp of source 0's first chunk to the
  store's last clock sample, and the rate's interval runs from `h0` to `h2`, so the two figures share most of
  their span and either can move without the other. The stamp of the first chunk comes after that chunk's read,
  lookups and payload writes, which build compartment 0's file; the other three compartment builds fall inside
  the age's interval. The first readings' medians differ by about 0.07 s (1,920 events over 531.763 events/s
  against 3.538 s), a difference of two medians from separate runs and no measured length of the first chunk's
  work. The figure counts no time a bundle waited in the spool and says nothing about how fast pending work is
  handled.
- The lower bound of the age assumes that the time from the store's last clock sample, inside its `now`, to `h2`
  stays below the time from the first chunk's stamp to `h1` (that chunk's commit and acknowledgement) plus the
  2 ms slack, within the store's whole milliseconds. A longer delay there, inside `now` after its sample or after
  it returns, refuses the run with `Error::Age` and prints no figure. A step of the host's wall clock refuses the
  run where it moves the store's time outside the bounds; a step inside the bounds passes and shifts the age, so
  the bounds are a plausibility check of the store's figure and no proof that its clock ran evenly.
- Producers are stopped during the take-in, and nothing drains: no task is bound and no event is handled.
- `burst::line` gives the grader's line only for a reading of 1,920 stored events and 640 duplicates whose figure
  is finite and positive.

## Wiring and the feature

The workload, the driver, the reading and `line` need no adapter and stand ungated. `burst::on_disk`, the type
`burst::Filled` of its value, `burst::remove`, `burst::bench`, `burst::bench_into`, the two bench targets and the
tests over the real adapters stand behind the feature `intake-spool`, which is on by default, makes
`tod-intake-spool` a dependency and turns on `store-sqlite` and `blob-fs`. `burst::bench` passes the process's
standard output to `burst::bench_into(measure, scratch, out)`, which takes it as a parameter: a test reads the
line and, at the write of the line, the run directory's name, its mode and the blob store's compartment files. A
test of the package's library pins the text of both bench mains, one call of `burst::bench` each.
The kernel crate becomes a dependency of the package. A bench makes its run directory with
`stores::Scratch::new(scratch, "<measure>-0")` under `CARGO_TARGET_TMPDIR`: the directory named `<measure>-0`
followed by the process id, the time in nanoseconds since the epoch and a count, made with mode 0700 by a call
that fails where the name exists, so a run never adopts a directory that an earlier run, a person or another
process left. Nothing is removed before use: a directory that stands at the name `<measure>-0` stays as it is
through a run. In the run directory stand the spool at `spool`, created with the host's time, and the two stores
through `stores::create` at `stores`, at their production sync levels; the core's in-memory clock, entropy and
destination. `burst::on_disk(scratch, workload)` takes the run's `Scratch` by value, with the path that
`Scratch::new` resolved once. It refuses (`Error::Run`) a run directory that is a link, another file or a directory
a group or other user can write, read at inspection time, and makes the spool and the stores under that path.
Where the driver's checks pass, `burst::on_disk` returns beside the reading a `burst::Filled`, a value that holds
that `Scratch` and the workload's four compartments; `Filled::scratch` lends the `Scratch`. `Scratch` has no
`Clone`, and `Scratch::new` makes a directory of a new name at each call, so the burst's functions fill a run
directory at most once, in the call that takes its `Scratch`, and a `Filled` stands for that one fill. The type has
no public constructor and no public field, so a caller holds a `Filled` of a run directory only from a successful
`burst::on_disk` of that directory; a failed call returns its error and no value. Once `line` gives the line, the
bench writes the line and flushes standard output, then calls `burst::remove` with the value of its own
`burst::on_disk`; a failed check leaves the directory in place, a failed write still removes the run's files and
then exits non-zero, and a failed removal prints its error on standard error after the line and exits non-zero.

`burst::remove(filled)` borrows the `Filled` that `burst::on_disk` returned and removes by name through the
`Scratch` that the value holds, in three calls: `Scratch::remove` with the
spool's file and its three engine names, the record store's file `stores/records/store.db`, the blob store's marker
`stores/blobs/LAYOUT` and the directory `spool`; then `Scratch::remove_stores` on `stores` with the value's four
compartments; then `Scratch::remove` with the run directory. Before its first unlink, each call reads, for each
listed path, each directory above it from the filesystem root down to the path's parent and stops at the first
one that fails, as ticket 40's entry has it: from the scratch root down, a directory and no link, writable by no
group and no other, owned by the run's user; above the scratch root, a directory and no link, owned by that user
or by user 0, and writable by a group or by others only where its sticky bit is set. Where one fails, the call
removes nothing and `burst::remove` returns `Error::Cleanup` with the `stores::Unremoved` value, the label of the
refused place and the error's kind, as ticket 40's entry gives the labels: `Root` for the scratch root or a
directory above it, `Run` for the run directory, `Above` for a directory between a listed name and the run
directory, and from the first call `Named(i)` for the name at index `i` of its list (the spool's file at 0, its
engine names at 1 to 3, the record store's file at 4, the blob store's marker at 5, the directory `spool` at 6).
The first call lists the directory `spool` and none of `stores`, `stores/records` and `stores/blobs`, so a refused
`spool` reads `Named(6)` and a refused `stores`, `stores/records` or `stores/blobs` reads `Above`. The record
store's file and the blob store's marker stand in the
first call so that its read covers `stores`, `stores/records` and `stores/blobs` beside `spool`: a link at the run
directory, at `spool`, at `stores`, at `stores/records` or at `stores/blobs` stops the removal before any unlink.
The second call lists the marker again and finds it absent. A listed name that is absent below the run directory
is no error. A run directory that is absent fails the removal with `Unremoved(Run, NotFound)` at the first call's
read, as ticket 40's entry has it, and the call removes nothing. The removal
walks no tree, follows no link, changes no mode and calls no recursive removal; what is left is the limit that ticket
40's entry states: a process of the same user can change a path between the read and an unlink. `burst::remove`
deletes the listed names under the directory of the `Scratch` that its `Filled` holds, whoever made them. It
borrows the value, so a caller whose removal was refused calls it again with the same value once the cause is
gone and the run directory stands at its name: behind the removal of a link that stood at the run directory's
name, the call fails with `Unremoved(Run, NotFound)` until a directory stands there again. A caller whose
`burst::on_disk` failed holds no value of that run, so it leaves the directory in place, as
the bench does. The failed call dropped the run's `Scratch`, and a dropped `Scratch` leaves its directory as it
stands. The value holds the `Scratch` in place of the directory's path for this reason: with a path, a second
`burst::on_disk` at the same directory could fail behind a new spool and new stores, and a retry of
`burst::remove` with the first value removed them. The caller of `burst::on_disk` keeps the run directory and
every directory above it in place and writable by the owner alone until `burst::remove` returns.

The bench's own failures (an unknown measure, a refused scratch root, a failed creation of its directory, a run
directory whose owner differs from the scratch root's, a reading with no figure, a failed write) stand in a private
type of its runner, each with a text of its own; `Error::Run` names a refused run directory and
`Error::Cleanup` a failed removal. No error text holds a path, a key, a payload byte or an engine text: the text of
`Error::Cleanup` prints the place's label in the `Debug` form of `stores::Place` beside the error's kind, as in
`removing the run's files at Above: not a directory`, and a label names a role or an index of a list. The
bench's failure line names no measure.

## The same-commit check (OQ1)

Each bench ran five times, twice, at one commit of ticket 69's branch, with no run repeated:

- `burst_intake`, first five: 531.763, 532.851, 474.943, 531.515, 532.084 (median 531.763); second five: 532.094,
  532.965, 532.906, 533.069, 531.332 (median 532.906). The medians differ by 0.215 percent of the first.
- `oldest_pending_age`, first five: 3.531, 3.535, 3.538, 3.539, 3.540 (median 3.538); second five: 3.538, 3.537,
  3.542, 3.539, 3.542 (median 3.539). The medians differ by 0.028 percent of the first.

Both stay within 2 percent, so each bench takes the burst in once. A single run can fall well below the median:
474.943 here, and 384.080 at 71749d7, the commit before, whose timed code matches 0ffee94; that set's other
readings stand in no record this entry holds, and the median of five absorbs one such run.

After the review's two rounds the check ran again, five runs twice for each bench at f920473 on the same host,
with no run repeated, readings to three decimals; the code from `h0` to `h2`, the kernel and the adapters stand as
at 0ffee94:

- `burst_intake`, first five: 533.544, 532.798, 533.490, 532.117, 533.236 (median 533.236); second five: 533.041,
  532.663, 534.944, 532.162, 531.280 (median 532.663). The medians differ by 0.107 percent of the first.
- `oldest_pending_age`, first five: 3.539, 3.539, 3.542, 3.542, 3.535 (median 3.539); second five: 3.545, 3.538,
  3.541, 3.539, 3.538 (median 3.539). The medians differ by 0 percent of the first.

## The review of the hash's build mode

#1 left a review of the `blake3` build mode for the first measurement of `burst_intake`. A standalone sweep that
hashes the 2,560 payloads of the burst with `ContentHash::of` in a release build takes 1.4 ms at best of 20 runs
on the same host; intake itself hashes the 1,920 distinct payloads once each. The sweep is an isolated estimate, no
share measured in the take-in's path, and stands near 0.04 percent of the 3.6 s take-in, which syncs each chunk's
payloads, its commit and its acknowledgement.
The build mode stays as #1 set it, with the default features off.
