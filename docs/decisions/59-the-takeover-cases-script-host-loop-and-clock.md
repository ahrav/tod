# The takeover cases' script, host loop and clock
Area: Tasks, ledger and gate

The three takeover cases of work package 3 (`crates/tod-kernel/tests/acceptance_p3_takeover.rs`) fix these
points that the tasks, ledger and gate specification (#52) and its unit U4 leave to the implementer.

- The script's first event names a finding, and `bind` makes the task from it. Each further event arrives bound
  to that task through its arrival, so a script of two to four events is one task with two to four pending
  events. Each script holds at least one step that waits, and one wait whose completion comes after the call
  that stored it or never, so that every case's sweep holds a park and a wake. A script of two or more waits
  holds one that completes and one that times out.
- A completion is a separate correlated arrival, taken in once its wait is stored: either right after the
  worker's commit that stores the wait, inside that call, so that the call's further look settles it, or after
  the call returns, so that the host loop settles it through the offer `next_work` lists at the wait's
  deadline. A wait with no completion times out. A wait's one `Settled` answer is counted over both paths.
- No worker moves the store's clock. Where a wake lists nothing, the test moves the clock to the task's earliest
  `Open` wait deadline, or to one millisecond past the stored lease expiry, whichever comes first. A successor
  starts with the clock one millisecond past its predecessor's stored expiry.
- A kill point after a worker's `k`-th commit stops the worker before any later destination call, so a kill
  after a dispatch mark leaves the operation `Dispatched` with no write, and the successor's reconcile finds
  none and sends it once.
- Where a wake's record holds a `Failed` operation, or an `Unknown` one whose write the reconcile did not find,
  and no `Open` wait, the host loop registers a wait due half a lease term after its claim and parks. Its
  correlation id is the first of a list the fixture mints that the wake context does not hold. The two rows of
  this rule run one wake of the first worker and one of the successor, outside the sweep.
- The host loop calls `wake_context` at most four times in a row while it answers `Contended`, and it settles
  a due wait by timeout where the listed completion is refused. Neither path occurs in these single-threaded
  runs, and each case asserts that no offer was refused.
- The base holds no verb that carries a change of a task's goal: `propose_change` answers `NotBuilt`. The case
  that changes the goal in the middle of a step comes with the package that builds that verb.
