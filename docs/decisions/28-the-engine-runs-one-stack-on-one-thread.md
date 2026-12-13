# The engine runs one stack on one thread
Area: Simulation rig

Decision 2 of the simulation rig's specification, as `crates/tod-sim/src/engine.rs` builds it under "Engine"
(`25-engine.md`). `engine::Run` is the one value behind every wrapper of a run's slots: it implements
`ports::Engine`, and the world's `Watch` hands each wrapper call to it.

- **The loop.** The fault phase picks a live slot by one draw on the `schedule` stream among the slots the fault
  plan holds live, in slot order, and runs one role step of it. The draw is made also where one slot stands, and
  the pick is one trace record of kind `0x0300`: the count of live slots in the high 32 bits, the chosen slot
  in the low 32 bits. One step of a slot tries its role steps in list order, starting behind the role that
  acted last, and runs the first that acts; where none acts the slot idles. The step ends its scan at the first
  role after which its slot is dead or the run has failed. A refill keeps the slot's role objects and clears
  its context's memory and lease, so a role keeps what its worker learned in the context.
- **Nested steps.** At a port call of a live slot the engine asks the fault plan with the context
  `faults::CallContext` names, and applies the answer in its order: the clock move, the ordered nested step, the
  grant. An `Order::Step` runs the target slot's next role step inside the call, before the call proceeds;
  episode 2's `Order::Claim` makes the engine call `claim` of the task on the other slot, as a frame of that slot
  on the stack, and keep the granted lease in that slot's context, where it replaces any lease value the slot
  held. An error of that claim is classified by `roles::classify` as the role core's claim classifies it
  (`moved` for a stored task that is `Done` or `Cancelled`), and an unclassified error fails the run. The
  plan's choices of the call are trace records. `reorder` lands at each change made while two or more frames
  stand: a commit that applied, an acknowledgement that applied or a delivery that reached its adapter, so a
  nested step that panics after its change still leaves the word.
- **The store clock's reach.** The engine gives the plan only the stored instants, and builds the holder of a
  call's context only for a stored lease expiry, one millisecond past which a slot clock ahead of the store by
  `faults::MAX_CLOCK_OFFSET_MS` still mints a worker id. So no clock move of the plan takes a slot clock past
  an id's time range.
- **The lock.** The engine's state stands behind one lock, taken with `ports::hold`, for one decision or one
  record, and released before a role step, an adapter call, a snapshot or a predicate. The slot table and the
  held arrivals stand behind locks of their own, under the same rule. No `.lock()` call stands in the engine's
  files.
- **The slot table.** A role step borrows its slot's context and roles mutably, so the engine takes the slot's
  seat out of the table for the step and puts it back after it. A slot on the stack therefore stands outside
  the table, and taking its seat a second time panics with "a slot that the engine enters or refills stands in
  the slot table"; the fault plan never orders a nested step of a slot on the stack, and refills apply at the
  top frame alone, between two steps of the loop.
- **What the engine reads of a slot.** The verb in flight and its lease, recorded at the verb's start mark and
  cleared at its end mark, with the run's last snapshot at the start mark, the count of the slot's own commits
  that applied inside the verb, and whether the lease's token differed from its task's stored token at the
  start. For a claim's commit the engine reads the task's stored holder after the call's nested step, just
  before the commit reaches its adapter. The stack of slots with a role step in flight, the
  count of each slot's port calls and each slot's last grant stand beside them.
- **Words.** The engine passes each fault's outcome to the plan through `FaultPlan::outcome`, each word a role
  step reports through `land`, and `reorder` for a change made inside a nested step.
- **Failure.** The first failure ends the run. From then on every `before` answers `Crash`, which sets each
  slot's dead flag by the wrappers' own path, so no adapter is called; the engine writes no trace record, builds
  no snapshot and takes no arrival, and the loop ends at the top frame, where the report is built.
- **Panics.** One `catch_unwind(AssertUnwindSafe(..))` in `engine::execute` turns a panic into a failed report:
  `dead-slot-bound` where the payload equals `ports::DEAD_SLOT_PANIC`, else `panic` with the payload text. A
  failure id that stood before the panic stays. A text payload drops after the catch; any other payload is
  leaked, since its destructor could panic outside the one catch. After the catch the engine reads its own
  trace and counters:
  the counters of the slots in the table, since a seat that stood on the stack unwound with the panic.
- **The end of a run.** The top frame takes the slot table empty before `run` returns, which drops every slot's
  kernel and wrappers, so the cycle from a wrapper's gate through the engine to the table breaks and the run
  frees its adapters. The slots' decision sink holds the engine by a weak reference. Where the fault phase
  returns, the engine folds the seats' counters into the report and drops the seats and the held arrivals
  inside the run's catch, so a panicking destructor of a role or an arrival's capture fails the run with
  `panic`. After a caught panic the same teardown runs outside the catch, so there the destructors of roles,
  arrival captures and kernels must not panic. The guarantee covers the engine's own seat references: a
  leaked opaque payload keeps what it owns.
