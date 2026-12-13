# The takeover cases' script, host loop and clock
Area: Tasks, ledger and gate

The three takeover cases of work package 3 (`crates/tod-kernel/tests/acceptance_p3_takeover.rs`) fix these
points that the tasks, ledger and gate specification (#52) and its unit U4 leave to the implementer.

- The script's first event names a finding, and `bind` makes the task from it. Each further event arrives bound
  to that task through its arrival, so a script of two to four events is one task with two to four pending
  events. Each script holds at least one step that waits, so that every case's sweep holds a park and a wake.
- A completion is a separate correlated arrival. The test takes it in once its wait is stored, after the verb
  call that stored it returns, and the host loop settles the wait through the offer that `next_work` lists at
  the wait's deadline. A script wait whose completion is left out times out instead.
- No worker moves the store's clock. Where a wake lists nothing, the test moves the clock to the task's earliest
  `Open` wait deadline, or to one millisecond past the stored lease expiry, whichever comes first. A successor
  starts with the clock one millisecond past its predecessor's stored expiry.
- Where a wake's record holds a `Failed` operation, or an `Unknown` one whose write the reconcile did not find,
  and no `Open` wait, the host loop registers a wait due half a lease term after its claim and parks. Its
  correlation id is the first of a list the fixture mints that the wake context does not hold. The two rows of
  this rule run one wake of the first worker and one of the successor, outside the sweep.
- The base holds no verb that carries a change of a task's goal: `propose_change` answers `NotBuilt`. The case
  that changes the goal in the middle of a step comes with the package that builds that verb.
