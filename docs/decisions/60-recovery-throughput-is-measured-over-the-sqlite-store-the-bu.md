# recovery_throughput is measured over the SQLite store; the budget table holds three rows
Area: Measures

This entry replaces in part "Bench targets print budgets, and a budget only tightens", by which a bench target
prints its measure's budget until the ticket that builds the measure's path measures it, and "bytes_per_event and
hot_bytes are measured; the budget table holds four rows". It holds decision 18 of the specification of tasks,
leases and waits, and it keeps decision 12 of the M0 contract: each bench target prints one line
`tod-measure {"measure": "<name>", "value": <number>}`, and a measured value replaces the budget only where it is
no worse than it. The budget of 32 items a second for `recovery_throughput` was an estimate and was never
measured.

The bench target `recovery_throughput` now runs the recovery driver, the public module `recovery` of the package
`tod`'s library, which implements no port. The workload, in order:

1. On a fresh store, one scope that reads its own compartment and one source cursor in it are committed through
   the record store port.
2. 512 arrivals with no correlation id are pushed; `intake` stores 512 pending events, and `bind` makes one task
   for each.
3. The first worker claims 256 of the tasks and makes a parking step for the first 128 of them: the task's event
   handled, one new wait whose deadline lies one day of store time past the lease's expiry, and a park. Then it
   stops: the driver calls it no more and drops its ports.
4. The driver checks that 128 tasks stand `Waiting` with their events handled, 128 `Running` under the first
   worker's lease with their events pending, and 256 `Pending`.
5. The store's clock moves one millisecond past the stored lease expiries.
6. The timed drain: a successor with fresh ports and a new worker id loops over `next_work` with a page of 64.
   For each listed task it calls `claim`, `wake_context` (again on `Contended`, at most eight times, counting no
   item for a `Contended` answer) and one parking step that handles the context's one pending event and stores
   one wait. It ends at 384 items.
7. The checks: 384 items drained, each claimed after a `next_work` page and given one answered context and one
   step; each context held exactly its task's own pending event, handled by no earlier step; the successor's id
   differs from the first worker's; and every one of the 512 tasks stands `Waiting` with its event `Handled`,
   the first 128 under the first worker's lease and the other 384 under the successor's. No `settle_wait`,
   reconcile or `dispatch` runs, and `next_work` offers no due wait. `drained_line` checks the counts again: 384
   claims, contexts, steps and items, and from one page to one page for each claim.

**One item** is one pending event handled in the commit that stores its wait, with no dispatch. The value is 384
over the elapsed host time of the drain. The timed span starts at the successor's call for its ports and ends
after its last parking step, so the lease term of 30 seconds of store time and the first worker's work stand
outside it. A wait's correlation id is minted from the item's ordinal, and each worker takes its own ports from
one family of in-memory ports with the record store replaced by a handle of its own, so the two workers mint
different ids.

The bench target makes a new store directory under the target's temporary directory, named by the measure and
the process id, through the adapter's own `create`, which fails where the name exists; the successor's handle
comes from the adapter's `open` on that directory before the driver runs. The store's clock is a host-clock
function over a counter that the bench target starts at a fixed time and moves only by the driver's `advance`.
After the run the bench target removes the store file, the engine's three files beside it and the directory, each
by name, with no walk, and does the same after a `create` that failed with any error but `PathExists`; it
removes nothing before the run, and nothing where the name stood before it. It reads no environment variable at run time. Where the
driver returns an error, the removal fails or `drained_line` returns `None`, it prints no `tod-measure` line and
exits with a failure. The target takes `required-features = ["store-sqlite"]`, since the blob store, the intake
and the destination stay in memory.

The budget table `BUDGETS` goes from four rows to three; its length stands in its type, and that change is the
one changed public item. `drained_line` stands in the library beside `measured_line`: it returns the line only for
a drain whose counts are the driver's and a value that is finite and positive, and prints the value as Rust's
shortest decimal form of the `f64`. `MEASURED` keeps its two names, and `recovery::MEASURE` names the third
measured target. The unit test `budget_lines_match_decision_12` loses the row of `recovery_throughput`, reads no
budget line for it and gains a known answer for `drained_line` with its refusals; the unit test
`each_measure_has_a_bench_target` compares the manifest's bench targets with the three rows, the two names of
`MEASURED` and `recovery::MEASURE`, and requires the feature `store-sqlite` alone on the drain's target.
`tod-kernel` moves from the package's dev-dependencies to its dependencies; the lock file and the set of external
packages under `tod` stay as they were.

The driver's test `recovery::successor_drains_the_backlog` runs the same driver and checks over the in-memory
ports, reads no seed and prints nothing. A `next_work` that lists no task whose lease expired turns it red at the
count of 384 items.

| Measure | Budget it replaces | First five readings on the aarch64 build host (items/s) | Median | Least | Greatest |
|---|---|---|---|---|---|
| `recovery_throughput` | 32, never measured | 370.80, 357.60, 360.03, 359.30, 359.13 | 359.30 | 357.60 | 370.80 |

The first reading stands above its budget, so the stop of the specification's tenth constraint did not apply. A
budget still only tightens, and every other line of the two replaced entries stands.
