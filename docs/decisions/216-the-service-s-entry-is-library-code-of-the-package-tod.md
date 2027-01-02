# The service's entry is library code of the package tod
Area: Service

The service of the first deployment is library code of the package `tod`, in the module `tod::serve`, behind the
features `intake-spool` and `destination-file`, which are default features. Its entry and its wiring,
`tod::serve::entry`, `tod::serve::Host` and `tod::serve::wire`, stand behind the feature `host-os` beside them:
the package takes `tod-host-os` as an optional dependency behind that new default feature, and the service's
parts build without it. The one entry, `tod::serve::entry`, takes the words behind `serve`, the root and the
host's values (`tod::serve::Host`: the record store's clock, the loop's wait and the stop points), runs on the
calling thread and answers the process's exit status: 2 with the usage line of `serve` on standard error for a
refused line or a refused pair of mode and destination, before any path is touched; 1 for a start that ends
`unhealthy` or a write of the health file that fails; otherwise the status of the loop, which returns 1 where a
store names a fault and 0 where its wait answers that the caller is done, which the service's own wait never
does. Behind the write of `healthy` the entry hands the one start line, `tod serve: started`, to a thread of its
own, which takes standard output's lock and writes the line under it, so each later write of the process to
standard output follows the line; the entry waits at most one idle period for that thread to hold the lock, and
the loop does not wait for its write, so a standard output that blocks holds the line and that thread while the
worker steps. The entry takes no runner and no peer: it builds the core's in-memory runner with the host's fixed
peer itself, and a case of `tests/serve.rs` pins its function type.

The binary holds no word for the entry. `main` parses the four operator commands as before, and the built binary
answers `serve --mode shadow ...` with status 2 and its existing usage line, which one more line of
`usage_errors_print_nothing` and of `every_other_line_is_usage` holds. The word `serve` enters the binary with
the decision that ends in-place changes of the stored form (D17 of issue #209): a head that could start the
service would make the first stores that outlive a test run before that decision stands.

The module's parts are public, so later tickets call them with no line of `serve`: `serve::args` (the parse and
the judgment of the pair), `serve::layout` (every path the service writes), `serve::setup` (the set-up with the
registration, which takes the record store's clock and the scope's publish set), `serve::wire` (the wired value,
and `service_ports`, the one function that builds the service's `Ports`), `serve::peer` (the fixed peer and its
runner), `serve::run` (the step function, which builds the service's worker over the `Ports` it is given and a
runner, the loop and its wait) and `serve::health` (the health file).

The start, `serve::wire::wire`, takes arguments that only the parse builds, and the parse admits the pair of
mode and destination `(shadow, private)` alone. It resolves the root to an absolute path once (an empty root
names the working directory) and builds the one layout of the start from it, so a change of the process's working
directory during the start moves no write. It makes `var` and `var/tod` ahead of
the `starting` write, since the health file stands in `var/tod`; a root where they cannot be made ends the start
at status 1 with no file written. A random device that does not open ends the start `unhealthy` with the reason
`stores`. After the set-up, whose open checks that the blob store's handle holds its root's descriptor, the
start reads the registration on every start and writes nothing: the cursor of the source `intake` is the record
store's one source cursor, and it and the scope it names stand; the scope is not the store's own row, is well
formed and has no parent; the two share the
compartment of the scope's id, the scope holds a read grant on it, and the blob of no bytes reads back from it
through the handle the worker uses. Where a read fails the start ends `unhealthy` with the reason `stores`, and
the root keeps its bytes for a person to read.

The step function, `serve::run::Stepper::step`, is the one place under `crates/tod/src` that calls the worker's
pass or take-in. While the worker seeks, it reads the store's scope row first. Where the store is paused, it calls
the take-in alone and answers `Paused`; where the read fails, it calls neither and answers `Unread`; otherwise it
calls one pass. While the worker holds a run it reads no row and makes one pass, since that pass finishes or
renews the run whatever the row holds, and the kernel's claim refuses a new claim under a pause.
`Stepper::new` builds the worker from the `Ports` it reads the row from, so the row, the worker's claims and the
alerts' clock come from one record store, and `run` takes the stepper. #82's `Worker` shows neither its phase nor its lease, so the step function
follows the phase from each pass's answer: `Idle` and `Ended` seek, `Claimed`, `Started` and `Relayed` hold a
run, and `Quiet` keeps the phase. The loop calls `raise_alerts` for the source `intake` at its first step and
again at the first step at which the store's clock reads 30,000 ms or more past its reading at the last call,
judged by the elapsed store time, so a reading at the clock's ceiling makes no call due early. After each step
and after each wait it reads `fault()` of the two concrete stores and, where either names a fault, writes
`unhealthy` with the reason `stores` and returns 1; a wait that answers done meets that read first. After an idle
pass, a quiet pass, `Unread` or a paused take-in that stored nothing it waits; after every other outcome it steps
again at once.
