# burst_intake and oldest_pending_age are measured; the budget table holds two rows
Area: Measures

This entry replaces in part "Bench targets print budgets, and a budget only tightens", "No entry loosens a
budget" and "bytes_per_event and hot_bytes are measured; the budget table holds four rows": the budget table
`BUDGETS` and its unit test shrink from four rows to two (`recovery_throughput`, `cost_per_accepted_report`), whose
bench targets still print their budgets, and `burst_intake` and `oldest_pending_age` print a measurement of the
burst driver, the module `burst` of the package `tod`. The constant `burst::MEASURES` names the two targets. The
unit test `each_measure_has_a_bench_target` compares the manifest's bench targets with the two rows, `MEASURED` and
`burst::MEASURES`, each once; it requires `store-sqlite` and `blob-fs` on the footprint targets, those two and
`intake-spool` on the burst targets and no required feature on the two others, and checks that the default
features hold all three. Every other line of the replaced entries stands, and a budget still only tightens.

| Measure | Budget it replaces, never measured | Median of five runs | Least | Greatest |
|---|---|---|---|---|
| `burst_intake` | 32 events/s | 531.763 events/s | 474.943 | 532.851 |
| `oldest_pending_age` | 60 s | 3.538 s | 3.531 | 3.540 |

The runs stood on the aarch64 build host (32 cores, `CARGO_TARGET_TMPDIR` on a local XFS file system on NVMe),
by `cargo bench -p tod --bench <measure>`, on the branch of ticket 69 over the start branch that holds tickets 11
and 40 (the base predates the sibling's indexed reads, so `intake` scans every event of a chunk).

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
  behind a 32-bit one), and the payloads' sum, 980,945 bytes, a mean of 383 bytes.

## The driver and the two figures

`burst::drive` takes the ports, the workload, the push as `&dyn Fn(&SourceId, &Arrival) -> Result<Position,
PortError>` (the spool's `append`) and the host's monotonic clock as `&dyn Fn() -> Duration`. It pushes every
delivery in list order and keeps each source's last position; a failed push ends the run with `Error::Push`, and
nothing is retried. It commits the eight cursors, builds the kernel, reads `h0`, takes source 0 in with `max` 30,
reads `h1`, takes source 0 and then each further source in with `max` at `usize::MAX` (each ends with one empty
chunk), reads the store's `now` in the first statement after the last `intake`, then `h2`, and asks
`intake_health` of each source. A reading exists only after these checks, each a named error: the outcomes sum
to the workload's distinct and duplicate counts; each source's last outcome stands at its last pushed position,
and `read(source, Position::START, 1)` returns no arrival and that position; a source with no delivery stored and
counted nothing and reads no arrival; an oldest pending time exists; and the age lies between `h2 - h1` and
`h2 - h0`, each widened by 2 ms for the store's whole milliseconds.

- `burst_intake` is the stored count, 1,920, divided by `h2 - h0` in seconds. It leaves out the time of the
  appends, which run before `h0`.
- `oldest_pending_age` is the store's `now` after the last `intake` less the least `oldest_pending_at` of the eight
  answers, in whole milliseconds over 1,000. Until a runner drains the inbox it is the length of the take-in of
  the fixed burst, read from the store's clock when the last chunk is acknowledged: it moves only with
  `burst_intake`, counts no time a bundle waited in the spool, and says nothing about how fast pending work is
  handled.
- Producers are stopped during the take-in, and nothing drains: no task is bound and no event is handled.
- `burst::line` gives the grader's line only for a reading of 1,920 stored events and 640 duplicates whose figure
  is finite and positive.

## Wiring and the feature

The workload, the driver, the reading and `line` need no adapter and stand ungated. `burst::on_disk`,
`burst::remove`, `burst::bench`, the two bench targets and the test over the real adapters stand behind the feature
`intake-spool`, which is on by default, makes `tod-intake-spool` a dependency and turns on `store-sqlite` and
`blob-fs`. The kernel crate becomes a dependency of the package. A bench makes a new directory under
`CARGO_TARGET_TMPDIR` named from the measure, the process id and the host's time in milliseconds, with a call that
fails where the name exists; in it the spool at `spool`, created with the host's time, and the two stores through
`stores::create` at `stores`, at their production sync levels; the core's in-memory clock, entropy and
destination. After the line it removes by name the spool's file with its three engine suffixes, the stores'
files as `stores::remove` lists them, and each directory, with no walk; a listed name that is absent is no error,
and a failed check leaves the directory in place. No error text holds a path, a key, a payload byte or an engine
text.

## The same-commit check (OQ1)

Each bench ran five times, twice, at one commit of ticket 69's branch, with no run repeated:

- `burst_intake`, first five: 531.763, 532.851, 474.943, 531.515, 532.084 (median 531.763); second five: 532.094,
  532.965, 532.906, 533.069, 531.332 (median 532.906). The medians differ by 0.215 percent of the first.
- `oldest_pending_age`, first five: 3.531, 3.535, 3.538, 3.539, 3.540 (median 3.538); second five: 3.538, 3.537,
  3.542, 3.539, 3.542 (median 3.539). The medians differ by 0.028 percent of the first.

Both stay within 2 percent, so each bench takes the burst in once. A single run can fall well below the median:
474.943 here, and 384.080 in an earlier set at the commit before; the median of five absorbs one such run.

## The review of the hash's build mode

#1 left a review of the `blake3` build mode for the first measurement of `burst_intake`. Hashing the 2,560
payloads of the burst with `ContentHash::of` in a release build takes 1.4 ms at best of 20 runs on the same host,
about 0.04 percent of the 3.6 s take-in, which syncs each chunk's payloads, its commit and its acknowledgement.
The build mode stays as #1 set it, with the default features off.
