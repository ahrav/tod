# The state machines' edges are pure functions of the core
Area: Kernel verbs

Decision 9 of the specification gives the edges of the wait, operation and task state machines, and the
reference kernel moves every record through them, so `crates/tod-core/src/machines.rs` holds one pure function
for each machine, which the bounded proofs of the next milestone take as their subject. Each takes the stored
state and the state a verb moves the record to, and returns the new state or `Refused { from, to }`:

- `machines::wait(from, to)`: `Open` to `Completed`, `TimedOut` or `Cancelled`. A settled wait refuses every
  settlement, so the first settlement stands.
- `machines::operation(from, to)`: `Intended` to `Dispatched`; `Dispatched` to `Confirmed`, `Failed` or
  `Unknown`; `Unknown` to `Confirmed` or `Failed`. `Confirmed` and `Failed` are final, and `Unknown` refuses
  dispatch, so an unknown outcome is never sent again.
- `machines::task(from, to, open_wait)`: a claim enters `Running` from `Pending`, `Running` and `Waiting`; a step
  continues in `Running`, parks from `Running` into `Waiting` only when `open_wait` says the task holds an open
  wait once the move lands, or finishes from `Running` as `Done`; a settlement returns `Waiting` to `Pending`; a
  cancel enters `Cancelled` from `Pending`, `Running` and `Waiting`. `Done` and `Cancelled` are final.

The claim edge from `Waiting` is this kernel's reading of "claim enters `Running`": a successor takes a parked
task over by a claim, as the takeover of the sealed file does, and the parked task's wait stays open and
settles as before. A write that keeps a state, such as a new payload of an `Intended` operation or a step that
continues a running task, calls the function with equal states only where the edge list holds that pair
(`Running` to `Running`). The unit tests judge every pair of states of each machine against the written list of
legal edges, both values of `open_wait` for the task. Each function matches the source state exhaustively, so a
new state fails the build at that match, and `Refused` implements `Display` and `Error`.
