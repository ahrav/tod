# The service's entry is library code of the package tod
Area: Service

The service of the first deployment is library code of the package `tod`, in the module `tod::serve`, behind the
features `intake-spool`, `host-os` and `destination-file`, which are default features; the package takes
`tod-host-os` as an optional dependency behind the new default feature `host-os`. Its one entry,
`tod::serve::entry`, takes the words behind `serve`, the root and the host's values (`tod::serve::Host`: the
record store's clock, the loop's wait and the stop points), and answers the process's exit status: 2 with the
usage line of `serve` on standard error for a refused line or a refused pair of mode and destination, before any
path is touched; 1 for a start that ends `unhealthy` or a write of the health file that fails; otherwise the
status of the loop, which returns only where its wait answers that the caller is done. The entry takes no runner
and no peer: it builds the core's in-memory runner with the host's fixed peer itself, and a case of
`tests/serve.rs` pins its function type.

The binary holds no word for the entry. `main` parses the four operator commands as before, and the built binary
answers `serve --mode shadow ...` with status 2 and its existing usage line, which one more line of
`usage_errors_print_nothing` and of `every_other_line_is_usage` holds. The word `serve` enters the binary with
the decision that ends in-place changes of the stored form (D17 of issue #209): a head that could start the
service would make the first stores that outlive a test run before that decision stands.

The module's parts are public, so later tickets call them with no line of `serve`: `serve::args` (the parse and
the judgment of the pair), `serve::layout` (every path the service writes), `serve::setup` (the set-up with the
registration, which takes the record store's clock and the scope's publish set), `serve::wire` (the wired value,
`service_ports`, the one function that builds the service's `Ports`, and `worker`, the service's worker over them), `serve::peer` (the fixed peer and its
runner), `serve::run` (the step function, the loop and its wait) and `serve::health` (the health file).

The step function, `serve::run::Stepper::step`, is the one place under `crates/tod/src` that calls the worker's
pass or take-in. It reads the store's scope row first. Where the store is paused and the worker seeks, it calls
the take-in alone and answers `Paused`; where the read fails and the worker seeks, it calls neither and answers
`Unread`; otherwise it calls one pass. #82's `Worker` shows neither its phase nor its lease, so the step function
follows the phase from each pass's answer: `Idle` and `Ended` seek, `Claimed`, `Started` and `Relayed` hold a
run, and `Quiet` keeps the phase. The loop calls `raise_alerts` for the source `intake` at its first step and
again at the first step at which the store's clock reads 30,000 ms or more past its reading at the last call;
after each step and after each wait it reads `fault()` of the two concrete stores and, where either names a
fault, writes `unhealthy` with the reason `stores` and returns 1. After an idle pass, a quiet pass, `Unread` or a
paused take-in that stored nothing it waits; after every other outcome it steps again at once.
