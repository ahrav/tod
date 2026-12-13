# The two phases, their loop and the four constants of the liveness bound
Area: Simulation rig

Decision 9 of the simulation rig's specification, as `liveness.rs` builds its second half; the first half, the
fault phase, stands in `28-the-fault-phase-ends-at-its-bound-or-when-every-slot-idles.md`.

- **The liveness phase.** The fault plan stops (`FaultPlan::stop`), every slot takes the phase `Liveness` and
  each crashed slot is refilled. A round takes each slot in slot order and runs its role steps until one idles;
  before each step the engine pushes the arrivals that are ready, as it does inside every `before`. A round that
  applied a commit or pushed an arrival, at any of those points, starts another round. After a round that did
  neither, the engine pushes each held arrival whose condition holds; where it pushes none and a task that is
  neither `Done` nor `Cancelled` stores a lease expiry, or an `Open` wait a deadline, at or after the store's
  time, the store clock moves one millisecond past the nearest, one trace record of kind `0x0302` with the
  target; else the phase ends. An instant equal to the store's time counts, since the kernel holds a lease live
  at its expiry. A clock move starts another round. The stopped plan answers every call of the phase plainly,
  so `before` makes the reads of a call's fault context in the fault phase alone.
- **The bound.** `liveness::bound` is twice the sum of `PER_TASK` (8) port calls for each planned task,
  `PER_WAIT_ROW` (31) for each wait row and `PER_EFFECT_ROW` (20) for each effect row, or of `PER_ARRIVAL` (6) for
  each arrival, with `MIN_ARRIVALS` (2) arrivals at least, where the expected work plans no task. The port calls
  of the phase count, with each step that acted with no port call. The engine checks the count at every port
  call of the phase, before the call reaches its adapter, and after every step: a run that reaches the bound
  fails with `liveness-bound`, and a call at the bound is answered with a crash, so a verb that keeps calling
  stops there. The end conditions still run once with the oracle on; their premise and accepted counts join the
  report, and the failure's detail holds their violations. The detail also says whether the round in progress
  changed a record version and whether the last completed round did, `none` where no round completed. The
  constants are the ticket's figures, taken from the contract's text before the reference kernel's code stood. A
  run that fails at the bound while a round changed a record version shows a constant that is too small, and a
  later entry corrects it; one that fails with no change is a finding.
- **The arrival floor.** The ticket's figure of 6 for each arrival is too small for a single arrival: one intake
  of one delivery with a batch above one takes 14 port calls of the reference kernel's intake (two for the
  delivery, six for its chunk and six for the closing empty chunk), past the bound of 12. One of n deliveries
  with batch 1 takes 8n, and with a batch above one 2n and six for each chunk with one closing chunk, so twice 6
  covers every n from 2 on. `MIN_ARRIVALS` makes the arrival branch count two arrivals at least, 24 port calls,
  which also gives a scenario with no task and no arrival a bound that an idle phase does not reach. The
  `burst` plans of 20 to 50 arrivals keep their bound of 240 to 600. The case
  `one_arrival_held_until_the_liveness_phase_passes_below_the_bound` runs the single arrival.
- **The verdict.** Where the liveness phase ends below its bound, an attempt held as last answered `Contended`
  fails the run as `not-live`; else, with the oracle on, the four end conditions run once on a final snapshot with
  the expected work. A role step's failure ends the phase at once, with no clock move and no verdict. The
  report holds each phase's count of port calls.
