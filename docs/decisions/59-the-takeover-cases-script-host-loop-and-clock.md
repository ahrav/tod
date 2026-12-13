# The takeover cases' script, host loop and clock
Area: Tasks, ledger and gate

The three takeover cases of work package 3 (`crates/tod-kernel/tests/acceptance_p3_takeover.rs`) fix these
points that the tasks, ledger and gate specification (#52) and its unit U4 leave to the implementer.

- The script's first event names a finding, and `bind` makes the task from it. Each further event arrives bound
  to that task through its arrival, so a script of two to four events is one task with two to four pending
  events. Each script holds at least one step that waits, and one wait whose completion comes after the call
  that stored it or never, so that every case's sweep holds a park and a wake. A script of two or more waits
  holds one that completes and one that times out. The reason: the ticket fixes every wait's deadline inside
  its registrant's term, and a sweep with no park or no wake would leave W-1's kill points unswept.
- A completion is a separate correlated arrival, taken in once its wait is stored: either right after the
  worker's commit that stores the wait, inside that call, so that the call's further look settles it, or after
  the call returns, so that the host loop settles it through the offer `next_work` lists at or after the wait's
  deadline. A wait with no completion times out. A wait's one settlement is counted over the loop's `Settled`
  answers and the transitions the observer first reads outside the loop's offers. Where a call stores a wait
  whose completion arrives inside it and returns on a live worker, the case asserts that the wait is already
  `Completed` and its completion `Handled`, since that call's further look is the path under test.
- No worker moves the store's clock; the test does. After a wake that parks or lists nothing, the test moves
  the clock to the earlier of the task's earliest `Open` wait deadline and, for a `Pending` or `Running` task,
  one millisecond past its stored expiry. A successor starts with the clock one millisecond past its
  predecessor's stored expiry where one is stored, and at the current store time where the predecessor died
  before its first claim. Each claim is checked against the store's clock read before it: the returned and
  the stored expiry are one lease term past that time. A successor's start is therefore one term and one
  millisecond past the last claim, the first time at which the inclusive expiry rule lets a new claim in.
- Each kill point is swept in two forms. In the first the worker stops at its `k`-th commit before any later
  destination call, so a kill after a dispatch mark leaves the operation `Dispatched` with no write: the
  successor's reconcile finds no write and leaves the row `Dispatched`, and its `dispatch` looks the write up
  and sends it once. Where that form stopped a destination call, the second form runs at the same count as a
  store kill alone, so the call goes through: a send lands and the commit of its outcome is refused, and the
  successor's reconcile finds the held write and confirms it. Every sweep whose script holds an effect
  starts a successor from such a held write and from a `Dispatched` operation whose write is absent, and the
  call log of every destination handle shows which verb made each call: a reconcile looks each `Dispatched`
  or `Unknown` operation up once and sends nothing, and each send is made inside a `dispatch` of its
  operation. The reason: the sealed cases kill the store alone, and a crashed worker can stop on either side
  of its send.
- Where a wake's record holds a `Failed` operation, or an `Unknown` one whose write the reconcile did not find,
  and no `Open` wait, the host loop registers a wait due half a lease term after its claim and parks. The
  worker mints that wait's correlation id when it registers it. The rows of this rule run outside the sweep,
  since the sweep covers the case's script: one wake of the first worker and one of the successor, and a
  second pair in which the first worker dies after the commit that stores the outcome, ahead of its wait.
- The host loop makes at most four calls of `wake_context` in a row while it answers `Contended`, as the
  ruling on ticket 59 asks, and it settles a due wait by timeout where the listed completion is refused, as
  the ticket's host loop names. In these single-threaded runs neither answer has a cause, so each case counts
  both and asserts that no worker met either, at the end of every sweep run and of every row of unsettled
  work.
- A holder whose lease a takeover claim replaced asks again for its effects, as the plan's entry for this
  ticket asks. The killed worker's store handle refuses every commit, so the replaced holder is a fresh kernel
  handle over the same records that carries the replaced lease: the fence judges the token, and a handle keeps
  no fact between calls. Right after each takeover claim it calls `request_effect` under the replaced lease
  for each effect whose operation is past `Intended`; each call is refused `LeaseLost` through the refusal
  helper, and the same request under the claim's lease answers the derived id and writes nothing. Every sweep
  whose script holds an effect reaches a `Dispatched` and a `Confirmed` operation this way, and the rows of
  unsettled work reach a `Failed` and an `Unknown` one.
- The cases also assert what the host loop rests on at each wake: `next_work` commits nothing through the
  worker's handle, each offer it lists answers `Settled`, and once the task is `Done` it lists nothing one
  millisecond past the last expiry; a timeout offered one millisecond before the deadline is refused `NotDue`;
  after a reconcile that returned, no operation with a held write stays `Dispatched` or `Unknown`; a wake
  context holds the goal version of the task's scope and gives its operations and waits in the order of
  decision 3; `register_wait` answers the stored state of a wait it finds; and each held write carries the
  requested payload and the receipt its operation stores. The reason: with a kernel planted wrong in any one
  of these points, all three cases passed before the assertion stood.
- A read of the file by a reader who built none of it added six checks of the same kind: the call log that
  every destination handle writes holds one send of each operation, whatever destination a call names; a
  reconcile sends nothing, and each send follows a `dispatch`; each worker's first `next_work` lists the task
  that the stored row makes claimable at the store's time, beside the due offers it lists; each scripted wait
  keeps the deadline its step asked for, the store time of the claim behind the commit that first stores it
  plus the step's offset; the registration of the wait behind unsettled work answers `Open`; and the rows of
  unsettled work end through the check that no worker met a refused offer or a `Contended` answer. The
  reason: with a kernel or an adapter planted wrong in any one of these points, all three cases passed before
  the check stood.
- No case of this file changes a task's goal. The base admits no change request: `propose_change` answers
  `NotBuilt`. A case that changes the goal in the middle of a step needs a path that admits such a change,
  which no unit of this increment builds.
